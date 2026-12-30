//! Files that scanners and other tools write: point clouds and meshes as PLY
//! or OBJ, and lists of where photos were taken from, as COLMAP's text files
//! or a `transforms.json`. What a file claims is checked against how long it
//! is before any room is made for it.

use crate::camera::{Lens, Pose};
use crate::spec::Shot;
use glam::{DMat3, DQuat, DVec3};
use serde_json::Value;
use std::collections::BTreeMap;

pub const MAX_POINTS: usize = 20_000_000;

/// A scan as its file has it: points, and triangles when it is a mesh.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cloud {
    pub points: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub colors: Vec<[u8; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// Every other number a point has, by name.
    pub more: BTreeMap<String, Vec<f32>>,
}

pub fn cloud(name: &str, bytes: &[u8]) -> Result<Cloud, String> {
    let cloud = if bytes.starts_with(b"ply") {
        ply(bytes)?
    } else if name.to_lowercase().ends_with(".obj") {
        obj(std::str::from_utf8(bytes).map_err(|_| "That OBJ isn't text")?)?
    } else {
        return Err("Bring a scan in as .ply or .obj: other tools can save it as one".into());
    };
    if cloud.points.is_empty() {
        return Err("There are no points in that scan".into());
    }
    let count = cloud.points.len();
    if cloud.points.iter().flatten().any(|v| !v.is_finite()) {
        return Err("Some points of that scan are nowhere: save it again".into());
    }
    if cloud
        .triangles
        .iter()
        .flatten()
        .any(|i| *i as usize >= count)
    {
        return Err("That mesh names points it doesn't have: save it again".into());
    }
    Ok(cloud)
}

#[derive(Clone, Copy, PartialEq)]
enum Num {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Num {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "char" | "int8" => Self::I8,
            "uchar" | "uint8" => Self::U8,
            "short" | "int16" => Self::I16,
            "ushort" | "uint16" => Self::U16,
            "int" | "int32" => Self::I32,
            "uint" | "uint32" => Self::U32,
            "float" | "float32" => Self::F32,
            "double" | "float64" => Self::F64,
            _ => return None,
        })
    }

    fn long(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::F64 => 8,
        }
    }
}

/// The body of a PLY, a number at a time.
struct Body<'a> {
    bytes: &'a [u8],
    at: usize,
    text: bool,
    big: bool,
}

impl Body<'_> {
    fn next(&mut self, num: Num) -> Result<f64, String> {
        let short = || "That scan ends too soon: it wasn't saved whole".to_string();
        if self.text {
            let rest = &self.bytes[self.at..];
            let from = rest
                .iter()
                .position(|b| !b.is_ascii_whitespace())
                .ok_or_else(short)?;
            let long = rest[from..].iter().position(u8::is_ascii_whitespace);
            let to = long.map_or(rest.len(), |n| from + n);
            self.at += to;
            let word = std::str::from_utf8(&rest[from..to]).unwrap_or("");
            return word
                .parse()
                .map_err(|_| format!("\"{word}\" in that scan is no number"));
        }
        let raw = self
            .bytes
            .get(self.at..self.at + num.long())
            .ok_or_else(short)?;
        self.at += num.long();
        let mut b = [0u8; 8];
        for (i, v) in raw.iter().enumerate() {
            b[if self.big { raw.len() - 1 - i } else { i }] = *v;
        }
        let [a, c, d, e, ..] = b;
        Ok(match num {
            Num::I8 => f64::from(a as i8),
            Num::U8 => f64::from(a),
            Num::I16 => f64::from(i16::from_le_bytes([a, c])),
            Num::U16 => f64::from(u16::from_le_bytes([a, c])),
            Num::I32 => f64::from(i32::from_le_bytes([a, c, d, e])),
            Num::U32 => f64::from(u32::from_le_bytes([a, c, d, e])),
            Num::F32 => f64::from(f32::from_le_bytes([a, c, d, e])),
            Num::F64 => f64::from_le_bytes(b),
        })
    }
}

enum Property {
    One(String, Num),
    List(String, Num, Num),
}

fn ply(bytes: &[u8]) -> Result<Cloud, String> {
    let end = b"end_header";
    let head = bytes
        .windows(end.len())
        .take(65_536)
        .position(|w| w == end)
        .ok_or("That PLY has no header")?;
    let header = std::str::from_utf8(&bytes[..head]).map_err(|_| "That PLY has no header")?;
    let mut at = head + end.len();
    at += bytes[at..]
        .iter()
        .take(2)
        .position(|b| *b == b'\n')
        .ok_or("That PLY has no body")?
        + 1;
    let mut body = Body {
        bytes,
        at,
        text: true,
        big: false,
    };
    let mut elements: Vec<(String, usize, Vec<Property>)> = Vec::new();
    for line in header.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["format", kind, _] => {
                body.text = *kind == "ascii";
                body.big = *kind == "binary_big_endian";
            }
            ["element", name, count] => {
                let count = count
                    .parse()
                    .map_err(|_| "That PLY doesn't say how long it is")?;
                elements.push((name.to_string(), count, vec![]));
            }
            ["property", "list", many, kind, name] => {
                let kinds = Num::named(many).zip(Num::named(kind));
                let (many, kind) = kinds.ok_or("That PLY has numbers of a kind nobody knows")?;
                let list = Property::List(name.to_string(), many, kind);
                elements
                    .last_mut()
                    .ok_or("That PLY has no parts")?
                    .2
                    .push(list);
            }
            ["property", kind, name] => {
                let kind = Num::named(kind).ok_or("That PLY has numbers of a kind nobody knows")?;
                let one = Property::One(name.to_string(), kind);
                elements
                    .last_mut()
                    .ok_or("That PLY has no parts")?
                    .2
                    .push(one);
            }
            _ => {}
        }
    }
    let mut out = Cloud::default();
    for (name, count, properties) in elements {
        let least: usize = properties
            .iter()
            .map(|p| match p {
                _ if body.text => 2,
                Property::One(_, num) => num.long(),
                Property::List(_, many, _) => many.long(),
            })
            .sum();
        let left = bytes.len() + 1 - body.at.min(bytes.len());
        if count > MAX_POINTS || count.saturating_mul(least) > left {
            return Err(format!(
                "That scan says it has {count} of \"{name}\", and it hasn't"
            ));
        }
        if name != "vertex" && name != "face" {
            // Nothing asked for, but what comes after it may be.
            for _ in 0..count {
                skip(&mut body, &properties)?;
            }
            continue;
        }
        if name == "face" {
            for _ in 0..count {
                for property in &properties {
                    match property {
                        Property::One(_, num) => drop(body.next(*num)?),
                        Property::List(name, many, num) => {
                            let long = body.next(*many)? as usize;
                            if long > 256 {
                                return Err("A face of that mesh has too many corners".into());
                            }
                            let mut corners = Vec::with_capacity(long);
                            for _ in 0..long {
                                corners.push(body.next(*num)? as u32);
                            }
                            if name.starts_with("vertex") {
                                for k in 2..corners.len() {
                                    out.triangles.push([corners[0], corners[k - 1], corners[k]]);
                                }
                            }
                        }
                    }
                }
            }
            continue;
        }
        let mut columns: Vec<Vec<f32>> = properties
            .iter()
            .map(|_| Vec::with_capacity(count))
            .collect();
        for _ in 0..count {
            for (property, column) in properties.iter().zip(&mut columns) {
                match property {
                    Property::One(_, num) => column.push(body.next(*num)? as f32),
                    Property::List(..) => return Err("A point of that scan has a list".into()),
                }
            }
        }
        let mut named: BTreeMap<String, (Vec<f32>, bool)> = BTreeMap::new();
        for (property, column) in properties.iter().zip(columns) {
            if let Property::One(name, num) = property {
                let whole = !matches!(num, Num::F32 | Num::F64);
                named.insert(name.clone(), (column, whole));
            }
        }
        let mut three = |names: [&str; 3]| -> Option<(Vec<[f32; 3]>, bool)> {
            if !names.iter().all(|n| named.contains_key(*n)) {
                return None;
            }
            let [a, b, c] = names.map(|n| named.remove(n).unwrap_or_default());
            let all = a.0.iter().zip(&b.0).zip(&c.0);
            Some((all.map(|((a, b), c)| [*a, *b, *c]).collect(), a.1))
        };
        out.points = three(["x", "y", "z"])
            .ok_or("That PLY has no x, y and z")?
            .0;
        out.normals = three(["nx", "ny", "nz"]).map(|n| n.0).unwrap_or_default();
        let colors = three(["red", "green", "blue"]).or_else(|| three(["r", "g", "b"]));
        if let Some((colors, whole)) = colors {
            let by = if whole { 1.0 } else { 255.0 };
            let channel = |v: f32| (v * by).round().clamp(0.0, 255.0) as u8;
            out.colors = colors.into_iter().map(|c| c.map(channel)).collect();
        }
        out.more = named
            .into_iter()
            .map(|(name, (column, _))| (name, column))
            .collect();
    }
    Ok(out)
}

fn skip(body: &mut Body, properties: &[Property]) -> Result<(), String> {
    for property in properties {
        match property {
            Property::One(_, num) => drop(body.next(*num)?),
            Property::List(_, many, num) => {
                for _ in 0..body.next(*many)? as usize {
                    body.next(*num)?;
                }
            }
        }
    }
    Ok(())
}

fn obj(text: &str) -> Result<Cloud, String> {
    let mut out = Cloud::default();
    let mut colors = Vec::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        match words.next() {
            Some("v") => {
                let all: Vec<f32> = words.map_while(|w| w.parse().ok()).collect();
                let [x, y, z, rest @ ..] = all.as_slice() else {
                    return Err("A point of that OBJ isn't three numbers".into());
                };
                out.points.push([*x, *y, *z]);
                if let [r, g, b] = rest {
                    colors.push([*r, *g, *b].map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8));
                }
            }
            Some("f") => {
                let count = out.points.len() as i64;
                let mut corners = Vec::new();
                for word in words {
                    let first = word.split('/').next().unwrap_or("");
                    let at: i64 = first
                        .parse()
                        .map_err(|_| "A face of that OBJ can't be read")?;
                    let at = if at < 0 { count + at } else { at - 1 };
                    corners
                        .push(u32::try_from(at).map_err(|_| "A face of that OBJ can't be read")?);
                }
                for k in 2..corners.len() {
                    out.triangles.push([corners[0], corners[k - 1], corners[k]]);
                }
            }
            _ => {}
        }
        if out.points.len() > MAX_POINTS {
            return Err("That scan has too many points: make it coarser first".into());
        }
    }
    if colors.len() == out.points.len() {
        out.colors = colors;
    }
    Ok(out)
}

/// Shots as another tool told them, with the names of their files.
#[derive(Debug, Clone, Default)]
pub struct Told {
    pub lenses: Vec<Lens>,
    /// The shot, its photo's file and its depth map's.
    pub shots: Vec<(Shot, String, Option<String>)>,
    /// Which way is up there, if the tool says.
    pub up: Option<DVec3>,
}

fn numbers(words: &[&str]) -> Result<Vec<f64>, String> {
    words
        .iter()
        .map(|w| {
            w.parse()
                .map_err(|_| format!("\"{w}\" in that file is no number"))
        })
        .collect()
}

/// COLMAP's `cameras.txt` and `images.txt`.
pub fn colmap(cameras: &str, images: &str) -> Result<Told, String> {
    let mut out = Told::default();
    for line in cameras
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
    {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [id, model, w, h, rest @ ..] = words.as_slice() else {
            return Err("A line of cameras.txt is too short".into());
        };
        let size = numbers(&[w, h])?;
        let mut lens = Lens::flat(id, [size[0] as u32, size[1] as u32], 1.0);
        let p = numbers(rest)?;
        let (focal, centre, bend) = match (*model, p.as_slice()) {
            ("SIMPLE_PINHOLE", [f, x, y]) => ([*f; 2], [*x, *y], [0.0; 5]),
            ("PINHOLE", [f, g, x, y]) => ([*f, *g], [*x, *y], [0.0; 5]),
            ("SIMPLE_RADIAL", [f, x, y, k]) => ([*f; 2], [*x, *y], [*k, 0.0, 0.0, 0.0, 0.0]),
            ("RADIAL", [f, x, y, k, l]) => ([*f; 2], [*x, *y], [*k, *l, 0.0, 0.0, 0.0]),
            ("OPENCV", [f, g, x, y, k, l, p, q]) => ([*f, *g], [*x, *y], [*k, *l, *p, *q, 0.0]),
            _ => {
                return Err(format!(
                    "Camera {id} is a {model}, which isn't read: undistort the photos in COLMAP first"
                ));
            }
        };
        (lens.focal, lens.centre, lens.bend) = (focal, centre, bend);
        lens.check()?;
        out.lenses.push(lens);
    }
    // Two lines for each photo: where it was, then its points.
    let mut rows = images.lines().filter(|l| !l.starts_with('#'));
    while let Some(line) = rows.next() {
        if line.trim().is_empty() {
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.len() < 10 {
            return Err("A line of images.txt is too short".into());
        }
        let n = numbers(&words[1..8])?;
        // From the world to the camera there. The other way round here.
        let turn = DQuat::from_xyzw(n[1], n[2], n[3], n[0]);
        if (turn.length() - 1.0).abs() > 1e-2 {
            return Err(format!("Photo {} has a turn that is no rotation", words[9]));
        }
        let back = turn.normalize().conjugate();
        let pose = Pose {
            at: back * -DVec3::new(n[4], n[5], n[6]),
            turn: back,
        };
        let file = words[9..].join(" ");
        let shot = Shot {
            id: stem(&file),
            lens: words[8].into(),
            pose: Some(pose),
            ..Shot::default()
        };
        out.shots.push((shot, file, None));
        rows.next();
    }
    done(out)
}

/// A `transforms.json`, as NeRF tools, Polycam and others write it: cameras
/// that look along their own -Z with Y up.
pub fn transforms(text: &str) -> Result<Told, String> {
    let doc: Value =
        serde_json::from_str(text).map_err(|e| format!("That list can't be read: {e}"))?;
    let frames = doc["frames"].as_array().ok_or("That list has no frames")?;
    let mut out = Told::default();
    for (n, frame) in frames.iter().enumerate() {
        let get = |key: &str| frame[key].as_f64().or(doc[key].as_f64());
        let file = frame["file_path"]
            .as_str()
            .ok_or("A frame names no photo")?;
        let (w, h) = get("w")
            .zip(get("h"))
            .ok_or("The list doesn't say how big the photos are")?;
        let size = [w as u32, h as u32];
        let wide = get("camera_angle_x").map(|a| w / 2.0 / libm::tan(a / 2.0));
        let focal = get("fl_x").or(wide).ok_or("The list has no focal length")?;
        let mut lens = Lens::flat("", size, focal);
        lens.focal[1] = get("fl_y").unwrap_or(focal);
        lens.centre = [get("cx").unwrap_or(w / 2.0), get("cy").unwrap_or(h / 2.0)];
        lens.bend = ["k1", "k2", "p1", "p2", "k3"].map(|k| get(k).unwrap_or(0.0));
        if ["k4", "k5", "k6"]
            .iter()
            .any(|k| get(k).unwrap_or(0.0) != 0.0)
        {
            return Err(
                "Those photos are from a fisheye lens, which isn't read: undistort them first"
                    .into(),
            );
        }
        let same = |l: &&Lens| {
            Lens {
                id: String::new(),
                ..(*l).clone()
            } == lens
        };
        let id = match out.lenses.iter().find(same) {
            Some(found) => found.id.clone(),
            None => {
                lens.id = format!("lens-{}", out.lenses.len() + 1);
                lens.check()?;
                out.lenses.push(lens.clone());
                lens.id
            }
        };
        let m = &frame["transform_matrix"];
        let cell = |r: usize, c: usize| {
            m[r][c]
                .as_f64()
                .ok_or_else(|| format!("Frame {n} doesn't say where it was"))
        };
        let column = |c: usize| Ok::<_, String>(DVec3::new(cell(0, c)?, cell(1, c)?, cell(2, c)?));
        let (x, y, z) = (column(0)?, column(1)?, column(2)?);
        let square = [x, y, z].iter().all(|v| (v.length() - 1.0).abs() < 1e-2);
        if !square || x.cross(y).dot(z) < 0.9 {
            return Err(format!(
                "Frame {n} is stretched or mirrored: export it again without scaling"
            ));
        }
        let turn = DQuat::from_mat3(&DMat3::from_cols(x, -y, -z)).normalize();
        let shot = Shot {
            id: stem(file),
            lens: id,
            pose: Some(Pose {
                at: column(3)?,
                turn,
            }),
            ..Shot::default()
        };
        let depth = frame["depth_file_path"].as_str().map(str::to_string);
        out.shots.push((shot, file.to_string(), depth));
    }
    done(out)
}

fn done(mut told: Told) -> Result<Told, String> {
    if told.shots.is_empty() {
        return Err("There are no photos in that list".into());
    }
    let mut taken = std::collections::BTreeSet::new();
    for (shot, ..) in &mut told.shots {
        let name = shot.id.clone();
        let mut n = 2;
        while !taken.insert(shot.id.clone()) {
            shot.id = format!("{name}-{n}");
            n += 1;
        }
    }
    Ok(told)
}

/// The name of a file without its folder and ending.
pub fn stem(file: &str) -> String {
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    name.rsplit_once('.')
        .map_or(name, |(stem, _)| stem)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec2;

    #[test]
    fn a_cloud_is_read_the_same_from_text_and_bytes() {
        let text = "ply\nformat ascii 1.0\ncomment made by hand\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nproperty float scale_0\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n0 0 0 1 2 3 0.5\n1 0 0 4 5 6 0.25\n0 1.5 0 7 8 9 1\n3 0 1 2\n";
        let read = cloud("a.ply", text.as_bytes()).unwrap();
        assert_eq!(read.points[2], [0.0, 1.5, 0.0]);
        assert_eq!(read.colors[1], [4, 5, 6]);
        assert_eq!(read.triangles, vec![[0, 1, 2]]);
        assert_eq!(read.more["scale_0"], vec![0.5, 0.25, 1.0]);
        for big in [false, true] {
            let kind = if big {
                "binary_big_endian"
            } else {
                "binary_little_endian"
            };
            let head = text.split("end_header\n").next().unwrap();
            let mut bytes = head.replace("ascii", kind).into_bytes();
            bytes.extend(b"end_header\n");
            let float = |v: f32| {
                if big {
                    v.to_be_bytes()
                } else {
                    v.to_le_bytes()
                }
            };
            for (p, c, s) in [
                ([0.0, 0.0, 0.0], [1, 2, 3], 0.5),
                ([1.0, 0.0, 0.0], [4, 5, 6], 0.25),
                ([0.0, 1.5, 0.0], [7u8, 8, 9], 1.0f32),
            ] {
                bytes.extend(p.iter().flat_map(|v| float(*v)));
                bytes.extend(c);
                bytes.extend(float(s));
            }
            bytes.push(3);
            for i in 0..3i32 {
                bytes.extend(if big {
                    i.to_be_bytes()
                } else {
                    i.to_le_bytes()
                });
            }
            assert_eq!(cloud("a.ply", &bytes).unwrap(), read);
            assert!(cloud("a.ply", &bytes[..bytes.len() - 20]).is_err());
        }
    }

    #[test]
    fn a_file_that_lies_about_its_length_is_refused() {
        let head = |n: &str| {
            format!(
                "ply\nformat binary_little_endian 1.0\nelement vertex {n}\nproperty float x\nproperty float y\nproperty float z\nend_header\n"
            )
        };
        for n in ["4000000000", "18446744073709551615", "7", "-1"] {
            assert!(cloud("a.ply", head(n).as_bytes()).is_err(), "{n}");
        }
        for junk in ["ply", "ply\nend_header", "ply\nend_header\n", "", "hello"] {
            assert!(cloud("a.ply", junk.as_bytes()).is_err(), "{junk}");
        }
        assert!(cloud("a.obj", b"v 1 2 3\nf 1 2 3\n").is_err());
        assert!(cloud("a.obj", b"v 1 2 nan\n").is_err());
    }

    /// The same photo told three ways looks at the same spot.
    #[test]
    fn other_tools_cameras_come_out_the_same() {
        let pose = Pose::looking(DVec3::new(2.0, 1.5, -1.0), DVec3::new(0.0, 0.5, 0.3));
        let back = pose.turn.conjugate();
        let t = back * -pose.at;
        let cameras = "# list\n1 OPENCV 640 480 500 501 320 240 0.01 0 0 0\n";
        let images = format!(
            "# list\n1 {} {} {} {} {} {} {} 1 photos/IMG 1.jpg\n1 2 3\n",
            back.w, back.x, back.y, back.z, t.x, t.y, t.z
        );
        let one = colmap(cameras, &images).unwrap();
        assert_eq!(one.shots[0].1, "photos/IMG 1.jpg");
        let m = DMat3::from_quat(pose.turn);
        let (x, y, z) = (m.x_axis, -m.y_axis, -m.z_axis);
        let row = |i: usize| vec![x[i], y[i], z[i], pose.at[i]];
        let doc = serde_json::json!({
            "w": 640, "h": 480, "fl_x": 500.0, "fl_y": 501.0, "cx": 320.0, "cy": 240.0, "k1": 0.01,
            "frames": [{"file_path": "photos/IMG 1.jpg", "transform_matrix": [row(0), row(1), row(2), [0, 0, 0, 1]]}],
        });
        let two = transforms(&doc.to_string()).unwrap();
        for told in [one, two] {
            let found = told.shots[0].0.pose.unwrap();
            assert!(found.at.distance(pose.at) < 1e-9);
            let spot = DVec3::new(0.1, 0.4, 0.2);
            let px = |p: &Pose| told.lenses[0].see(p.within(spot)).unwrap();
            assert!(px(&found).distance(px(&pose)) < 1e-6);
            assert!(px(&found).distance(DVec2::new(320.0, 240.0)) < 200.0);
            assert_eq!(told.shots[0].0.id, "IMG 1");
        }
        let mut mirrored = doc;
        mirrored["frames"][0]["transform_matrix"][0][0] = (-x[0]).into();
        assert!(transforms(&mirrored.to_string()).is_err());
    }
}

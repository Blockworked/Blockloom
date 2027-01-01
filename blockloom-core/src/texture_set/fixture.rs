//! Made-up maps to hold the whole way from file to screen to. None of them
//! is a picture of anything real. Every value is picked so that a swapped
//! channel, a wrong gamma, a green turned twice or a wrong size can't come out
//! looking right by chance.

use super::{Green, Role};
use glam::Vec3;
use std::collections::BTreeMap;

/// A flat picture: one RGB at every pixel.
pub type Maps = BTreeMap<Role, Map>;

#[derive(Debug, Clone, PartialEq)]
pub struct Map {
    pub size: [u32; 2],
    pub rgb: Vec<u8>,
}

impl Map {
    pub fn of(size: [u32; 2], at: impl Fn(u32, u32) -> [u8; 3]) -> Self {
        let rgb = (0..size[1]).flat_map(|y| (0..size[0]).map(move |x| [x, y]));
        Self {
            size,
            rgb: rgb.flat_map(|[x, y]| at(x, y)).collect(),
        }
    }

    pub fn png(&self) -> Result<Vec<u8>, String> {
        super::make::Made {
            slot: super::Slot::Color,
            size: self.size,
            rgb: self.rgb.clone(),
        }
        .png()
    }
}

/// Seven numbers no two of which are alike: color, then occlusion,
/// roughness and metal.
pub const COLOR: [u8; 3] = [188, 92, 38];
pub const OCCLUSION: u8 = 64;
pub const ROUGH: u8 = 153;
pub const METAL: u8 = 217;

/// One value to a map. A channel in the wrong place is a number off.
pub fn distinct(size: u32) -> Maps {
    let plain = |rgb: [u8; 3]| Map::of([size; 2], move |_, _| rgb);
    BTreeMap::from([
        (Role::BaseColor, plain(COLOR)),
        (Role::AmbientOcclusion, plain([OCCLUSION; 3])),
        (Role::Roughness, plain([ROUGH; 3])),
        (Role::Metallic, plain([METAL; 3])),
        (Role::Packed, plain([OCCLUSION, ROUGH, METAL])),
        (Role::Normal, plain([128, 128, 255])),
    ])
}

/// A relief as heights in pixels, with x to the right and y down.
fn normals(size: u32, green: Green, high: impl Fn(f32, f32) -> f32) -> Map {
    Map::of([size; 2], |x, y| {
        let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
        let right = (high(x + 0.5, y) - high(x - 0.5, y)).clamp(-3.0, 3.0);
        let down = (high(x, y + 0.5) - high(x, y - 0.5)).clamp(-3.0, 3.0);
        let g = match green {
            Green::OpenGl => down,
            Green::DirectX => -down,
        };
        let n = Vec3::new(-right, g, 1.0).normalize();
        n.to_array()
            .map(|v| ((v * 0.5 + 0.5) * 255.0).round() as u8)
    })
}

/// How far up a ridge goes before it drops, as a part of its width.
pub const CREST: f32 = 0.8;

/// A ridge `wide` pixels across that climbs slowly and falls off fast.
fn ridge(at: f32, wide: f32) -> f32 {
    let part = at.rem_euclid(wide) / wide;
    let tall = wide * 0.28;
    match part < CREST {
        true => tall * part / CREST,
        false => tall * (1.0 - part) / (1.0 - CREST),
    }
}

/// Ridges that run across the picture: each climbs slowly down the image and
/// its steep side faces down. Under a light from above the broad sides are
/// bright. Read the wrong way up, the thin ones are.
pub fn ridges(size: u32, count: u32, green: Green) -> Map {
    let wide = size as f32 / count as f32;
    normals(size, green, |_, y| ridge(y, wide))
}

/// The same ridges standing up and down the picture, to tell left from right.
pub fn ribs(size: u32, count: u32) -> Map {
    let wide = size as f32 / count as f32;
    normals(size, Green::OpenGl, |x, _| ridge(x, wide))
}

/// Squares, `count` to a side, with the top left one red and the one right of
/// it green, so its size, its top and its left can all be read off.
pub fn checker(size: u32, count: u32) -> Map {
    Map::of([size; 2], |x, y| {
        let (i, j) = (x * count / size, y * count / size);
        match (i, j) {
            (0, 0) => [200, 30, 30],
            (1, 0) => [30, 160, 50],
            _ if (i + j).is_multiple_of(2) => [225, 225, 225],
            _ => [45, 45, 45],
        }
    })
}

/// A value that looks random and is the same every time.
fn noise(x: i32, y: i32) -> f32 {
    let mut h = (x.wrapping_mul(374_761_393)).wrapping_add(y.wrapping_mul(668_265_263)) as u32;
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
}

/// Soft bumps that run on over the picture's edges.
fn cloud(x: f32, y: f32, size: f32, cells: i32) -> f32 {
    streaks(x, y, size, [cells; 2])
}

/// The same, drawn out the way fewer cells go.
fn streaks(x: f32, y: f32, size: f32, cells: [i32; 2]) -> f32 {
    let (mut sum, mut part, [mut cells, mut down]) = (0.0, 0.5, cells);
    for _ in 0..4 {
        let (fx, fy) = (x / size * cells as f32, y / size * down as f32);
        let (ix, iy) = (fx.floor() as i32, fy.floor() as i32);
        let soft = |t: f32| t * t * (3.0 - 2.0 * t);
        let (tx, ty) = (soft(fx - fx.floor()), soft(fy - fy.floor()));
        let at = |i: i32, j: i32| {
            noise(
                (ix + i).rem_euclid(cells) + cells * 31,
                (iy + j).rem_euclid(down),
            )
        };
        let top = at(0, 0) * (1.0 - tx) + at(1, 0) * tx;
        let low = at(0, 1) * (1.0 - tx) + at(1, 1) * tx;
        sum += (top * (1.0 - ty) + low * ty) * part;
        part *= 0.5;
        cells *= 2;
        down *= 2;
    }
    sum
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [u8; 3] {
    [0, 1, 2].map(|c| (a[c] + (b[c] - a[c]) * t.clamp(0.0, 1.0)).round() as u8)
}

fn gray(v: f32) -> [u8; 3] {
    [(v.clamp(0.0, 1.0) * 255.0).round() as u8; 3]
}

/// Painted iron with the paint chipped off, drawn by numbers: two metres of
/// plates with rivets. Its color, relief, roughness, metal and hollows each
/// say something the others don't.
pub fn plates(size: u32, green: Green) -> Maps {
    let full = size as f32;
    // Four plates a side, a groove round each and a rivet by every corner.
    let plate = full / 4.0;
    let edge = move |x: f32, y: f32| {
        let (px, py) = (x.rem_euclid(plate), y.rem_euclid(plate));
        px.min(plate - px).min(py).min(plate - py) / plate
    };
    let rivet = move |x: f32, y: f32| {
        let near = |v: f32| {
            let v = v.rem_euclid(plate) / plate;
            (v - 0.12).abs().min((v - 0.88).abs())
        };
        let d = near(x).hypot(near(y)) / 0.045;
        (1.0 - d * d).max(0.0).sqrt()
    };
    let chip = move |x: f32, y: f32| {
        let worn = cloud(x, y, full, 7) + (0.06 - edge(x, y)).max(0.0) * 3.5;
        ((worn - 0.56) * 14.0).clamp(0.0, 1.0)
    };
    let groove = move |x: f32, y: f32| (1.0 - edge(x, y) / 0.022).clamp(0.0, 1.0);
    let high = move |x: f32, y: f32| {
        let k = full / 512.0;
        (rivet(x, y) * 5.0 - groove(x, y) * 5.0 - chip(x, y) * 1.2 + cloud(x, y, full, 48) * 0.7)
            * k
    };
    let map = |at: &dyn Fn(f32, f32) -> [u8; 3]| {
        Map::of([size; 2], |x, y| at(x as f32 + 0.5, y as f32 + 0.5))
    };
    let rough = move |x: f32, y: f32| {
        let paint = 0.42 + cloud(x, y, full, 5) * 0.25;
        let iron = 0.24 + cloud(x, y, full, 24) * 0.3;
        paint + (iron - paint) * chip(x, y)
    };
    let hollow = move |x: f32, y: f32| 1.0 - groove(x, y) * 0.75;
    BTreeMap::from([
        (
            Role::BaseColor,
            map(&|x, y| {
                let tone = cloud(x, y, full, 9);
                let paint = mix([38.0, 92.0, 104.0], [64.0, 128.0, 138.0], tone);
                let iron = mix([150.0, 142.0, 134.0], [196.0, 190.0, 182.0], tone);
                mix(paint.map(f32::from), iron.map(f32::from), chip(x, y))
            }),
        ),
        (Role::Normal, normals(size, green, high)),
        (Role::Roughness, map(&|x, y| gray(rough(x, y)))),
        (Role::Metallic, map(&|x, y| gray(chip(x, y)))),
        (Role::AmbientOcclusion, map(&|x, y| gray(hollow(x, y)))),
        (
            Role::Height,
            map(&|x, y| gray(0.5 + high(x, y) / (full / 512.0) / 14.0)),
        ),
        (
            Role::Packed,
            map(&|x, y| {
                [
                    gray(hollow(x, y))[0],
                    gray(rough(x, y))[0],
                    gray(chip(x, y))[0],
                ]
            }),
        ),
    ])
}

/// Unpainted plaster: gray all over, no metal, and a roughness that only
/// changes how it shines.
pub fn plaster(size: u32) -> Maps {
    let full = size as f32;
    let map = |at: &dyn Fn(f32, f32) -> [u8; 3]| {
        Map::of([size; 2], |x, y| at(x as f32 + 0.5, y as f32 + 0.5))
    };
    BTreeMap::from([
        (
            Role::BaseColor,
            map(&|x, y| gray(0.62 + cloud(x, y, full, 6) * 0.16)),
        ),
        (
            Role::Roughness,
            // Polished in a band across the middle.
            map(&|x, y| {
                let band = ((y / full - 0.5).abs() * 6.0 - 0.8).clamp(0.0, 1.0);
                gray(0.22 + band * 0.6 + cloud(x, y, full, 20) * 0.1)
            }),
        ),
        (
            Role::Normal,
            normals(size, Green::OpenGl, move |x, y| {
                (cloud(x, y, full, 8) * 5.0 + cloud(x, y, full, 40) * 1.5) * full / 512.0
            }),
        ),
    ])
}

/// What a surface is at a point, all of it at once.
struct Spot {
    color: [u8; 3],
    rough: f32,
    metal: f32,
    /// 1 in the open, 0 where no light from around gets in.
    open: f32,
    /// In pixels of a picture 512 wide.
    high: f32,
}

fn surface(size: u32, green: Green, at: impl Fn(f32, f32) -> Spot) -> Maps {
    let scale = size as f32 / 512.0;
    let all: Vec<Spot> = (0..size * size)
        .map(|n| at((n % size) as f32 + 0.5, (n / size) as f32 + 0.5))
        .collect();
    let map = |of: &dyn Fn(&Spot) -> [u8; 3]| {
        Map::of([size; 2], |x, y| of(&all[(y * size + x) as usize]))
    };
    BTreeMap::from([
        (Role::BaseColor, map(&|s| s.color)),
        (
            Role::Normal,
            normals(size, green, |x, y| at(x, y).high * scale),
        ),
        (Role::Roughness, map(&|s| gray(s.rough))),
        (Role::Metallic, map(&|s| gray(s.metal))),
        (Role::AmbientOcclusion, map(&|s| gray(s.open))),
        (Role::Height, map(&|s| gray(0.6 + s.high / 24.0))),
        (
            Role::Packed,
            map(&|s| [s.open, s.rough, s.metal].map(|v| gray(v)[0])),
        ),
    ])
}

/// Boards left out in the rain, four to the picture, with their grain lying
/// across it. Wood: no metal anywhere, and hollows where it split.
pub fn timber(size: u32, green: Green) -> Maps {
    let full = size as f32;
    surface(size, green, move |x, y| {
        let board = full / 4.0;
        let down = y.rem_euclid(board) / board;
        let seam = (1.0 - down.min(1.0 - down) / 0.035).clamp(0.0, 1.0);
        let which = (y / board) as i32;
        // Every board was sawn somewhere else.
        let x = x + noise(which, 77) * full;
        let grain = streaks(x, y, full, [3, 56]);
        let split = ((streaks(x, y, full, [2, 30]) - 0.6) * 11.0).clamp(0.0, 1.0);
        let old = cloud(x, y, full, 6);
        let wood = mix(
            [112.0, 98.0, 84.0],
            [176.0, 164.0, 148.0],
            grain * 0.9 + noise(which, 5) * 0.25,
        );
        Spot {
            color: mix(wood.map(f32::from), [128.0, 104.0, 78.0], old * 0.8 - 0.1),
            rough: 0.74 + grain * 0.2,
            metal: 0.0,
            open: (1.0 - split * 0.75) * (1.0 - seam * 0.85),
            high: grain * 3.0 - split * 5.0 - seam * 9.0,
        }
    })
}

/// The back plate of a brass fitting, one picture to a plate: a rim with a
/// groove inside it, a ring round the middle and four screw heads. It is worn
/// down to bare brass where hands reach and under a dull crust elsewhere. Only
/// the bare part is metal.
pub fn brass(size: u32, green: Green) -> Maps {
    let full = size as f32;
    surface(size, green, move |x, y| {
        let (u, v) = (x / full - 0.5, y / full - 0.5);
        let rim = 0.5 - u.abs().max(v.abs());
        let round = u.hypot(v);
        let line = |d: f32, wide: f32| (1.0 - (d / wide).powi(2)).max(0.0);
        let groove = line(rim - 0.085, 0.018).max(line(round - 0.235, 0.014));
        let screw = (u.abs() - 0.335).hypot(v.abs() - 0.335);
        let head = (1.0 - (screw / 0.05).powi(2)).max(0.0).sqrt();
        let slot = match head > 0.3 {
            true => line((u.abs() - 0.335) + (v.abs() - 0.335) * 0.4, 0.009),
            false => 0.0,
        };
        let sunk = line(screw - 0.06, 0.014);
        let low = groove.max(sunk).max(slot);
        // Edges, heads and the middle get handled. A screwdriver keeps the
        // slots bare too, deep as they are.
        let handled = line(rim - 0.02, 0.05) * 0.3 + head * 0.35 + (0.2 - round).max(0.0) * 1.2;
        let worn = cloud(x, y, full, 6) * 0.75 + cloud(x, y, full, 23) * 0.3 + handled + slot * 0.4
            - groove.max(sunk) * 0.8;
        let bare = ((worn - 0.5) * 9.0).clamp(0.0, 1.0);
        let scratch = streaks(x + y * 0.3, y, full, [5, 90]);
        let tone = cloud(x, y, full, 11);
        let brass = mix([206.0, 166.0, 92.0], [236.0, 202.0, 124.0], tone);
        let crust = mix([70.0, 64.0, 48.0], [82.0, 108.0, 90.0], tone * 1.6 - 0.4);
        let (dull, clean) = (0.72 + tone * 0.2, 0.17 + scratch * 0.3);
        Spot {
            color: mix(crust.map(f32::from), brass.map(f32::from), bare),
            rough: dull + (clean - dull) * bare,
            metal: bare,
            open: 1.0 - low * 0.9,
            high: head * 9.0 - low * 9.0 - bare * 1.1
                + cloud(x, y, full, 30) * 1.0
                + line(rim - 0.03, 0.045) * 6.0,
        }
    })
}

/// A cube a metre on a side as another program would hand it over: a GLB
/// with the same maps inside it, upright on every wall, drawn by its own
/// material. Color is sRGB, green points up, and occlusion, roughness and
/// metal share a picture, as glTF has it.
pub fn cube(color: &[u8], normal: Option<&[u8]>, surface: Option<&[u8]>) -> Vec<u8> {
    use serde_json::json;
    let (mut at, mut facing, mut uv, mut right, mut order) =
        (vec![], vec![], vec![], vec![], vec![]);
    for (n, u) in [
        (Vec3::X, Vec3::NEG_Z),
        (Vec3::NEG_X, Vec3::Z),
        (Vec3::Y, Vec3::X),
        (Vec3::NEG_Y, Vec3::X),
        (Vec3::Z, Vec3::X),
        (Vec3::NEG_Z, Vec3::NEG_X),
    ] {
        let up = n.cross(u);
        let first = at.len() as u32 / 3;
        for [x, y] in [[0.0f32, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]] {
            at.extend(((n + u * (x * 2.0 - 1.0) + up * (1.0 - y * 2.0)) * 0.5).to_array());
            facing.extend(n.to_array());
            uv.extend([x, y]);
            right.extend([u.x, u.y, u.z, 1.0]);
        }
        order.extend([0, 1, 2, 0, 2, 3].map(|k| first + k));
    }
    let bytes = |all: &[f32]| {
        all.iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<u8>>()
    };
    let mut parts = vec![
        bytes(&at),
        bytes(&facing),
        bytes(&uv),
        bytes(&right),
        order.iter().flat_map(|v: &u32| v.to_le_bytes()).collect(),
    ];
    let pictures: Vec<&[u8]> = [Some(color), normal, surface]
        .into_iter()
        .flatten()
        .collect();
    parts.extend(pictures.iter().map(|p| p.to_vec()));
    let (mut bin, mut views) = (Vec::new(), Vec::new());
    for part in &parts {
        views.push(json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": part.len()}));
        bin.extend(part);
        bin.resize(bin.len().next_multiple_of(4), 0);
    }
    let textures: Vec<_> = (0..pictures.len())
        .map(|n| json!({"source": n, "sampler": 0}))
        .collect();
    let images: Vec<_> = (0..pictures.len())
        .map(|n| json!({"bufferView": n + 5, "mimeType": "image/png"}))
        .collect();
    let mut material = json!({
        "name": "Embedded",
        "pbrMetallicRoughness": {
            "baseColorTexture": {"index": 0},
            "metallicFactor": f32::from(surface.is_some()),
            "roughnessFactor": if surface.is_some() { 1.0 } else { 0.6 },
        },
    });
    if normal.is_some() {
        material["normalTexture"] = json!({"index": 1});
    }
    if surface.is_some() {
        let index = 1 + usize::from(normal.is_some());
        material["pbrMetallicRoughness"]["metallicRoughnessTexture"] = json!({"index": index});
        material["occlusionTexture"] = json!({"index": index});
    }
    let accessor = |view: u32, kind: &str, count: usize, part: u32| json!({"bufferView": view, "componentType": part, "count": count, "type": kind});
    let mut accessors = vec![
        accessor(0, "VEC3", 24, 5126),
        accessor(1, "VEC3", 24, 5126),
        accessor(2, "VEC2", 24, 5126),
        accessor(3, "VEC4", 24, 5126),
        accessor(4, "SCALAR", 36, 5125),
    ];
    accessors[0]["min"] = json!([-0.5, -0.5, -0.5]);
    accessors[0]["max"] = json!([0.5, 0.5, 0.5]);
    let doc = json!({
        "asset": {"version": "2.0", "generator": "Blockloom fixture"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0, "name": "Cube"}],
        "meshes": [{"primitives": [{
            "attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2, "TANGENT": 3},
            "indices": 4, "material": 0,
        }]}],
        "materials": [material],
        "textures": textures,
        "images": images,
        "samplers": [{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}],
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": bin.len()}],
    });
    let mut text = doc.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend((28 + text.len() as u32 + bin.len() as u32).to_le_bytes());
    for (kind, chunk) in [(b"JSON", &text), (b"BIN\0", &bin)] {
        out.extend((chunk.len() as u32).to_le_bytes());
        out.extend(kind);
        out.extend(chunk);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::look::{Picture, facts};
    use super::*;

    #[test]
    fn the_plates_tell_their_green_and_run_on_over_their_edges() {
        for green in [Green::OpenGl, Green::DirectX] {
            let normal = plates(256, green).remove(&Role::Normal).unwrap();
            let facts = facts(&Picture::of_rgb(normal.size, normal.rgb));
            assert_eq!(facts.green(), Some(green), "{facts:?}");
        }
        let maps = plates(256, Green::OpenGl);
        let color = &maps[&Role::BaseColor];
        let row = |x: u32| (0..256).map(move |y| (y * 256 + x) as usize * 3);
        let off: u32 = row(0)
            .zip(row(255))
            .map(|(a, b)| u32::from(color.rgb[a].abs_diff(color.rgb[b])))
            .sum();
        assert!(off / 256 < 12, "{}", off / 256);
        assert_eq!(maps, plates(256, Green::OpenGl));
    }

    #[test]
    fn a_ridge_is_steep_on_one_side() {
        let map = ridges(100, 1, Green::OpenGl);
        let at = |y: usize| map.rgb[y * 300 + 1];
        // Climbing down the image leans up it, and the drop leans down.
        assert!(at(40) > 128 && at(90) < 128);
        assert!(at(40).abs_diff(128) < at(90).abs_diff(128));
        let other = ridges(100, 1, Green::DirectX);
        assert_eq!(other.rgb[40 * 300 + 1], 255 - at(40));
    }
}

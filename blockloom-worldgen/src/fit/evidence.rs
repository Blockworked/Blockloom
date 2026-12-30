//! `.blockref` files: what a creator observed, kept as plain numbers beside
//! the project and never among its assets, so no exported game carries an
//! example, a picture or where it came from. A file says what it knows and
//! what it doesn't: `null` is a column nobody saw, and a missing `marks`
//! means nobody looked for trees, not that there were none.

use super::land::{Land, MAX_SIDE, Mark, Model, Spot, WATER};
use super::view::View;
use crate::source;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const VERSION: u64 = 1;
/// The most characters a note may hold.
const MAX_NOTE: usize = 2000;
const MAX_MARKS: usize = 20_000;

/// A hand-built stamp seen standing in an example.
#[derive(Clone, Debug, PartialEq)]
pub struct Stamped {
    /// The stamp's asset path.
    pub stamp: String,
    /// Its pivot, in world cells.
    pub at: [i32; 3],
    /// Quarter turns about y.
    pub turn: u8,
}

/// What an example shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    Land(Land),
    View(View),
}

/// One `.blockref`.
#[derive(Clone, Debug, PartialEq)]
pub struct Evidence {
    /// How it was taken: `world`, `graph`, `heights`, `map`, `drawing` or
    /// `photo`.
    pub source: String,
    /// The creator's own words on where it comes from and who may use it.
    pub note: String,
    /// What this tool took for granted while reading it.
    pub assumed: Vec<String>,
    pub shown: Shown,
    /// The layer under each ground block and how thick it is.
    pub soil: BTreeMap<String, (String, i32)>,
    /// What lies under the layers.
    pub rock: Option<String>,
    /// The block its water is made of.
    pub water: Option<String>,
    pub stamps: Vec<Stamped>,
}

fn rows<T>(land: &Land, cell: impl Fn(Spot) -> Option<T>) -> String
where
    T: std::fmt::Display,
{
    let row = |z: usize| {
        let cells: Vec<String> = (0..land.size[0])
            .map(|x| cell(land.at(x, z)).map_or("null".into(), |v| v.to_string()))
            .collect();
        format!("    [{}]", cells.join(","))
    };
    let rows: Vec<String> = (0..land.size[1]).map(row).collect();
    format!("[\n{}\n  ]", rows.join(",\n"))
}

fn neat(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

impl Evidence {
    pub fn land(&self) -> Option<&Land> {
        match &self.shown {
            Shown::Land(land) => Some(land),
            Shown::View(_) => None,
        }
    }

    /// The file's text. The same evidence always spells the same.
    pub fn write(&self) -> String {
        let mut members = vec![
            format!("\"version\": {VERSION}"),
            format!("\"source\": {}", Value::from(self.source.as_str())),
            format!("\"note\": {}", Value::from(self.note.as_str())),
            format!("\"assumed\": {}", json!(self.assumed)),
        ];
        if !self.soil.is_empty() {
            let soil: BTreeMap<&str, Value> = self
                .soil
                .iter()
                .map(|(k, (b, n))| (k.as_str(), json!([b, n])))
                .collect();
            members.push(format!("\"soil\": {}", json!(soil)));
        }
        if let Some(rock) = &self.rock {
            members.push(format!("\"rock\": {}", Value::from(rock.as_str())));
        }
        if let Some(water) = &self.water {
            members.push(format!("\"water\": {}", Value::from(water.as_str())));
        }
        if !self.stamps.is_empty() {
            let stamps: Vec<String> = self
                .stamps
                .iter()
                .map(|s| json!({"stamp": s.stamp, "at": s.at, "turn": s.turn}).to_string())
                .collect();
            members.push(format!(
                "\"stamps\": [\n    {}\n  ]",
                stamps.join(",\n    ")
            ));
        }
        match &self.shown {
            Shown::View(view) => members.push(format!("\"view\": {}", view.write())),
            Shown::Land(land) => {
                members.push(format!("\"origin\": {}", json!(land.origin)));
                members.push(format!("\"size\": {}", json!(land.size)));
                members.push(format!("\"scale\": {}", land.scale));
                members.push(format!("\"level\": {}", land.level));
                members.push(format!("\"covers\": {}", json!(land.names)));
                if let Some(marks) = &land.marks {
                    let marks: Vec<String> = marks
                        .iter()
                        .map(|(name, m)| {
                            let mut v = json!({"tall": [m.tall.0, m.tall.1], "at": m.at});
                            if let Some((block, far)) = &m.crown {
                                v["crown"] = json!([block, far]);
                            }
                            if let Some(m) = &m.model {
                                v["scale"] = json!([neat(m.scale.0), neat(m.scale.1)]);
                                v["radius"] = json!(neat(m.radius));
                            }
                            format!("    {}: {v}", Value::from(name.as_str()))
                        })
                        .collect();
                    members.push(match marks.is_empty() {
                        true => "\"marks\": {}".into(),
                        false => format!("\"marks\": {{\n{}\n  }}", marks.join(",\n")),
                    });
                }
                if land.spots.iter().any(|s| s.height.is_some()) {
                    members.push(format!(
                        "\"heights\": {}",
                        rows(land, |s| s.height.map(neat))
                    ));
                }
                if land.spots.iter().any(|s| s.cover.is_some()) {
                    members.push(format!("\"cover\": {}", rows(land, |s| s.cover)));
                }
                if land.spots.iter().any(|s| s.water.is_some()) {
                    members.push(format!(
                        "\"water_top\": {}",
                        rows(land, |s| s.water.map(neat))
                    ));
                }
            }
        }
        format!("{{\n  {}\n}}\n", members.join(",\n  "))
    }

    pub fn read(text: &str) -> Result<Evidence, String> {
        let doc = source::read(text)
            .map_err(|e| format!("not a reference file ({e})"))?
            .value;
        if doc["version"].as_u64() != Some(VERSION) {
            return Err("this reference is from another version: add the example again".into());
        }
        let word = |key: &str| doc[key].as_str().unwrap_or("").to_string();
        let note = word("note");
        if note.chars().count() > MAX_NOTE {
            return Err(format!("a note holds at most {MAX_NOTE} characters"));
        }
        let mut soil = BTreeMap::new();
        for (name, layer) in doc["soil"].as_object().into_iter().flatten() {
            match (layer[0].as_str(), layer[1].as_i64()) {
                (Some(block), Some(n @ 0..=64)) => {
                    soil.insert(name.clone(), (block.to_string(), n as i32));
                }
                _ => return Err(format!("soil under {name} is [block, thickness]")),
            }
        }
        let mut stamps = Vec::new();
        for s in doc["stamps"].as_array().into_iter().flatten() {
            stamps.push(Stamped {
                stamp: s["stamp"]
                    .as_str()
                    .filter(|p| !p.is_empty())
                    .ok_or("a stamp names its file")?
                    .to_string(),
                at: cell(&s["at"]).ok_or("a stamp stands at [x, y, z]")?,
                turn: (s["turn"].as_u64().unwrap_or(0) % 4) as u8,
            });
        }
        let shown = if doc["view"].is_object() {
            Shown::View(View::read(&doc["view"])?)
        } else {
            Shown::Land(read_land(&doc)?)
        };
        Ok(Evidence {
            source: word("source"),
            note,
            assumed: doc["assumed"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            shown,
            soil,
            rock: doc["rock"].as_str().map(str::to_string),
            water: doc["water"].as_str().map(str::to_string),
            stamps,
        })
    }
}

fn whole(v: &Value) -> Option<i32> {
    v.as_i64().and_then(|n| i32::try_from(n).ok())
}

fn cell(v: &Value) -> Option<[i32; 3]> {
    let a = v.as_array().filter(|a| a.len() == 3)?;
    Some([whole(&a[0])?, whole(&a[1])?, whole(&a[2])?])
}

/// How big a mark's model is, when it is one.
fn model(m: &Value) -> Option<Model> {
    let size = |v: &Value| v.as_f64().map(|v| v.clamp(0.01, 100.0));
    let (a, b) = (size(&m["scale"][0])?, size(&m["scale"][1])?);
    Some(Model {
        scale: (a.min(b), a.max(b)),
        radius: m["radius"].as_f64().unwrap_or(0.5).clamp(0.0, 16.0),
    })
}

fn read_land(doc: &Value) -> Result<Land, String> {
    let pair = |key: &str| -> Result<[i32; 2], String> {
        match doc[key].as_array().map(Vec::as_slice) {
            Some([a, b]) => whole(a).zip(whole(b)).map(|(a, b)| [a, b]),
            _ => None,
        }
        .ok_or_else(|| format!("{key} is two whole numbers"))
    };
    let origin = pair("origin")?;
    let size = pair("size")?;
    if size.iter().any(|n| !(1..=MAX_SIDE as i32).contains(n)) {
        return Err(format!("an example is 1 to {MAX_SIDE} samples a side"));
    }
    let size = size.map(|n| n as usize);
    let scale = whole(&doc["scale"])
        .filter(|s| (1..=64).contains(s))
        .ok_or("scale is 1 to 64 blocks a sample")?;
    let names: Vec<String> = doc["covers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let mut spots = vec![Spot::default(); size[0] * size[1]];
    let mut fill = |key: &str, set: &dyn Fn(&mut Spot, f64) -> Result<(), String>| {
        if doc[key].is_null() {
            return Ok(());
        }
        let wrong = || format!("{key} is {} rows of {} columns", size[1], size[0]);
        let rows = doc[key]
            .as_array()
            .filter(|r| r.len() == size[1])
            .ok_or_else(wrong)?;
        for (z, row) in rows.iter().enumerate() {
            let row = row
                .as_array()
                .filter(|r| r.len() == size[0])
                .ok_or_else(wrong)?;
            for (x, v) in row.iter().enumerate() {
                if v.is_null() {
                    continue;
                }
                let v = v
                    .as_f64()
                    .filter(|v| v.is_finite() && v.abs() < 1e7)
                    .ok_or_else(|| {
                        format!("{key} holds numbers, or null where nothing was seen")
                    })?;
                set(&mut spots[z * size[0] + x], v)?;
            }
        }
        Ok::<(), String>(())
    };
    fill("heights", &|s, v| {
        s.height = Some(v);
        Ok(())
    })?;
    fill("cover", &|s, v| {
        if v < 0.0 || v as usize >= names.len() || v.fract() != 0.0 {
            return Err(format!(
                "cover {v} is not one of the {} covers",
                names.len()
            ));
        }
        s.cover = Some(v as u16);
        Ok(())
    })?;
    fill("water_top", &|s, v| {
        s.water = Some(v);
        Ok(())
    })?;
    let marks = match &doc["marks"] {
        Value::Object(map) => {
            let mut marks = BTreeMap::new();
            for (name, m) in map {
                let at: Option<Vec<[i32; 3]>> = m["at"]
                    .as_array()
                    .filter(|a| a.len() <= MAX_MARKS)
                    .and_then(|a| a.iter().map(cell).collect());
                let end = [0, 1].map(|a| origin[a] + size[a] as i32 * scale);
                let at = at
                    .filter(|at| {
                        at.iter().all(|p| {
                            (origin[0]..end[0]).contains(&p[0])
                                && (origin[1]..end[1]).contains(&p[2])
                        })
                    })
                    .ok_or_else(|| {
                        format!("{name} stands at [x, y, z] cells inside the example, at most {MAX_MARKS}")
                    })?;
                let tall =
                    [&m["tall"][0], &m["tall"][1]].map(|v| whole(v).unwrap_or(1).clamp(1, 64));
                marks.insert(
                    name.clone(),
                    Mark {
                        at,
                        tall: (tall[0], tall[1].max(tall[0])),
                        crown: m["crown"][0].as_str().map(|b| {
                            let far = whole(&m["crown"][1]).unwrap_or(2).clamp(1, 12);
                            (b.to_string(), far)
                        }),
                        model: model(m),
                    },
                );
            }
            Some(marks)
        }
        _ => None,
    };
    Ok(Land {
        origin,
        size,
        scale,
        level: doc["level"].as_bool().unwrap_or(true),
        names,
        spots,
        marks,
    })
}

/// Bits of a picture, rows top down: red, green, blue and how solid.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl Picture {
    /// The mean of the pixels one sample stands for, or `None` where most
    /// of them are see-through.
    fn sample(&self, x: usize, z: usize, size: [usize; 2]) -> Option<[f64; 3]> {
        let span = |n: usize, of: usize, pixels: usize| {
            let a = n * pixels / of;
            let b = ((n + 1) * pixels / of).max(a + 1);
            a..b.min(pixels)
        };
        let (mut sum, mut seen, mut all) = ([0.0; 3], 0usize, 0usize);
        for py in span(z, size[1], self.height) {
            for px in span(x, size[0], self.width) {
                let at = &self.rgba[(py * self.width + px) * 4..][..4];
                all += 1;
                if at[3] >= 128 {
                    seen += 1;
                    for (s, v) in sum.iter_mut().zip(at) {
                        *s += f64::from(*v);
                    }
                }
            }
        }
        (seen * 2 > all).then(|| sum.map(|s| s / seen as f64))
    }

    /// The colour in the middle of a sample, for maps where a mean of two
    /// covers would be a third.
    fn point(&self, x: usize, z: usize, size: [usize; 2]) -> Option<[f64; 3]> {
        let px = (x * 2 + 1) * self.width / (size[0] * 2);
        let py = (z * 2 + 1) * self.height / (size[1] * 2);
        let at = &self.rgba[(py * self.width + px) * 4..][..4];
        (at[3] >= 128).then(|| [0, 1, 2].map(|k| f64::from(at[k])))
    }
}

/// How a flat picture maps onto the land.
pub struct Frame {
    pub origin: [i32; 2],
    /// Blocks from one sample to the next.
    pub scale: i32,
    /// Blocks the picture is wide.
    pub width: i32,
}

impl Frame {
    fn size(&self, p: &Picture) -> Result<[usize; 2], String> {
        let w = self.width / self.scale;
        let d = (f64::from(w) * p.height as f64 / p.width as f64).round() as i32;
        if w < 16 || d < 16 || w as usize > MAX_SIDE || d as usize > MAX_SIDE {
            return Err(format!(
                "a picture {} blocks wide read every {} makes {w} by {d} samples: give 16 to {MAX_SIDE} on each side",
                self.width, self.scale
            ));
        }
        Ok([w as usize, d as usize])
    }
}

/// Land from a height picture: `dark` and `light` are the heights black and
/// white stand for, or `None` when only the shape is known.
pub fn from_heights(
    p: &Picture,
    frame: &Frame,
    dark: Option<f64>,
    light: Option<f64>,
    relief: f64,
) -> Result<Land, String> {
    let size = frame.size(p)?;
    let level = dark.is_some() && light.is_some();
    let (dark, light) = (
        dark.unwrap_or(0.0),
        light.unwrap_or(dark.unwrap_or(0.0) + relief),
    );
    let mut spots = Vec::with_capacity(size[0] * size[1]);
    for z in 0..size[1] {
        for x in 0..size[0] {
            spots.push(Spot {
                height: p.sample(x, z, size).map(|c| {
                    let grey = (c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722) / 255.0;
                    dark + (light - dark) * grey
                }),
                ..Spot::default()
            });
        }
    }
    Ok(Land {
        origin: frame.origin,
        size,
        scale: frame.scale,
        level,
        names: Vec::new(),
        spots,
        marks: None,
    })
}

/// How far two colours are apart before they count as different things.
const NEAR: f64 = 40.0;

/// The legend entry a colour belongs to, or `None` when it is none of them
/// or could be two.
pub fn legend(colour: [f64; 3], key: &[(String, [u8; 3])]) -> Option<usize> {
    let mut far: Vec<(f64, usize)> = key
        .iter()
        .enumerate()
        .map(|(n, (_, k))| {
            let d: f64 = (0..3).map(|i| (colour[i] - f64::from(k[i])).powi(2)).sum();
            (d.sqrt(), n)
        })
        .collect();
    far.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let first = far.first().filter(|f| f.0 <= NEAR)?;
    let doubt = far
        .iter()
        .skip(1)
        .find(|f| key[f.1].0 != key[first.1].0)
        .is_some_and(|f| f.0 < first.0 * 1.25 + 4.0);
    (!doubt).then_some(first.1)
}

/// Land from a coloured map read through a legend of names and colours. A
/// colour the legend leaves out is unknown, never the nearest guess.
pub fn from_map(p: &Picture, frame: &Frame, key: &[(String, [u8; 3])]) -> Result<Land, String> {
    if key.is_empty() {
        return Err("a coloured map needs a legend: say which colour is which block".into());
    }
    let size = frame.size(p)?;
    let mut names: Vec<String> = Vec::new();
    for (name, _) in key {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    let mut spots = Vec::with_capacity(size[0] * size[1]);
    for z in 0..size[1] {
        for x in 0..size[0] {
            let cover = p
                .point(x, z, size)
                .and_then(|c| legend(c, key))
                .and_then(|n| names.iter().position(|m| *m == key[n].0))
                .map(|n| n as u16);
            spots.push(Spot {
                cover,
                ..Spot::default()
            });
        }
    }
    let known = spots.iter().filter(|s| s.cover.is_some()).count();
    if known * 4 < spots.len() {
        return Err(format!(
            "the legend explains only {}% of this map: add the colours it is missing",
            known * 100 / spots.len()
        ));
    }
    Ok(Land {
        origin: frame.origin,
        size,
        scale: frame.scale,
        level: false,
        names,
        spots,
        marks: None,
    })
}

/// Two readings of one place, a height picture and a coloured map, as one.
pub fn join(heights: Land, map: Land) -> Result<Land, String> {
    if heights.size != map.size {
        return Err(format!(
            "the height picture reads as {:?} samples and the map as {:?}: use pictures of the same shape",
            heights.size, map.size
        ));
    }
    let water = map.cover(WATER);
    let mut land = heights;
    land.names = map.names;
    for (a, b) in land.spots.iter_mut().zip(&map.spots) {
        a.cover = b.cover;
        // The picture shows the water's own top there, not the bed.
        if b.cover.is_some() && b.cover == water {
            a.water = a.height.take();
        }
    }
    Ok(land)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Evidence {
        let spots = (0..20 * 18)
            .map(|n| Spot {
                height: (n % 7 != 0).then(|| f64::from(n % 11) + 0.25),
                cover: (n % 5 != 0).then_some((n % 3) as u16),
                water: (n % 3 == 2).then_some(12.0),
            })
            .collect();
        let mut marks = BTreeMap::from([(
            "wood".to_string(),
            Mark {
                model: None,
                at: vec![[-3, 9, 4], [5, 8, 6]],
                tall: (4, 6),
                crown: Some(("leaves".into(), 2)),
            },
        )]);
        marks.insert(
            "Pine".to_string(),
            Mark {
                at: vec![[0, 3, 2]],
                tall: (1, 1),
                crown: None,
                model: Some(Model {
                    scale: (0.8, 1.4),
                    radius: 1.0,
                }),
            },
        );
        Evidence {
            source: "world".into(),
            note: "my own \"old\" island".into(),
            assumed: vec!["wood, leaves are things on the land".into()],
            shown: Shown::Land(Land {
                origin: [-8, 0],
                size: [20, 18],
                scale: 1,
                level: true,
                names: vec!["grass".into(), "sand".into(), WATER.into()],
                spots,
                marks: Some(marks),
            }),
            soil: BTreeMap::from([("grass".into(), ("dirt".into(), 3))]),
            rock: Some("stone".into()),
            water: Some("water".into()),
            stamps: vec![Stamped {
                stamp: "stamps/hut.blockstamp".into(),
                at: [4, 9, 4],
                turn: 3,
            }],
        }
    }

    #[test]
    fn evidence_reads_back_as_written() {
        let e = sample();
        let text = e.write();
        assert_eq!(Evidence::read(&text).unwrap(), e);
        assert_eq!(Evidence::read(&text).unwrap().write(), text);
        // Not looked for is not none there.
        let mut blind = e;
        if let Shown::Land(land) = &mut blind.shown {
            land.marks = None;
        }
        assert_eq!(Evidence::read(&blind.write()).unwrap(), blind);
    }

    #[test]
    fn broken_evidence_says_what_is_wrong() {
        let text = sample().write();
        let bad = |from: &str, to: &str| {
            let broken = text.replacen(from, to, 1);
            assert_ne!(broken, text, "{from}");
            Evidence::read(&broken).unwrap_err()
        };
        assert!(bad("\"version\": 1", "\"version\": 9").contains("another version"));
        assert!(bad("\"size\": [20,18]", "\"size\": [20,19]").contains("19 rows"));
        assert!(bad("\"scale\": 1", "\"scale\": 0").contains("1 to 64"));
        assert!(bad("[5,8,6]", "[500,8,6]").contains("inside the example"));
        assert!(bad("\"note\"", "\"source\"").contains("twice"));
        assert!(Evidence::read("[]").is_err());
    }

    #[test]
    fn a_map_leaves_out_what_its_legend_does() {
        let key = vec![
            ("grass".to_string(), [60, 160, 60]),
            ("sand".to_string(), [220, 200, 120]),
            (WATER.to_string(), [40, 80, 200]),
        ];
        let (w, h) = (40, 32);
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let c: [u8; 4] = match (x, y) {
                    (0..8, _) => [40, 82, 198, 255],
                    (8..16, _) => [221, 199, 121, 255],
                    // Purple is nobody's, and the corner is see-through.
                    (30.., 0..8) => [160, 20, 160, 255],
                    (30.., 8..12) => [60, 160, 60, 0],
                    _ => [60, 160, 60, 255],
                };
                rgba.extend(c);
            }
        }
        let p = Picture {
            width: w,
            height: h,
            rgba,
        };
        let frame = Frame {
            origin: [0, 0],
            scale: 2,
            width: 80,
        };
        let land = from_map(&p, &frame, &key).unwrap();
        assert_eq!((land.size, land.level), ([40, 32], false));
        assert_eq!(land.at(2, 2).cover, Some(2));
        assert_eq!(land.at(10, 2).cover, Some(1));
        assert_eq!(land.at(20, 2).cover, Some(0));
        assert_eq!(land.at(34, 2).cover, None, "not in the legend");
        assert_eq!(land.at(34, 10).cover, None, "see-through");
        assert!(land.marks.is_none() && land.at(2, 2).height.is_none());
        let short = &key[1..2];
        assert!(
            from_map(&p, &frame, short)
                .unwrap_err()
                .contains("legend explains only")
        );

        let grey = Picture {
            width: w,
            height: h,
            rgba: (0..w * h)
                .flat_map(|n| {
                    let v = (n % w * 6) as u8;
                    [v, v, v, 255]
                })
                .collect(),
        };
        let up = from_heights(&grey, &frame, Some(10.0), Some(61.0), 0.0).unwrap();
        assert!(up.level && (up.at(10, 0).height.unwrap() - 22.0).abs() < 0.1);
        let shape = from_heights(&grey, &frame, None, None, 30.0).unwrap();
        assert!(!shape.level);
        let both = join(up, land).unwrap();
        assert!(both.at(2, 2).height.is_none() && both.at(2, 2).water.is_some());
        assert!(both.at(20, 2).height.is_some());
    }

    #[test]
    fn a_colour_between_two_entries_is_neither() {
        let key = vec![
            ("a".to_string(), [100, 100, 100]),
            ("b".to_string(), [130, 100, 100]),
        ];
        assert_eq!(legend([100.0, 100.0, 100.0], &key), Some(0));
        assert_eq!(legend([115.0, 100.0, 100.0], &key), None);
        assert_eq!(legend([128.0, 101.0, 100.0], &key), Some(1));
    }
}

//! Pictures of land side by side: the example, then the match on seeds it
//! was never fitted on, drawn the same way so an eye can judge what the
//! numbers claim.

use super::land::{Land, WATER};
use super::view::{RAYS, View};
use blockloom_plugin_sdk::serde_json::{Value, json};

const GAP: usize = 4;
const BACK: [u8; 3] = [0x1e, 0x23, 0x29];
/// A column nobody saw.
const UNKNOWN: [[u8; 3]; 2] = [[0x3a, 0x3f, 0x47], [0x30, 0x35, 0x3c]];

/// One tile of a picture.
#[derive(Clone)]
pub struct Tile {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[u8; 3]>,
}

fn shade(c: [u8; 3], by: f64) -> [u8; 3] {
    c.map(|v| (f64::from(v) * by).round().clamp(0.0, 255.0) as u8)
}

/// `land` from above, lit from the north-west, at most `edge` pixels on a
/// side. Land without covers shows its height as grey.
pub fn map(land: &Land, edge: usize, colour: &dyn Fn(&str) -> [u8; 3]) -> Tile {
    let [w, d] = land.size;
    let step = w.max(d).div_ceil(edge).max(1);
    let (tw, th) = (w.div_ceil(step), d.div_ceil(step));
    let colours: Vec<[u8; 3]> = land.names.iter().map(|n| colour(n)).collect();
    let heights = || land.spots.iter().filter_map(|s| s.water.or(s.height));
    let (lo, hi) = heights().fold((f64::MAX, f64::MIN), |(a, b), h| (a.min(h), b.max(h)));
    let mut pixels = Vec::with_capacity(tw * th);
    for z in 0..th {
        for x in 0..tw {
            let s = land.at(x * step, z * step);
            let top = |x: usize, z: usize| {
                let s = land.at(x * step, z * step);
                s.water.or(s.height)
            };
            let base = match (s.cover, s.height) {
                (Some(c), _) => colours[c as usize],
                (None, Some(h)) => {
                    let g = (60.0 + 170.0 * (h - lo) / (hi - lo).max(1.0)) as u8;
                    [g, g, g]
                }
                (None, None) => {
                    pixels.push(UNKNOWN[(x / 3 + z / 3) % 2]);
                    continue;
                }
            };
            let here = top(x, z);
            let near = [
                x.checked_sub(1).and_then(|x| top(x, z)),
                z.checked_sub(1).and_then(|z| top(x, z)),
            ];
            let rise: f64 =
                near.iter().filter_map(|n| Some(here? - (*n)?)).sum::<f64>() / step as f64;
            // Higher ground is a little brighter, so plateaus tell apart.
            let high = here.map_or(0.0, |h| (h - lo) / (hi - lo).max(12.0) - 0.5);
            pixels.push(shade(
                base,
                1.0 + (rise * 0.13).clamp(-0.45, 0.35) + high * 0.3,
            ));
        }
    }
    if let Some(marks) = &land.marks {
        for (name, m) in marks {
            let c = shade(colour(m.crown.as_ref().map_or(name, |c| &c.0)), 0.75);
            for p in &m.at {
                let at = [
                    (p[0] - land.origin[0]) / land.scale,
                    (p[2] - land.origin[1]) / land.scale,
                ]
                .map(|v| v as usize / step);
                if at[0] < tw && at[1] < th {
                    pixels[at[1] * tw + at[0]] = c;
                }
            }
        }
    }
    Tile {
        width: tw,
        height: th,
        pixels,
    }
}

/// A view as its skyline over the ground's shares.
pub fn view(v: &View, edge: usize, colour: &dyn Fn(&str) -> [u8; 3]) -> Tile {
    let (w, h) = (edge, (edge * 2 / 3).max(8));
    let row = |up: f64| ((v.top - up) / v.fov[1] * h as f64).clamp(0.0, h as f64) as usize;
    let mut shares: Vec<(&String, f64)> = v.shares.iter().map(|(k, s)| (k, *s)).collect();
    // The far ground first, water with it.
    shares.sort_by(|a, b| {
        (b.0 == WATER)
            .cmp(&(a.0 == WATER))
            .then(a.1.total_cmp(&b.1))
    });
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let ray = x * RAYS / w;
            let line = v.skyline[ray].map(row);
            pixels.push(match line {
                None => UNKNOWN[(x / 3 + y / 3) % 2],
                Some(line) if y < line => [0x8f, 0xb8, 0xe0],
                Some(line) => {
                    let mut deep = (y - line) as f64 / (h - line).max(1) as f64;
                    let mut pick = shares.last().map_or("", |s| s.0.as_str());
                    for (name, share) in &shares {
                        if deep < *share {
                            pick = name;
                            break;
                        }
                        deep -= share;
                    }
                    colour(pick)
                }
            });
        }
    }
    Tile {
        width: w,
        height: h,
        pixels,
    }
}

/// Tiles in rows, as the picture an editor panel draws.
pub fn sheet(rows: &[Vec<Tile>]) -> Value {
    let rows: Vec<&Vec<Tile>> = rows.iter().filter(|r| !r.is_empty()).collect();
    let wide = rows
        .iter()
        .map(|r| r.iter().map(|t| t.width + GAP).sum::<usize>() - GAP)
        .max()
        .unwrap_or(1);
    let tall = rows
        .iter()
        .map(|r| r.iter().map(|t| t.height).max().unwrap_or(0) + GAP)
        .sum::<usize>()
        .saturating_sub(GAP)
        .max(1);
    let mut pixels = vec![BACK; wide * tall];
    let mut y = 0;
    for row in rows {
        let mut x = 0;
        for t in row {
            for (n, line) in t.pixels.chunks(t.width).enumerate() {
                pixels[(y + n) * wide + x..][..t.width].copy_from_slice(line);
            }
            x += t.width + GAP;
        }
        y += row.iter().map(|t| t.height).max().unwrap_or(0) + GAP;
    }
    let mut rgb = String::with_capacity(pixels.len() * 6);
    for [r, g, b] in &pixels {
        rgb.push_str(&format!("{r:02x}{g:02x}{b:02x}"));
    }
    json!({"width": wide, "height": tall, "rgb": rgb, "sampling": "nearest"})
}

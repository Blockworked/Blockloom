//! What a draft would grow, drawn from above or cut through. It is grown the
//! way the scene's own land is, at a coarser step, so a preview shows the
//! water, roads, buildings and plants a finished world has.

use blockloom_core::components::ActorComponent;
use blockloom_core::material::Tilemap;
use blockloom_core::project::Actor;
use blockloom_core::scene::Visual;
use blockloom_core::vfs;
use blockloom_core::worldgen::kernel::edit;
use blockloom_core::worldgen::seen::Seen;
use blockloom_core::worldgen::skin::Skin;
use blockloom_core::worldgen::{Form, Place, Report, grow_from};
use serde_json::{Value, json};
use std::path::PathBuf;

/// Samples along a side of the previewed land.
pub(super) const SIDE: u32 = 257;
const WATER: [u8; 3] = [0x35, 0x6f, 0xa8];
const SKY: [u8; 3] = [0x1e, 0x23, 0x29];
const WAY: [u8; 3] = [0xd8, 0xc9, 0xa4];
const BUILT: [u8; 3] = [0xe8, 0x4a, 0x3c];

/// A folder that is only ever in memory.
struct Held(PathBuf);

impl Drop for Held {
    fn drop(&mut self) {
        vfs::release(&self.0, |_| false);
    }
}

pub(super) fn hex(color: &str) -> [u8; 3] {
    let digits = color.trim_start_matches('#');
    let byte = |n: usize| {
        let pair = digits.get(n..n + 2);
        pair.and_then(|p| u8::from_str_radix(p, 16).ok())
            .unwrap_or(0x80)
    };
    [byte(0), byte(2), byte(4)]
}

/// A world grown apart from the project, read back as it would stand.
pub(super) struct Fresh {
    pub seen: Seen,
    /// A solid's ground, for what lies under its highest.
    skin: Option<Skin>,
    pub actors: Vec<Actor>,
    report: Report,
}

/// What `text` grows from `seed`. Nothing of it reaches the project. `most`
/// is the finest a Terrain is grown.
pub(super) fn grown(
    place: Place,
    owner: &str,
    text: &str,
    seed: i64,
    most: u32,
) -> Result<Fresh, String> {
    let mut actors = place.actors.to_vec();
    for actor in actors.iter_mut().filter(|a| a.id == owner) {
        if let Some(ActorComponent::Terrain { terrain }) = actor.components.get_mut("Terrain") {
            terrain.resolution = terrain.resolution.min(most);
        }
    }
    let coarse = Place {
        actors: &actors,
        ..place
    };
    let growth = grow_from(coarse, owner, Some(seed), Some(text))?;
    let folder = std::env::temp_dir().join(format!("grown-{}", uuid::Uuid::new_v4()));
    let held = Held(folder);
    vfs::hold(&held.0, growth.files.iter().cloned());
    let report = growth.report.clone();
    growth.apply(&mut actors);
    let dirs: Vec<&std::path::Path> = std::iter::once(held.0.as_path()).chain(place.dir).collect();
    let me = actors
        .iter()
        .find(|a| a.id == owner)
        .ok_or("Nothing grew")?;
    let solid = me.components.worldgen().map(|w| w.form) == Some(Form::Solid);
    Ok(Fresh {
        skin: match solid {
            true => Some(Skin::read(&dirs, &actors, me)?),
            false => None,
        },
        seen: Seen::read(&dirs, &actors, owner)?,
        actors,
        report,
    })
}

/// The land with the colours it is drawn in.
struct Drawn {
    seen: Seen,
    skin: Option<Skin>,
    side: usize,
    colour: Vec<[u8; 3]>,
    things: Vec<[u8; 3]>,
}

/// A colour that is light, as it is written.
fn written(light: [f32; 3]) -> [u8; 3] {
    light.map(|v| {
        let v = match v <= 0.003_130_8 {
            true => v * 12.92,
            false => 1.055 * v.powf(1.0 / 2.4) - 0.055,
        };
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    })
}

impl Drawn {
    fn new(fresh: Fresh, owner: &str) -> Result<Self, String> {
        let Fresh {
            seen, skin, actors, ..
        } = fresh;
        let side = seen.shape.side as usize;
        if let Some(skin) = skin {
            let colour = (0..side * side).map(|k| {
                let [x, z] = seen.spot(k).map(|v| v * 0.9995 + 0.0013);
                skin.top(x, z).map_or(SKY, |top| written(top.colour))
            });
            return Ok(Self {
                colour: colour.collect(),
                things: Vec::new(),
                skin: Some(skin),
                side,
                seen,
            });
        }
        let grown = actors.iter().find(|a| a.id == owner);
        let terrain = grown
            .and_then(|a| a.components.terrain())
            .ok_or("Nothing grew")?;
        let layers: Vec<[u8; 3]> = terrain.layers.iter().map(|l| hex(&l.color)).collect();
        let colour = seen.covers.iter().map(|w| {
            let mut out = [0.0f32; 3];
            let all: f32 = w.iter().map(|w| f32::from(*w)).sum::<f32>().max(1.0);
            for (w, layer) in w.iter().zip(&layers) {
                for (o, c) in out.iter_mut().zip(layer) {
                    *o += f32::from(*c) * f32::from(*w) / all;
                }
            }
            out.map(|c| c.round() as u8)
        });
        Ok(Self {
            side,
            skin: None,
            colour: colour.collect(),
            things: terrain.scatter.iter().map(|l| hex(&l.color)).collect(),
            seen,
        })
    }

    fn ground(&self, k: usize) -> f32 {
        self.seen.ground.samples[k] * self.seen.shape.height
    }

    /// Lit from the north west.
    fn lit(&self, i: usize, j: usize) -> [u8; 3] {
        let k = j * self.side + i;
        if let Some(level) = self.seen.water[k] {
            let deep = ((level - self.ground(k)) / 8.0).clamp(0.0, 1.0);
            return edit::shade(WATER, 1.1 - 0.45 * deep);
        }
        let step = self.step();
        let west = self.ground(j * self.side + i.saturating_sub(1));
        let north = self.ground(j.saturating_sub(1) * self.side + i);
        let rise = (self.ground(k) * 2.0 - west - north) / step.max(1e-3);
        edit::shade(self.colour[k], (1.0 + rise * 0.55).clamp(0.45, 1.5))
    }

    fn step(&self) -> f32 {
        self.seen.shape.size[0] / (self.side - 1) as f32
    }
}

pub(super) fn answer(
    place: Place,
    owner: &Actor,
    text: &str,
    args: &Value,
) -> Result<Value, String> {
    let own = owner.components.worldgen().map_or(0, |w| w.seed);
    let seed = edit::seed(args, own)?;
    let form = owner.components.worldgen().map(|w| w.form);
    let flat = matches!(form, Some(Form::Side | Form::Above));
    let (picture, report) = match flat {
        true => tiles(place, owner, text, seed)?,
        false => {
            let mut fresh = grown(place, &owner.id, text, seed, SIDE)?;
            let report = std::mem::take(&mut fresh.report);
            (land(&Drawn::new(fresh, &owner.id)?, args)?, report)
        }
    };
    let generator = blockloom_core::worldgen::compile(place, &owner.id, text)?.generator_id();
    let view = args["view"].as_str().unwrap_or("map");
    Ok(json!({
        "generator": format!("{generator:016x}"),
        "token": args["token"].clone(),
        "seed": seed,
        "view": view,
        "report": report,
        "summary": super::summary(&report),
        "picture": edit::picture(picture.size[0] as i64, picture.size[1] as i64, &picture.pixels),
        "bounds": picture.bounds,
    }))
}

struct Picture {
    size: [usize; 2],
    pixels: Vec<[u8; 3]>,
    /// What it shows, in words.
    bounds: String,
}

/// Land from above, or cut through.
fn land(seen: &Drawn, args: &Value) -> Result<Picture, String> {
    let view = args["view"].as_str().unwrap_or("map");
    let half = seen.seen.shape.size.map(|s| s / 2.0);
    let (w, h, pixels, bounds) = match view {
        "map" => {
            let pixels = map(seen);
            let bounds = format!(
                "X {:.0} to {:.0}, Z {:.0} to {:.0}",
                -half[0], half[0], -half[1], half[1]
            );
            (seen.side, seen.side, pixels, bounds)
        }
        "slice" => {
            let z = args["z"].as_f64().unwrap_or(0.0) as f32;
            if z.abs() > half[1] {
                return Err(format!(
                    "Z {z} is off the land: it runs from {:.0} to {:.0}",
                    -half[1], half[1]
                ));
            }
            let (h, pixels, [lo, hi]) = slice(seen, z);
            let bounds = format!(
                "X {:.0} to {:.0}, {lo:.0} to {hi:.0} metres up, Z {z}",
                -half[0], half[0]
            );
            (seen.side, h, pixels, bounds)
        }
        other => return Err(format!("no preview view called {other} (try map or slice)")),
    };
    Ok(Picture {
        size: [w, h],
        pixels,
        bounds,
    })
}

/// The most pixels along a picture of tiles.
const WIDE: usize = 768;

/// A tile map as it looks, its tiles small.
fn tiles(place: Place, owner: &Actor, text: &str, seed: i64) -> Result<(Picture, Report), String> {
    let growth = grow_from(place, &owner.id, Some(seed), Some(text))?;
    let report = growth.report.clone();
    let mut actors = place.actors.to_vec();
    growth.apply(&mut actors);
    let me = actors.iter().find(|a| a.id == owner.id);
    let Some(Visual::Tilemap { tilemap }) = me.and_then(Actor::visual) else {
        return Err("Nothing grew".into());
    };
    let [w, h] = [tilemap.width, tilemap.height].map(|v| v as usize);
    let each = (WIDE / w.max(h)).clamp(1, 16);
    let look = TileLook::new(place, tilemap, each);
    let size = [w * each, h * each];
    let mut pixels = vec![SKY; size[0] * size[1]];
    for (k, tile) in tilemap.tiles.iter().enumerate() {
        let Ok(tile) = usize::try_from(*tile) else {
            continue;
        };
        for n in 0..each * each {
            let (x, y) = (k % w * each + n % each, k / w * each + n / each);
            let under = &mut pixels[y * size[0] + x];
            *under = look.pixel(tile, n, *under);
        }
    }
    // What stands on it, where its foot is.
    let at = owner.placement().position;
    for actor in actors.iter().filter(|a| {
        a.parent() == Some(owner.id.as_str()) && blockloom_core::prefab::link(a).is_some()
    }) {
        let p = actor.placement().position;
        if let Some((i, j)) = tilemap.cell_at_local([p[0] - at[0], p[1] - at[1] + 0.01]) {
            for n in 0..each * each {
                let (x, y) = (i as usize * each + n % each, j as usize * each + n / each);
                pixels[y * size[0] + x] = BUILT;
            }
        }
    }
    let bounds = format!("{w} by {h} tiles");
    Ok((
        Picture {
            size,
            pixels,
            bounds,
        },
        report,
    ))
}

/// Every tile of a sheet, shrunk to `each` pixels a side.
struct TileLook {
    each: usize,
    /// Tile by tile, or none where the sheet can't be read.
    pixels: Option<Vec<[u8; 4]>>,
}

impl TileLook {
    fn new(place: Place, map: &Tilemap, each: usize) -> Self {
        let read = || {
            let file = blockloom_core::assets::resolve(place.dir?, map.tileset.trim())?;
            let sheet = image::load_from_memory(&vfs::read(&file).ok()?).ok()?;
            let [across, down] = [map.sheet_columns, map.sheet_rows].map(|v| v.max(1));
            let small = image::imageops::resize(
                &sheet.to_rgba8(),
                across * each as u32,
                down * each as u32,
                image::imageops::FilterType::Triangle,
            );
            let each = each as u32;
            let tiles = (0..across * down).flat_map(|tile| {
                let [x, y] = [tile % across * each, tile / across * each];
                (0..each * each).map(move |n| [x + n % each, y + n / each])
            });
            Some(tiles.map(|[x, y]| small.get_pixel(x, y).0).collect())
        };
        Self {
            each,
            pixels: read(),
        }
    }

    fn pixel(&self, tile: usize, n: usize, under: [u8; 3]) -> [u8; 3] {
        let Some(pixels) = &self.pixels else {
            // No sheet yet: any colour that tells one tile from the next.
            let hue = blockloom_core::worldgen::kernel::revision(&tile.to_string());
            return [0, 8, 16].map(|shift| 72 + (hue >> shift & 0x7f) as u8);
        };
        let Some([r, g, b, a]) = pixels.get(tile * self.each * self.each + n) else {
            return under;
        };
        let a = f32::from(*a) / 255.0;
        let mix = |over: u8, under: u8| f32::from(over) * a + f32::from(under) * (1.0 - a);
        [mix(*r, under[0]), mix(*g, under[1]), mix(*b, under[2])].map(|v| v.round() as u8)
    }
}

fn map(drawn: &Drawn) -> Vec<[u8; 3]> {
    let (seen, side) = (&drawn.seen, drawn.side);
    let mut pixels: Vec<[u8; 3]> = (0..side * side)
        .map(|k| drawn.lit(k % side, k / side))
        .collect();
    for thing in &seen.things {
        if let Some(k) = seen.nearest(thing.at[0], thing.at[2]) {
            pixels[k] = edit::shade(drawn.things[thing.layer], 0.8);
        }
    }
    let step = drawn.step();
    for way in seen.ways.iter().filter(|w| !w.river) {
        for p in way.line(0.75) {
            for off in [-1.5, 0.0, 1.5] {
                for at in [[p[0] + off, p[2]], [p[0], p[2] + off]] {
                    if let Some(k) = seen.nearest(at[0], at[1]) {
                        pixels[k] = WAY;
                    }
                }
            }
        }
    }
    for built in &seen.built {
        let square = [[0.0, 0.0], [step, 0.0], [0.0, step], [step, step]];
        // An object is a dot, a building four of them.
        for off in &square[..if built.object { 1 } else { 4 }] {
            if let Some(k) = seen.nearest(built.at[0] + off[0], built.at[2] + off[1]) {
                pixels[k] = BUILT;
            }
        }
    }
    pixels
}

/// The land cut along X at `z`, highest at the top, with how high the
/// picture reaches.
fn slice(drawn: &Drawn, z: f32) -> (usize, Vec<[u8; 3]>, [f32; 2]) {
    let (seen, side) = (&drawn.seen, drawn.side);
    let j = ((z / seen.shape.size[1] + 0.5) * (side - 1) as f32).round() as usize;
    let row = |k: usize| j.min(side - 1) * side + k;
    let top = (0..side)
        .map(|i| drawn.ground(row(i)).max(seen.water[row(i)].unwrap_or(0.0)))
        .fold(1.0, f32::max);
    let step = drawn.step();
    // To scale while that fits, else squeezed.
    let high = ((top * 1.15 / step).ceil() as usize).clamp(24, 160);
    let tall = (top * 1.15 / high as f32).max(step);
    let mut pixels = vec![SKY; side * high];
    for i in 0..side {
        let (ground, water) = (drawn.ground(row(i)), seen.water[row(i)]);
        let over = drawn.skin.as_ref().map(|skin| {
            let [x, _] = seen.spot(row(i));
            skin.over(x * 0.9995 + 0.0013, z * 0.9995 + 0.0017)
        });
        for y in 0..high {
            let up = (high - 1 - y) as f32 * tall;
            let of = &mut pixels[y * side + i];
            if let Some(over) = &over {
                // In the ground after an odd number of ways into it and out.
                let next = over.iter().position(|c| c.height >= up);
                if let Some(next) = next.filter(|n| n % 2 == 1) {
                    let skin = over[next].height - up < tall * 2.0;
                    let colour = written(over[next].colour);
                    *of = edit::shade(colour, if skin { 1.1 } else { 0.55 });
                } else if up > ground && water.is_some_and(|w| up <= w) {
                    *of = WATER;
                }
            } else if up <= ground {
                let skin = ground - up < tall * 2.0;
                *of = edit::shade(drawn.colour[row(i)], if skin { 1.1 } else { 0.55 });
            } else if water.is_some_and(|w| up <= w) {
                *of = WATER;
            }
        }
    }
    (high, pixels, [0.0, high as f32 * tall])
}

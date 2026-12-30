//! What a draft would grow, drawn from above or cut through. It is grown the
//! way the scene's own land is, at a coarser step, so a preview shows the
//! water, roads, buildings and plants a finished world has.

use blockloom_core::components::ActorComponent;
use blockloom_core::project::Actor;
use blockloom_core::vfs;
use blockloom_core::worldgen::kernel::edit;
use blockloom_core::worldgen::seen::Seen;
use blockloom_core::worldgen::{Place, Report, grow_from};
use serde_json::{Value, json};
use std::path::PathBuf;

/// Samples along a side of the previewed land.
const SIDE: u32 = 257;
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

/// What `text` grows from `seed`, read back as it would stand. Nothing of it
/// reaches the project. `most` is the finest it is grown.
pub(super) fn grown(
    place: Place,
    owner: &str,
    text: &str,
    seed: i64,
    most: u32,
) -> Result<(Seen, Vec<Actor>, Report), String> {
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
    Ok((Seen::read(&dirs, &actors, owner)?, actors, report))
}

/// The land with the colours it is drawn in.
struct Drawn {
    seen: Seen,
    side: usize,
    colour: Vec<[u8; 3]>,
    things: Vec<[u8; 3]>,
}

impl Drawn {
    fn new(seen: Seen, actors: &[Actor], owner: &str) -> Result<Self, String> {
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
            side: seen.shape.side as usize,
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
    let (seen, actors, report) = grown(place, &owner.id, text, seed, SIDE)?;
    let seen = Drawn::new(seen, &actors, &owner.id)?;
    let generator = blockloom_core::worldgen::compile(place, &owner.id, text)?.generator_id();
    let view = args["view"].as_str().unwrap_or("map");
    let mut answer = json!({
        "generator": format!("{generator:016x}"),
        "token": args["token"].clone(),
        "seed": seed,
        "view": view,
        "report": report,
        "summary": super::summary(&report),
    });
    let half = seen.seen.shape.size.map(|s| s / 2.0);
    let (w, h, pixels, bounds) = match view {
        "map" => {
            let pixels = map(&seen);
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
            let (h, pixels, [lo, hi]) = slice(&seen, z);
            let bounds = format!(
                "X {:.0} to {:.0}, {lo:.0} to {hi:.0} metres up, Z {z}",
                -half[0], half[0]
            );
            (seen.side, h, pixels, bounds)
        }
        other => return Err(format!("no preview view called {other} (try map or slice)")),
    };
    answer["picture"] = edit::picture(w as i64, h as i64, &pixels);
    answer["bounds"] = bounds.into();
    Ok(answer)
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
        for off in [[0.0, 0.0], [step, 0.0], [0.0, step], [step, step]] {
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
        for y in 0..high {
            let up = (high - 1 - y) as f32 * tall;
            let of = &mut pixels[y * side + i];
            if up <= ground {
                let skin = ground - up < tall * 2.0;
                *of = edit::shade(drawn.colour[row(i)], if skin { 1.1 } else { 0.55 });
            } else if water.is_some_and(|w| up <= w) {
                *of = WATER;
            }
        }
    }
    (high, pixels, [0.0, high as f32 * tall])
}

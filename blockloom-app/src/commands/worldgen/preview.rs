//! What a draft would grow, drawn from above or cut through. It is grown the
//! way the scene's own land is, at a coarser step, so a preview shows the
//! water, roads, buildings and plants a finished world has.

use blockloom_core::components::ActorComponent;
use blockloom_core::corridor::kernel::{Ends, Inputs, compile};
use blockloom_core::corridor::measure::stood;
use blockloom_core::project::Actor;
use blockloom_core::terrain::store;
use blockloom_core::vfs;
use blockloom_core::worldgen::kernel::edit;
use blockloom_core::worldgen::{Growth, Place, grow_from};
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

fn hex(color: &str) -> [u8; 3] {
    let digits = color.trim_start_matches('#');
    let byte = |n: usize| {
        let pair = digits.get(n..n + 2);
        pair.and_then(|p| u8::from_str_radix(p, 16).ok())
            .unwrap_or(0x80)
    };
    [byte(0), byte(2), byte(4)]
}

/// The land a growth made, as a preview reads it.
struct Seen {
    side: usize,
    size: [f32; 2],
    /// Metres over the actor.
    ground: Vec<f32>,
    colour: Vec<[u8; 3]>,
    /// The height of water over a sample.
    water: Vec<Option<f32>>,
}

impl Seen {
    fn new(growth: &Growth, owner: &Actor) -> Result<(Self, Marks), String> {
        let grown = growth.actors.iter().find(|a| a.id == owner.id);
        let terrain = grown
            .and_then(|a| a.components.terrain())
            .ok_or("Nothing grew")?;
        let folder = std::env::temp_dir().join(format!("preview-{}", uuid::Uuid::new_v4()));
        let held = Held(folder);
        vfs::hold(&held.0, growth.files.iter().cloned());
        let shape = terrain.shape();
        let field = store::heights_for(Some(&held.0), terrain);
        let side = shape.side as usize;
        let layers: Vec<[u8; 3]> = terrain.layers.iter().map(|l| hex(&l.color)).collect();
        let weights = store::grid_for(Some(&held.0), &terrain.splat, shape.side)
            .and_then(|grid| grid.to_weights())
            .unwrap_or_else(|| vec![[255, 0, 0, 0]; side * side]);
        let colour = weights.iter().map(|w| {
            let mut out = [0.0f32; 3];
            let all: f32 = w.iter().map(|w| f32::from(*w)).sum::<f32>().max(1.0);
            for (w, layer) in w.iter().zip(&layers) {
                for (o, c) in out.iter_mut().zip(layer) {
                    *o += f32::from(*c) * f32::from(*w) / all;
                }
            }
            out.map(|c| c.round() as u8)
        });
        let mut seen = Seen {
            side,
            size: shape.size,
            ground: field.samples.iter().map(|s| s * shape.height).collect(),
            colour: colour.collect(),
            water: vec![None; side * side],
        };
        let space = owner.placement();
        let inward = |p: [f32; 3]| [0, 1, 2].map(|k| (p[k] - space.position[k]) / space.scale);
        let mut marks = Marks::default();
        for (layer, k) in terrain.scatter.iter().zip(0..) {
            let spots = store::spots_for(Some(&held.0), &layer.placed).unwrap_or_default();
            let colour = hex(&layer.color);
            marks.plants.extend(spots.iter().map(|s| (s.at, colour, k)));
        }
        for actor in &growth.actors {
            let at = inward(actor.placement().position);
            if let Some(water) = actor.components.water() {
                let _ = water;
                seen.flood(at[1]);
            } else if let Some(corridor) = actor.components.corridor() {
                let Ok(bake) = compile(&corridor.source, &Inputs::default()) else {
                    continue;
                };
                let river = corridor.source.profile.strips.iter().all(|s| !s.solid);
                let on = stood(&bake.track, &actor.placement());
                let length = bake.track.length();
                let half = if river { 0.0 } else { 1.5 };
                let line = (0..=(length / 0.75) as usize).filter_map(|k| {
                    let pose = bake.track.at(k as f64 * 0.75, Ends::Clamp)?;
                    let p = on.out(pose.place).as_vec3().to_array();
                    Some(inward(p))
                });
                marks.lines.push((line.collect(), river, half));
            } else if actor.id != owner.id && actor.parent() == Some(owner.id.as_str()) {
                marks.built.push([at[0], at[2]]);
            }
        }
        Ok((seen, marks))
    }

    fn flood(&mut self, level: f32) {
        for (water, ground) in self.water.iter_mut().zip(&self.ground) {
            if *ground < level {
                *water = Some(water.map_or(level, |w| w.max(level)));
            }
        }
    }

    /// Lit from the north west.
    fn lit(&self, i: usize, j: usize) -> [u8; 3] {
        let k = j * self.side + i;
        if let Some(level) = self.water[k] {
            let deep = ((level - self.ground[k]) / 8.0).clamp(0.0, 1.0);
            return edit::shade(WATER, 1.1 - 0.45 * deep);
        }
        let step = self.size[0] / (self.side - 1) as f32;
        let west = self.ground[j * self.side + i.saturating_sub(1)];
        let north = self.ground[j.saturating_sub(1) * self.side + i];
        let rise = (self.ground[k] * 2.0 - west - north) / step.max(1e-3);
        edit::shade(self.colour[k], (1.0 + rise * 0.55).clamp(0.45, 1.5))
    }

    /// The pixel over a spot of the actor's own space.
    fn pixel(&self, at: [f32; 2]) -> Option<usize> {
        let [i, j] = [0, 1].map(|a| {
            ((at[a] + self.size[a] / 2.0) / self.size[a] * (self.side - 1) as f32).round()
        });
        let ends = 0.0..self.side as f32;
        (ends.contains(&i) && ends.contains(&j)).then(|| j as usize * self.side + i as usize)
    }
}

type Line = (Vec<[f32; 3]>, bool, f32);

/// What stands on the land.
#[derive(Default)]
struct Marks {
    plants: Vec<([f32; 2], [u8; 3], usize)>,
    built: Vec<[f32; 2]>,
    lines: Vec<Line>,
}

pub(super) fn answer(
    place: Place,
    owner: &Actor,
    text: &str,
    args: &Value,
) -> Result<Value, String> {
    let own = owner.components.worldgen().map_or(0, |w| w.seed);
    let seed = edit::seed(args, own)?;
    let mut actors = place.actors.to_vec();
    for actor in actors.iter_mut().filter(|a| a.id == owner.id) {
        if let Some(ActorComponent::Terrain { terrain }) = actor.components.get_mut("Terrain") {
            terrain.resolution = terrain.resolution.min(SIDE);
        }
    }
    let coarse = Place {
        actors: &actors,
        ..place
    };
    let growth = grow_from(coarse, &owner.id, Some(seed), Some(text))?;
    let (seen, marks) = Seen::new(&growth, owner)?;
    let generator = blockloom_core::worldgen::compile(coarse, &owner.id, text)?.generator_id();
    let view = args["view"].as_str().unwrap_or("map");
    let mut answer = json!({
        "generator": format!("{generator:016x}"),
        "token": args["token"].clone(),
        "seed": seed,
        "view": view,
        "report": growth.report,
        "summary": super::summary(&growth.report),
    });
    let half = seen.size.map(|s| s / 2.0);
    let (w, h, pixels, bounds) = match view {
        "map" => {
            let pixels = map(&seen, &marks);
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

fn map(seen: &Seen, marks: &Marks) -> Vec<[u8; 3]> {
    let side = seen.side;
    let mut pixels: Vec<[u8; 3]> = (0..side * side)
        .map(|k| seen.lit(k % side, k / side))
        .collect();
    for (at, colour, _) in &marks.plants {
        if let Some(k) = seen.pixel(*at) {
            pixels[k] = edit::shade(*colour, 0.8);
        }
    }
    for (line, river, half) in &marks.lines {
        for p in line {
            for off in [-half, 0.0, *half] {
                for at in [[p[0] + off, p[2]], [p[0], p[2] + off]] {
                    if let Some(k) = seen.pixel(at) {
                        pixels[k] = if *river { WATER } else { WAY };
                    }
                }
            }
        }
    }
    let step = seen.size[0] / (side - 1) as f32;
    for at in &marks.built {
        for off in [[0.0, 0.0], [step, 0.0], [0.0, step], [step, step]] {
            if let Some(k) = seen.pixel([at[0] + off[0], at[1] + off[1]]) {
                pixels[k] = BUILT;
            }
        }
    }
    pixels
}

/// The land cut along X at `z`, highest at the top, with how high the
/// picture reaches.
fn slice(seen: &Seen, z: f32) -> (usize, Vec<[u8; 3]>, [f32; 2]) {
    let side = seen.side;
    let j = ((z / seen.size[1] + 0.5) * (side - 1) as f32).round() as usize;
    let row = |k: usize| j.min(side - 1) * side + k;
    let top = (0..side)
        .map(|i| seen.ground[row(i)].max(seen.water[row(i)].unwrap_or(0.0)))
        .fold(1.0, f32::max);
    let step = seen.size[0] / (side - 1) as f32;
    // To scale while that fits, else squeezed.
    let high = ((top * 1.15 / step).ceil() as usize).clamp(24, 160);
    let tall = (top * 1.15 / high as f32).max(step);
    let mut pixels = vec![SKY; side * high];
    for i in 0..side {
        let (ground, water) = (seen.ground[row(i)], seen.water[row(i)]);
        for y in 0..high {
            let up = (high - 1 - y) as f32 * tall;
            let of = &mut pixels[y * side + i];
            if up <= ground {
                let skin = ground - up < tall * 2.0;
                *of = edit::shade(seen.colour[row(i)], if skin { 1.1 } else { 0.55 });
            } else if water.is_some_and(|w| up <= w) {
                *of = WATER;
            }
        }
    }
    (high, pixels, [0.0, high as f32 * tall])
}

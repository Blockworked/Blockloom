//! Placing layers by their rules, a square patch of ground at a time.
//!
//! What stands in a patch depends on that patch's ground and on what lies
//! within its rules' reach, never on which patch was placed first. Each patch
//! is kept under a sum of everything it was placed from, so an edit places
//! again only the patches whose sum it changed.

use super::survey::{self, Around, Near, instance_part};
use super::{EcologyRule, LayerRef, RuleEffect, RuleSource};
use crate::terrain::scatter::{
    self, Avoid, Blade, Ground, Instance, Why, grass_near, placed_patch, scatter_near,
    scatter_patch,
};
use crate::terrain::store::{self, Grid, Spot};
use crate::terrain::{Heightfield, Shape, TerrainSpec, bake_weights};
use glam::Vec2;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// Metres a side of a patch, and of a cell of grass.
pub const PATCH: f32 = 32.0;
/// The most one layer stands in one patch.
pub const PATCH_LIMIT: usize = 4096;

/// A terrain's ground and maps, as its rules read them.
pub struct Site<'a> {
    pub spec: &'a TerrainSpec,
    pub ground: Ground<'a>,
    pub scatter_maps: &'a [Option<Grid>],
    pub grass_maps: &'a [Option<Grid>],
    pub masks: &'a [Option<Grid>],
    pub spots: &'a [Option<Arc<Vec<Spot>>>],
    pub around: &'a Around,
}

impl<'a> Site<'a> {
    fn map(maps: &'a [Option<Grid>], index: usize) -> Option<&'a [u8]> {
        maps.get(index)?.as_ref()?.mask()
    }
}

/// How many patches lie along X and Z.
pub fn patches(shape: &Shape) -> [i32; 2] {
    shape.size.map(|s| ((s / PATCH).ceil() as i32).max(1))
}

/// A patch's rectangle. The last ones take the terrain's very edge.
pub fn patch_rect(shape: &Shape, patch: [i32; 2]) -> ([f32; 2], [f32; 2]) {
    let count = patches(shape);
    let lo = [0, 1].map(|k| -shape.size[k] * 0.5 + patch[k] as f32 * PATCH);
    let hi = [0, 1].map(|k| {
        if patch[k] + 1 == count[k] {
            shape.size[k] * 0.5 + 1.0
        } else {
            lo[k] + PATCH
        }
    });
    (lo, hi)
}

enum Reads {
    Things(Arc<Near>),
    Field(Arc<Vec<f32>>),
    Mask(Option<Arc<Vec<u8>>>),
    Rise(f32),
    /// What is wrong with it. It changes nothing.
    Nothing(String),
}

struct Bound {
    rule: EcologyRule,
    /// Its place in the layer's list, switched-off ones counted.
    index: usize,
    reads: Reads,
}

/// A layer's rules with everything they measure at hand.
#[derive(Default)]
pub struct Rules {
    bound: Vec<Bound>,
    clear: Vec<(String, Arc<Vec<u8>>)>,
    wind: Vec2,
}

/// What one step of the way left of a spot's chance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub name: String,
    /// What was measured there, in words.
    pub says: String,
    /// The chance after it.
    pub chance: f32,
    /// The rule's place in the layer's list. `None` is the layer's own.
    pub rule: Option<u32>,
    /// The nearest edge of what it measured to, local X, Z.
    pub to: Option<[f32; 2]>,
    /// This is what left the spot empty.
    pub decided: bool,
}

/// Collects the steps of one spot.
#[derive(Debug, Clone, Default)]
pub struct Trace {
    pub steps: Vec<Step>,
    pub chance: f32,
    pub roll: f32,
    pub at: [f32; 2],
}

impl Trace {
    pub fn step(&mut self, name: &str, says: impl Into<String>, chance: f32) {
        self.steps.push(Step {
            name: name.to_string(),
            says: says.into(),
            chance,
            rule: None,
            to: None,
            decided: false,
        });
    }
}

fn nearest_sample(shape: &Shape, x: f32, z: f32) -> usize {
    let last = (shape.side - 1) as f32;
    let [i, j] = shape.sample(x, z).map(|v| v.round().clamp(0.0, last));
    j as usize * shape.side as usize + i as usize
}

fn between(map: &[u8], shape: &Shape, x: f32, z: f32) -> f32 {
    let last = (shape.side - 1) as f32;
    let [i, j] = shape.sample(x, z).map(|v| v.clamp(0.0, last));
    let (i0, j0, side) = (i.floor(), j.floor(), shape.side as usize);
    let at = |di: usize, dj: usize| {
        let i = (i0 as usize + di).min(side - 1);
        let j = (j0 as usize + dj).min(side - 1);
        map[j * side + i] as f32 / 255.0
    };
    let (fi, fj) = (i - i0, j - j0);
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * fi;
    let bottom = at(0, 1) + (at(1, 1) - at(0, 1)) * fi;
    top + (bottom - top) * fj
}

impl Rules {
    pub fn is_empty(&self) -> bool {
        self.bound.is_empty() && self.clear.is_empty()
    }

    /// The keep-clear mask that covers a spot, if one does.
    pub fn cleared(&self, shape: &Shape, x: f32, z: f32) -> Option<&str> {
        self.clear
            .iter()
            .find(|(_, map)| map[nearest_sample(shape, x, z)] > 127)
            .map(|(name, _)| name.as_str())
    }

    /// Runs the rules over a chance. Answers what they leave of it and how
    /// many times its usual size what stands there is.
    pub fn weigh(
        &self,
        ground: &Ground,
        [x, z]: [f32; 2],
        mut chance: f32,
        full: f32,
        mut trace: Option<&mut Trace>,
    ) -> (f32, f32) {
        let mut size = 1.0;
        let p = Vec2::new(x, z);
        for bound in &self.bound {
            let rule = &bound.rule;
            let (value, part) = match &bound.reads {
                Reads::Things(near) => match near.read(rule, self.wind, p) {
                    Some((part, d)) => (Some(d), Some((near, part))),
                    None => (None, None),
                },
                Reads::Field(field) => (Some(survey::sample(field, ground.shape, x, z)), None),
                Reads::Mask(map) => {
                    let map = map.as_deref();
                    (
                        Some(map.map_or(0.0, |m| between(m, ground.shape, x, z))),
                        None,
                    )
                }
                Reads::Rise(level) => {
                    let y = ground.field.height_at(ground.shape, x, z).unwrap_or(0.0);
                    (Some(y - level), None)
                }
                Reads::Nothing(why) => {
                    if let Some(trace) = trace.as_deref_mut() {
                        trace.step(&rule.name, format!("Skipped. {why}"), chance);
                        let step = trace.steps.last_mut().expect("just pushed");
                        step.rule = Some(bound.index as u32);
                    }
                    continue;
                }
            };
            // Clearing what is inside a thing is what such a rule is for.
            let read = match rule.effect {
                RuleEffect::Less => value.map(|v| {
                    if rule.source.is_things() {
                        v.max(0.0)
                    } else {
                        v
                    }
                }),
                _ => value,
            };
            let weight = read.map_or(0.0, |v| rule.weight(v));
            chance = rule.apply(chance, full, weight);
            size *= rule.resize(weight);
            if let Some(trace) = trace.as_deref_mut() {
                trace.step(&rule.name, says(rule, value, weight), chance);
                let step = trace.steps.last_mut().expect("just pushed");
                step.rule = Some(bound.index as u32);
                step.to = part.and_then(|(near, part)| {
                    let part = near.part(part)?;
                    let (a, b) = (Vec2::from(part.a), Vec2::from(part.b));
                    let long = (b - a).length_squared();
                    let t = if long > 1e-9 {
                        ((p - a).dot(b - a) / long).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    Some((a + (b - a) * t).to_array())
                });
            }
        }
        (chance, size)
    }

    /// Everything the rules read over a rectangle, as one sum.
    fn sum(&self, sum: &mut Sum, shape: &Shape, lo: [f32; 2], hi: [f32; 2]) {
        let region = Region::of(shape, lo, hi);
        sum.floats(&self.wind.to_array());
        for (_, map) in &self.clear {
            region.bytes(sum, map, 1);
        }
        for bound in &self.bound {
            sum.text(&serde_json::to_string(&bound.rule).unwrap_or_default());
            match &bound.reads {
                Reads::Things(near) => {
                    for index in near.touching(lo, hi, bound.rule.reach()) {
                        let part = near.part(index).expect("an index of its own");
                        sum.floats(&part.a);
                        sum.floats(&part.b);
                        sum.floats(&[part.radius]);
                    }
                    sum.add(0x7A11);
                }
                Reads::Field(field) => region.floats(sum, field),
                Reads::Mask(Some(map)) => region.bytes(sum, map, 1),
                Reads::Mask(None) => sum.add(1),
                Reads::Rise(level) => sum.floats(&[*level]),
                Reads::Nothing(_) => sum.add(2),
            }
        }
    }
}

fn says(rule: &EcologyRule, value: Option<f32>, weight: f32) -> String {
    let share = (weight * 100.0).round();
    let Some(value) = value else {
        let side = match rule.side {
            super::RuleSide::Around => "near",
            super::RuleSide::Lee => "sheltering it",
            super::RuleSide::Windward => "downwind of it",
        };
        return format!("No {} {side}", rule.of);
    };
    let what = match rule.source {
        RuleSource::Layer | RuleSource::Actor | RuleSource::Corridor if value < 0.0 => {
            format!("Inside {}", rule.of)
        }
        RuleSource::Layer | RuleSource::Actor | RuleSource::Corridor => match rule.side {
            super::RuleSide::Around => format!("{value:.1} m from {}", rule.of),
            super::RuleSide::Lee => format!("{value:.1} m behind {}", rule.of),
            super::RuleSide::Windward => format!("{value:.1} m before {}", rule.of),
        },
        RuleSource::Paint if value <= 0.0 => format!("On {}", rule.of),
        RuleSource::Paint => format!("{value:.1} m from {}", rule.of),
        RuleSource::Mask => format!("{:.0}% of {}", value * 100.0, rule.of),
        RuleSource::Shore if value < 0.0 => format!("{:.1} m out in the water", -value),
        RuleSource::Shore => format!("{value:.1} m from the water"),
        RuleSource::Height => format!("{value:.2} m above the water"),
        RuleSource::Shelter => format!("{:.0}% sheltered", value * 100.0),
    };
    format!("{what}, applies {share}%")
}

/// A running sum of plain values.
struct Sum(u64);

impl Sum {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    #[inline]
    fn add(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(23) ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }

    fn floats(&mut self, values: &[f32]) {
        for v in values {
            self.add(u64::from(v.to_bits()));
        }
    }

    fn text(&mut self, text: &str) {
        for chunk in text.as_bytes().chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.add(u64::from_le_bytes(word));
        }
        self.add(text.len() as u64);
    }
}

/// The samples a rectangle reads, with the two past it its slopes need.
struct Region {
    side: usize,
    i: std::ops::RangeInclusive<usize>,
    j: std::ops::RangeInclusive<usize>,
}

impl Region {
    fn of(shape: &Shape, lo: [f32; 2], hi: [f32; 2]) -> Self {
        let last = (shape.side - 1) as f32;
        let from = shape
            .sample(lo[0], lo[1])
            .map(|v| (v.floor() - 2.0).clamp(0.0, last) as usize);
        let to = shape
            .sample(hi[0], hi[1])
            .map(|v| (v.ceil() + 2.0).clamp(0.0, last) as usize);
        Region {
            side: shape.side as usize,
            i: from[0]..=to[0],
            j: from[1]..=to[1],
        }
    }

    fn floats(&self, sum: &mut Sum, values: &[f32]) {
        for j in self.j.clone() {
            sum.floats(&values[j * self.side + self.i.start()..=j * self.side + self.i.end()]);
        }
    }

    fn bytes(&self, sum: &mut Sum, values: &[u8], stride: usize) {
        for j in self.j.clone() {
            let from = (j * self.side + self.i.start()) * stride;
            let to = (j * self.side + self.i.end() + 1) * stride;
            for chunk in values[from..to].chunks(8) {
                let mut word = [0u8; 8];
                word[..chunk.len()].copy_from_slice(chunk);
                sum.add(u64::from_le_bytes(word));
            }
        }
    }
}

/// What one layer stands on one patch, and the sum it was placed from.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Patch {
    pub sum: u64,
    pub instances: Arc<Vec<Instance>>,
}

/// Everything a terrain's rules placed, patch by patch.
pub struct Stands {
    pub count: [i32; 2],
    /// By scatter layer, then row by row.
    pub scatter: Vec<Vec<Patch>>,
    /// The sum of every grass layer's every cell.
    pub grass_sums: Vec<Vec<u64>>,
    /// How many patches this run placed, and how many it kept.
    pub placed: usize,
    pub kept: usize,
    scatter_rules: Vec<Rules>,
    grass_rules: Vec<Rules>,
    avoid: Vec<Avoid>,
}

/// Fields several rules share, worked out once.
#[derive(Default)]
struct Fields {
    paint: HashMap<usize, Arc<Vec<f32>>>,
    shore: HashMap<u32, Arc<Vec<f32>>>,
    shelter: Option<Arc<Vec<f32>>>,
    masks: HashMap<usize, Arc<Vec<u8>>>,
    things: HashMap<(RuleSource, String), Arc<Near>>,
    layers: HashMap<Vec<usize>, Arc<Near>>,
}

impl Stands {
    /// Places every scatter layer, taking over whatever of `before` was
    /// placed from the same things.
    pub fn grow(site: &Site, before: Option<&Stands>) -> Stands {
        let (spec, shape) = (site.spec, site.ground.shape);
        let count = patches(shape);
        let total = (count[0] * count[1]) as usize;
        let on = spec.ecology.enabled;
        let mut fields = Fields::default();
        let mut stands = Stands {
            count,
            scatter: Vec::new(),
            grass_sums: Vec::new(),
            placed: 0,
            kept: 0,
            scatter_rules: Vec::new(),
            grass_rules: Vec::new(),
            avoid: site.around.avoid(),
        };
        for (k, layer) in spec.scatter.iter().enumerate() {
            let own = LayerRef::Scatter { layer: k as u32 };
            let rules = if on {
                bind(site, own, &mut fields, &stands.scatter)
            } else {
                Rules::default()
            };
            let map = Site::map(site.scatter_maps, k);
            let spots = site.spots.get(k).and_then(Option::as_ref);
            let filed = spots.map(|spots| file_spots(shape, spots));
            let avoid: &[Avoid] = if layer.avoid_actors {
                &stands.avoid
            } else {
                &[]
            };
            // Only what moves a thing: its looks may change freely.
            let bare = scatter::placing_of(layer);
            let before = before
                .filter(|b| b.count == count)
                .and_then(|b| b.scatter.get(k));
            let mut all = Vec::with_capacity(total);
            for index in 0..total {
                let patch = [index as i32 % count[0], index as i32 / count[0]];
                let (lo, hi) = patch_rect(shape, patch);
                let mut sum = Sum::new();
                sum.text(&bare);
                sum_ground(&mut sum, &site.ground, layer.layer, map, lo, hi);
                rules.sum(&mut sum, shape, lo, hi);
                let widest = layer.radius * layer.scale[1] * most_size(&rules);
                sum_avoid(&mut sum, avoid, lo, hi, widest);
                let own = filed.as_ref().map(|filed| filed[index].as_slice());
                for spot in own.unwrap_or_default() {
                    sum.floats(&[spot.at[0], spot.at[1], spot.scale, spot.turn]);
                }
                if let Some(old) = before.and_then(|b| b.get(index))
                    && old.sum == sum.0
                {
                    stands.kept += 1;
                    all.push(old.clone());
                    continue;
                }
                let instances = match own {
                    Some(spots) => {
                        placed_patch(&site.ground, layer, &rules, spots, map, avoid, PATCH_LIMIT)
                    }
                    None => scatter_patch(
                        &site.ground,
                        layer,
                        &rules,
                        map,
                        avoid,
                        (lo, hi),
                        PATCH_LIMIT,
                    ),
                };
                stands.placed += 1;
                all.push(Patch {
                    sum: sum.0,
                    instances: Arc::new(instances),
                });
            }
            stands.scatter.push(all);
            stands.scatter_rules.push(rules);
        }
        for (k, grass) in spec.grass.iter().enumerate() {
            let own = LayerRef::Grass { layer: k as u32 };
            let rules = if on {
                bind(site, own, &mut fields, &stands.scatter)
            } else {
                Rules::default()
            };
            let map = Site::map(site.grass_maps, k);
            let text = serde_json::to_string(grass).unwrap_or_default();
            let sums = (0..total)
                .map(|index| {
                    let patch = [index as i32 % count[0], index as i32 / count[0]];
                    let (lo, hi) = patch_rect(shape, patch);
                    let mut sum = Sum::new();
                    sum.text(&text);
                    sum_ground(&mut sum, &site.ground, grass.layer, map, lo, hi);
                    rules.sum(&mut sum, shape, lo, hi);
                    sum.0
                })
                .collect();
            stands.grass_sums.push(sums);
            stands.grass_rules.push(rules);
        }
        stands
    }

    pub fn patch(&self, layer: usize, patch: [i32; 2]) -> Option<&Patch> {
        let inside = (0..2).all(|k| (0..self.count[k]).contains(&patch[k]));
        let index = patch[1] * self.count[0] + patch[0];
        self.scatter
            .get(layer)?
            .get(inside.then_some(index as usize)?)
    }

    pub fn grass_sum(&self, layer: usize, patch: [i32; 2]) -> u64 {
        let index = (patch[1] * self.count[0] + patch[0]) as usize;
        self.grass_sums
            .get(layer)
            .and_then(|sums| sums.get(index))
            .copied()
            .unwrap_or_default()
    }

    /// A grass layer's rules, for its blades.
    pub fn grass_rules(&self, layer: usize) -> Option<&Rules> {
        self.grass_rules.get(layer)
    }

    /// Everything of one layer, patch after patch.
    pub fn instances(&self, layer: usize) -> impl Iterator<Item = &Instance> {
        self.scatter
            .get(layer)
            .into_iter()
            .flatten()
            .flat_map(|patch| patch.instances.iter())
    }

    /// Bytes its lists take.
    pub fn bytes(&self) -> usize {
        let held = self.scatter.iter().flatten().map(|p| p.instances.len());
        held.sum::<usize>() * size_of::<Instance>()
    }

    /// Why the spot of `layer` nearest to a place is full or empty.
    pub fn explain(&self, site: &Site, layer: LayerRef, near: [f32; 2]) -> Option<Explanation> {
        let (spec, ground) = (site.spec, &site.ground);
        let mut trace = Trace::default();
        let (stands, size, why, sparse) = match layer {
            LayerRef::Scatter { layer: k } => {
                let k = k as usize;
                let scatter = spec.scatter.get(k)?;
                let rules = self.scatter_rules.get(k)?;
                let map = Site::map(site.scatter_maps, k);
                let avoid: &[Avoid] = if scatter.avoid_actors {
                    &self.avoid
                } else {
                    &[]
                };
                let spots = site.spots.get(k).and_then(Option::as_ref);
                let spots = spots.map(|s| s.as_slice());
                let found =
                    scatter_near(ground, scatter, rules, spots, map, avoid, near, &mut trace)?;
                let sparse = "raise its density or lower its spacing";
                match found {
                    Ok(i) => (Some(i.position), i.scale, None, sparse),
                    Err(why) => (None, 0.0, Some(why), sparse),
                }
            }
            LayerRef::Grass { layer: k } => {
                let k = k as usize;
                let grass = spec.grass.get(k)?;
                let rules = self.grass_rules.get(k)?;
                let map = Site::map(site.grass_maps, k);
                match grass_near(ground, grass, rules, map, near, &mut trace)? {
                    Ok(Blade { root, height, .. }) => (Some(root), height, None, ""),
                    Err(why) => (None, 0.0, Some(why), ""),
                }
            }
        };
        let [x, z] = trace.at;
        let percent = |v: f32| (v.clamp(0.0, 1.0) * 1000.0).round() / 10.0;
        let (chance, roll) = (trace.chance, trace.roll);
        let verdict = match &why {
            None => format!(
                "Something stands here: the chance is {}% and this spot drew {}.",
                percent(chance),
                percent(roll)
            ),
            Some(Why::Thin) => {
                // The last step that took the chance under what was drawn,
                // or that left none at all: then no luck would have done.
                let bar = if chance < 5e-4 { roll.min(5e-4) } else { roll };
                let mut was = f32::INFINITY;
                let mut by = None;
                for (k, step) in trace.steps.iter().enumerate() {
                    if was > bar && step.chance <= bar {
                        by = Some(k);
                    }
                    was = step.chance;
                }
                let by = by.map(|k| {
                    trace.steps[k].decided = true;
                    (trace.steps[k].rule.is_some() || k > 0, &trace.steps[k].name)
                });
                let drew = format!(
                    "Empty: the chance is {}% and this spot drew {}.",
                    percent(chance),
                    percent(roll)
                );
                match by {
                    Some((true, name)) => format!("{drew} {name} decided it."),
                    _ if sparse.is_empty() => drew,
                    _ => format!("{drew} The layer itself is this sparse: {sparse}."),
                }
            }
            Some(Why::Outside) => "Empty: this is off the terrain.".into(),
            Some(Why::Hole) => "Empty: the ground is cut away here.".into(),
            Some(Why::Cleared(mask)) => {
                format!("Empty: {mask} keeps everything clear here. Erase it to let things grow.")
            }
            Some(Why::Slope(slope)) => {
                let [lo, hi] = match layer {
                    LayerRef::Scatter { layer } => spec.scatter[layer as usize].slope,
                    LayerRef::Grass { layer } => [0.0, spec.grass[layer as usize].max_slope],
                };
                format!(
                    "Empty: the slope is {slope:.0} degrees, and it grows from {lo:.0} to {hi:.0}."
                )
            }
            Some(Why::Altitude(y)) => {
                let LayerRef::Scatter { layer } = layer else {
                    return None;
                };
                let [lo, hi] = spec.scatter[layer as usize].altitude;
                format!("Empty: this is {y:.1} m up, and it grows from {lo:.1} to {hi:.1}.")
            }
            Some(Why::Actor(index)) => {
                let at = self.avoid.get(*index).map(|a| Vec2::from(a.center));
                let actor = at.and_then(|at| {
                    site.around
                        .things
                        .iter()
                        .filter(|t| !t.corridor)
                        .find(|t| t.parts.iter().any(|p| p.distance(at) < 0.01))
                });
                let name = actor.map_or("an actor", |t| t.name.as_str());
                format!("Empty: {name} stands here. Turn off Avoid actors to grow under it.")
            }
        };
        let y = ground.field.height_at(ground.shape, x, z).unwrap_or(0.0);
        Some(Explanation {
            layer,
            name: spec.layer_name(layer).to_string(),
            at: [x, y, z],
            stands: stands.is_some(),
            size,
            chance,
            roll,
            steps: trace.steps,
            verdict,
        })
    }
}

/// Why one spot of a layer is full or empty.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Explanation {
    pub layer: LayerRef,
    pub name: String,
    /// The spot, in the terrain's own frame.
    pub at: [f32; 3],
    pub stands: bool,
    /// Scale of what stands there, or a blade's height.
    pub size: f32,
    pub chance: f32,
    /// What it drew, 0 to 1. It grows if this is under the chance.
    pub roll: f32,
    pub steps: Vec<Step>,
    pub verdict: String,
}

fn most_size(rules: &Rules) -> f32 {
    rules.bound.iter().map(|b| b.rule.size.max(1.0)).product()
}

fn sum_ground(
    sum: &mut Sum,
    ground: &Ground,
    layer: i32,
    map: Option<&[u8]>,
    lo: [f32; 2],
    hi: [f32; 2],
) {
    let shape = ground.shape;
    sum.floats(&[shape.size[0], shape.size[1], shape.height]);
    sum.floats(&lo);
    let region = Region::of(shape, lo, hi);
    region.floats(sum, &ground.field.samples);
    if let Some(holes) = ground.holes {
        region.bytes(sum, holes, 1);
    }
    if let (Ok(layer), Some(weights)) = (usize::try_from(layer), ground.weights) {
        for j in region.j.clone() {
            for i in region.i.clone() {
                sum.add(u64::from(weights[j * region.side + i][layer & 3]));
            }
        }
    }
    if let Some(map) = map {
        region.bytes(sum, map, 1);
    }
}

fn sum_avoid(sum: &mut Sum, avoid: &[Avoid], lo: [f32; 2], hi: [f32; 2], widest: f32) {
    for a in avoid {
        let reach = a.radius + widest;
        if (0..2).all(|k| a.center[k] >= lo[k] - reach && a.center[k] <= hi[k] + reach) {
            sum.floats(&[a.center[0], a.center[1], a.radius]);
        }
    }
}

fn file_spots(shape: &Shape, spots: &[Spot]) -> Vec<Vec<Spot>> {
    let count = patches(shape);
    let mut out = vec![Vec::new(); (count[0] * count[1]) as usize];
    for spot in spots {
        let at = [0, 1].map(|k| {
            let cell = ((spot.at[k] + shape.size[k] * 0.5) / PATCH).floor() as i32;
            cell.clamp(0, count[k] - 1)
        });
        out[(at[1] * count[0] + at[0]) as usize].push(*spot);
    }
    out
}

/// Puts what each rule of a layer measures in its hands.
fn bind(site: &Site, own: LayerRef, fields: &mut Fields, standing: &[Vec<Patch>]) -> Rules {
    let (spec, ground) = (site.spec, &site.ground);
    let shape = ground.shape;
    let mut rules = Rules {
        wind: Vec2::from(site.around.wind),
        ..Rules::default()
    };
    let mut mask = |index: usize| -> Option<Arc<Vec<u8>>> {
        if let Some(found) = fields.masks.get(&index) {
            return Some(found.clone());
        }
        let map = Arc::new(Site::map(site.masks, index)?.to_vec());
        fields.masks.insert(index, map.clone());
        Some(map)
    };
    for (k, kept) in spec.ecology.masks.iter().enumerate() {
        if kept.keep_clear
            && let Some(map) = mask(k)
        {
            rules.clear.push((kept.name.clone(), map));
        }
    }
    for (index, rule) in spec.rules_of(own).iter().enumerate() {
        if !rule.enabled {
            continue;
        }
        let reads = match rule.source {
            RuleSource::Layer => match spec.layers_above(own, &rule.of) {
                Ok(named) => Reads::Things(
                    fields
                        .layers
                        .entry(named)
                        .or_insert_with_key(|named| {
                            let parts = named.iter().flat_map(|&k| {
                                let layer = &spec.scatter[k];
                                let all = standing[k].iter().flat_map(|p| p.instances.iter());
                                all.map(move |i| instance_part(layer, i))
                            });
                            let parts = parts.enumerate().map(|(n, part)| (n as u32, part));
                            Arc::new(Near::new(shape, parts))
                        })
                        .clone(),
                ),
                Err(why) => Reads::Nothing(why),
            },
            RuleSource::Actor | RuleSource::Corridor => {
                let corridor = rule.source == RuleSource::Corridor;
                let named = |t: &&survey::Thing| {
                    t.corridor == corridor && survey::matches(&rule.of, &t.name)
                };
                if site.around.things.iter().any(|t| named(&t)) {
                    let near = fields
                        .things
                        .entry((rule.source, rule.of.clone()))
                        .or_insert_with(|| {
                            let things = site.around.things.iter().enumerate();
                            let parts = things
                                .filter(|(_, t)| named(t))
                                .flat_map(|(n, t)| t.parts.iter().map(move |p| (n as u32, *p)));
                            Arc::new(Near::new(shape, parts))
                        });
                    Reads::Things(near.clone())
                } else {
                    let kind = if corridor { "corridor" } else { "actor" };
                    Reads::Nothing(format!(
                        "No {kind} is called {}: pick one in this scene",
                        rule.of
                    ))
                }
            }
            RuleSource::Paint => match spec.layers.iter().position(|l| l.name == rule.of) {
                Some(k) => Reads::Field(
                    fields
                        .paint
                        .entry(k)
                        .or_insert_with(|| {
                            let on = |n: usize| match ground.weights {
                                Some(weights) => weights[n][k & 3] >= 128,
                                None => k == 0,
                            };
                            Arc::new(survey::distances(shape, on))
                        })
                        .clone(),
                ),
                None => Reads::Nothing(format!(
                    "There is no paint layer called {}: pick one of this terrain's",
                    rule.of
                )),
            },
            RuleSource::Mask => match spec.ecology.masks.iter().position(|m| m.name == rule.of) {
                Some(k) => Reads::Mask(mask(k)),
                None => Reads::Nothing(format!(
                    "There is no mask called {}: pick one or add it",
                    rule.of
                )),
            },
            RuleSource::Shore => match site.around.level(&rule.of) {
                Ok(level) => Reads::Field(
                    fields
                        .shore
                        .entry(level.to_bits())
                        .or_insert_with(|| Arc::new(survey::shore(ground.field, shape, level)))
                        .clone(),
                ),
                Err(why) => Reads::Nothing(why),
            },
            RuleSource::Height => match site.around.level(&rule.of) {
                Ok(level) => Reads::Rise(level),
                Err(why) => Reads::Nothing(why),
            },
            RuleSource::Shelter => Reads::Field(
                fields
                    .shelter
                    .get_or_insert_with(|| {
                        Arc::new(survey::shelter(ground.field, shape, site.around.wind))
                    })
                    .clone(),
            ),
        };
        rules.bound.push(Bound {
            rule: rule.clone(),
            index,
            reads,
        });
    }
    rules
}

/// What is wrong with a terrain's rules, by layer and rule, for the editor.
pub fn problems(spec: &TerrainSpec, around: &Around) -> Vec<(LayerRef, usize, String)> {
    let scatter = (0..spec.scatter.len() as u32).map(|layer| LayerRef::Scatter { layer });
    let grass = (0..spec.grass.len() as u32).map(|layer| LayerRef::Grass { layer });
    let mut out = Vec::new();
    for own in scatter.chain(grass) {
        for (index, rule) in spec.rules_of(own).iter().enumerate() {
            let of = &rule.of;
            let why = match rule.source {
                _ if !rule.enabled => None,
                RuleSource::Layer => spec.layers_above(own, of).err(),
                RuleSource::Actor | RuleSource::Corridor => {
                    let corridor = rule.source == RuleSource::Corridor;
                    let found = around
                        .things
                        .iter()
                        .any(|t| t.corridor == corridor && survey::matches(of, &t.name));
                    let kind = if corridor { "corridor" } else { "actor" };
                    (!found).then(|| format!("No {kind} is called {of}: pick one in this scene"))
                }
                RuleSource::Paint => (!spec.layers.iter().any(|l| l.name == *of)).then(|| {
                    format!("There is no paint layer called {of}: pick one of this terrain's")
                }),
                RuleSource::Mask => (!spec.ecology.masks.iter().any(|m| m.name == *of))
                    .then(|| format!("There is no mask called {of}: pick one or add it")),
                RuleSource::Shore | RuleSource::Height => around.level(of).err(),
                RuleSource::Shelter => None,
            };
            out.extend(why.map(|why| (own, index, why)));
        }
    }
    out
}

/// A terrain's ground and maps read whole, for whoever has no world running.
pub struct Land {
    pub spec: TerrainSpec,
    pub shape: Shape,
    pub field: Heightfield,
    pub weights: Vec<[u8; 4]>,
    pub around: Around,
    holes: Option<Grid>,
    scatter_maps: Vec<Option<Grid>>,
    grass_maps: Vec<Option<Grid>>,
    masks: Vec<Option<Grid>>,
    spots: Vec<Option<Arc<Vec<Spot>>>>,
}

impl Land {
    pub fn load(dir: Option<&Path>, spec: &TerrainSpec, around: Around) -> Land {
        let side = spec.resolution;
        let shape = spec.shape();
        let field = store::heights_for(dir, spec);
        let painted = store::grid_for(dir, &spec.splat, side);
        let painted = painted.as_ref().and_then(Grid::to_weights);
        let weights = bake_weights(&field, &shape, &spec.layers, painted.as_deref());
        let maps = |names: Vec<&str>| {
            names
                .into_iter()
                .map(|name| store::grid_for(dir, name, side))
                .collect()
        };
        Land {
            shape,
            field,
            weights,
            around,
            holes: store::grid_for(dir, &spec.holes, side),
            scatter_maps: maps(
                spec.scatter
                    .iter()
                    .map(|l| l.density_map.as_str())
                    .collect(),
            ),
            grass_maps: maps(spec.grass.iter().map(|l| l.density_map.as_str()).collect()),
            masks: maps(spec.ecology.masks.iter().map(|m| m.map.as_str()).collect()),
            spots: spec
                .scatter
                .iter()
                .map(|l| store::spots_for(dir, &l.placed).map(Arc::new))
                .collect(),
            spec: spec.clone(),
        }
    }

    pub fn site(&self) -> Site<'_> {
        Site {
            spec: &self.spec,
            ground: Ground {
                field: &self.field,
                shape: &self.shape,
                weights: Some(&self.weights),
                holes: self.holes.as_ref().and_then(Grid::mask),
            },
            scatter_maps: &self.scatter_maps,
            grass_maps: &self.grass_maps,
            masks: &self.masks,
            spots: &self.spots,
            around: &self.around,
        }
    }
}

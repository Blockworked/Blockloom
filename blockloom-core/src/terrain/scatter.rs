//! Where vegetation stands: grass blades and scattered trees and rocks.
//!
//! Both are deterministic from the terrain's grids and a seed, and laid out
//! on world-fixed cells, so building any region again (a streaming cell
//! coming back, a chunk rebuilt after a stroke) puts every blade and tree
//! exactly where it was.
//!
//! A layer's [`ecology`](super::ecology) rules weigh the same chance the same
//! spot always had, so switching them moves nothing that stays.

use super::ecology::EcologyRule;
use super::ecology::stands::{Rules, Trace};
use super::sculpt::{hash, unit, value_noise};
use super::{Heightfield, Shape};
use crate::material::hex_to_linear;
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};

/// A grass layer: blades growing on one paint layer (or everywhere).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct GrassLayer {
    pub name: String,
    /// The paint layer it grows on, or -1 for everywhere.
    pub layer: i32,
    /// Blades per square metre where it grows fully.
    pub density: f32,
    /// Shortest and tallest blade, metres.
    pub height: [f32; 2],
    /// Blade width at the root, metres.
    pub width: f32,
    pub base_color: String,
    pub tip_color: String,
    /// How far each blade's color strays, 0 to 1.
    pub variation: f32,
    /// How much a blade resists the wind, 0 (flattens) to 1 (stiff).
    pub stiffness: f32,
    /// Multiplier on the world's wind.
    pub wind: f32,
    /// Degrees from flat past which nothing grows.
    pub max_slope: f32,
    /// Metres from the camera where blades start thinning and shrinking.
    pub fade_start: f32,
    /// Metres past which no grass draws.
    pub cull_distance: f32,
    /// A density map in the terrain store; empty grows everywhere the
    /// layer does.
    pub density_map: String,
    pub seed: u32,
    /// What it grows by besides, top to bottom (see [`super::ecology`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<EcologyRule>,
}

impl Default for GrassLayer {
    fn default() -> Self {
        Self {
            name: "Grass".to_string(),
            layer: 0,
            density: 16.0,
            height: [0.25, 0.6],
            width: 0.05,
            base_color: "#2E4A1B".to_string(),
            tip_color: "#93AE4F".to_string(),
            variation: 0.2,
            stiffness: 0.5,
            wind: 1.0,
            max_slope: 40.0,
            fade_start: 30.0,
            cull_distance: 60.0,
            density_map: String::new(),
            seed: 1,
            rules: Vec::new(),
        }
    }
}

impl GrassLayer {
    pub fn normalize(&mut self, layers: usize) {
        let finite = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        self.layer = self.layer.clamp(-1, layers as i32 - 1);
        self.density = finite(self.density, 16.0).clamp(0.0, 400.0);
        let mut height = self.height.map(|v| finite(v, 0.4).clamp(0.01, 10.0));
        if height[0] > height[1] {
            height.swap(0, 1);
        }
        self.height = height;
        self.width = finite(self.width, 0.05).clamp(0.001, 2.0);
        self.variation = finite(self.variation, 0.2).clamp(0.0, 1.0);
        self.stiffness = finite(self.stiffness, 0.5).clamp(0.0, 1.0);
        self.wind = finite(self.wind, 1.0).clamp(0.0, 10.0);
        self.max_slope = finite(self.max_slope, 40.0).clamp(0.0, 90.0);
        self.cull_distance = finite(self.cull_distance, 60.0).clamp(1.0, 1000.0);
        self.fade_start = finite(self.fade_start, 30.0).clamp(0.0, self.cull_distance);
        self.density_map = self.density_map.trim().to_string();
    }
}

/// A procedural stand-in, drawn when a scatter layer names no model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default, Schema)]
pub enum ScatterShape {
    /// A round crown on a trunk.
    #[default]
    Tree,
    /// A cone of tiers on a trunk.
    Pine,
    Bush,
    Rock,
}

/// A scatter layer: trees, rocks or props dotted over the ground by rule
/// and by brush.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct ScatterLayer {
    pub name: String,
    /// A glTF/GLB file; its meshes draw at their node transforms. Empty
    /// draws `shape`.
    pub model: String,
    /// A lighter file for the middle distance. Empty keeps the model.
    pub model_lod1: String,
    pub shape: ScatterShape,
    /// Tint of a procedural shape's crown, or over a model.
    pub color: String,
    /// Instances per 100 square metres where the layer grows fully.
    pub density: f32,
    /// Metres kept between neighbours, roughly.
    pub spacing: f32,
    /// How much instances bunch into clumps, 0 (even) to 1.
    pub clumping: f32,
    /// Metres across a clump.
    pub clump_size: f32,
    /// The paint layer it grows on, or -1 for everywhere.
    pub layer: i32,
    /// Degrees from flat it grows between.
    pub slope: [f32; 2],
    /// Metres above the actor it grows between.
    pub altitude: [f32; 2],
    /// Scale range.
    pub scale: [f32; 2],
    /// How far each instance's tint strays, 0 to 1.
    pub tint: f32,
    /// 0 stands upright, 1 leans with the ground.
    pub align: f32,
    /// Metres pushed into the ground, so roots and rock bases don't float.
    pub sink: f32,
    /// Keep clear of other actors' footprints.
    pub avoid_actors: bool,
    /// Give each instance a solid trunk (or rock) collider.
    pub collide: bool,
    /// Collider radius, metres, before scale.
    pub radius: f32,
    /// Metres end to end along X of something that lies down, before scale:
    /// a log. It collides and is measured to as long as that. 0 stands up.
    #[serde(skip_serializing_if = "is_zero")]
    pub length: f32,
    /// Metres past which the lighter level draws.
    pub lod1_distance: f32,
    /// An image drawn on crossed quads far away, or a light model of its own.
    /// Empty skips that level.
    pub billboard: String,
    pub billboard_distance: f32,
    /// Metres past which nothing draws.
    pub cull_distance: f32,
    /// A density map in the terrain store; empty grows everywhere the
    /// rules allow.
    pub density_map: String,
    /// Places in the terrain store that something gave this layer, such as a
    /// World generator. It stands there, thinned by the density map, and
    /// scatters nothing of its own.
    #[serde(skip_serializing_if = "String::is_empty")]
    #[schema(skip)]
    pub placed: String,
    pub seed: u32,
    /// What it grows by besides, top to bottom (see [`super::ecology`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<EcologyRule>,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

impl Default for ScatterLayer {
    fn default() -> Self {
        Self {
            name: "Trees".to_string(),
            model: String::new(),
            model_lod1: String::new(),
            shape: ScatterShape::Tree,
            color: "#3F6B2A".to_string(),
            density: 0.5,
            spacing: 3.0,
            clumping: 0.4,
            clump_size: 24.0,
            layer: -1,
            slope: [0.0, 30.0],
            altitude: [-100_000.0, 100_000.0],
            scale: [0.8, 1.3],
            tint: 0.12,
            align: 0.0,
            sink: 0.1,
            avoid_actors: true,
            collide: true,
            radius: 0.35,
            length: 0.0,
            lod1_distance: 60.0,
            billboard: String::new(),
            billboard_distance: 160.0,
            cull_distance: 450.0,
            density_map: String::new(),
            placed: String::new(),
            seed: 1,
            rules: Vec::new(),
        }
    }
}

impl ScatterLayer {
    pub fn normalize(&mut self, layers: usize) {
        let finite = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        self.model = self.model.trim().to_string();
        self.model_lod1 = self.model_lod1.trim().to_string();
        self.billboard = self.billboard.trim().to_string();
        self.density = finite(self.density, 0.5).clamp(0.0, 100.0);
        self.spacing = finite(self.spacing, 3.0).clamp(0.1, 1000.0);
        self.clumping = finite(self.clumping, 0.4).clamp(0.0, 1.0);
        self.clump_size = finite(self.clump_size, 24.0).clamp(0.5, 10_000.0);
        self.layer = self.layer.clamp(-1, layers as i32 - 1);
        let ordered = |range: [f32; 2], lo: f32, hi: f32| {
            let mut r = range.map(|v| finite(v, lo).clamp(lo, hi));
            if r[0] > r[1] {
                r.swap(0, 1);
            }
            r
        };
        self.slope = ordered(self.slope, 0.0, 90.0);
        self.altitude = ordered(self.altitude, -100_000.0, 100_000.0);
        self.scale = ordered(self.scale, 0.01, 100.0);
        self.tint = finite(self.tint, 0.12).clamp(0.0, 1.0);
        self.align = finite(self.align, 0.0).clamp(0.0, 1.0);
        self.sink = finite(self.sink, 0.1).clamp(0.0, 100.0);
        self.radius = finite(self.radius, 0.35).clamp(0.01, 100.0);
        self.length = finite(self.length, 0.0).clamp(0.0, 200.0);
        self.cull_distance = finite(self.cull_distance, 450.0).clamp(1.0, 100_000.0);
        self.lod1_distance = finite(self.lod1_distance, 60.0).clamp(0.5, self.cull_distance);
        self.billboard_distance =
            finite(self.billboard_distance, 160.0).clamp(self.lod1_distance, self.cull_distance);
        self.density_map = self.density_map.trim().to_string();
        self.placed = self.placed.trim().to_string();
    }
}

/// What the ground offers vegetation, all at the terrain's resolution.
#[derive(Clone, Copy)]
pub struct Ground<'a> {
    pub field: &'a Heightfield,
    pub shape: &'a Shape,
    /// Baked layer weights.
    pub weights: Option<&'a [[u8; 4]]>,
    pub holes: Option<&'a [u8]>,
}

impl Ground<'_> {
    fn nearest(&self, x: f32, z: f32) -> usize {
        let [i, j] = self.shape.sample(x, z);
        let last = (self.shape.side - 1) as f32;
        let (i, j) = (
            i.round().clamp(0.0, last) as u32,
            j.round().clamp(0.0, last) as u32,
        );
        (j * self.shape.side + i) as usize
    }

    /// How much of paint layer `layer` covers local X, Z; -1 is everywhere.
    fn layer(&self, layer: i32, x: f32, z: f32) -> f32 {
        match (layer, self.weights) {
            (layer, Some(weights)) if layer >= 0 => {
                weights[self.nearest(x, z)][layer as usize & 3] as f32 / 255.0
            }
            // Without weights everything is layer 0.
            (layer, None) if layer > 0 => 0.0,
            _ => 1.0,
        }
    }

    fn hole(&self, x: f32, z: f32) -> bool {
        self.holes
            .is_some_and(|holes| holes[self.nearest(x, z)] > 127)
    }

    fn density(map: Option<&[u8]>, index: usize) -> f32 {
        map.map_or(1.0, |map| map[index] as f32 / 255.0)
    }
}

/// What left a spot empty.
#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    Outside,
    Hole,
    /// A mask that keeps everything clear, by name.
    Cleared(String),
    /// It drew more than its chance.
    Thin,
    Slope(f32),
    Altitude(f32),
    /// By its place in the list of footprints.
    Actor(usize),
}

/// The cells of a grid `cell` metres wide that a rectangle reaches.
fn cells(origin: [f32; 2], cell: f32, lo: [f32; 2], hi: [f32; 2]) -> ([i64; 2], [i64; 2]) {
    (
        [0, 1].map(|k| ((lo[k] - origin[k]) / cell).floor() as i64),
        [0, 1].map(|k| ((hi[k] - origin[k]) / cell).ceil() as i64),
    )
}

fn cell_number(cx: i64, cz: i64) -> u32 {
    (cx as u32).wrapping_mul(0x9E37_79B9) ^ (cz as u32).wrapping_mul(0x85EB_CA6B)
}

/// The spot of a 5 by 5 block of cells nearest to a place.
fn nearest_cell(
    origin: [f32; 2],
    cell: f32,
    near: [f32; 2],
    spot: impl Fn(u32, i64, i64) -> [f32; 2],
) -> (i64, i64) {
    let middle = [0, 1].map(|k| ((near[k] - origin[k]) / cell).floor() as i64);
    let around = (-2..=2).flat_map(|z| (-2..=2).map(move |x| (middle[0] + x, middle[1] + z)));
    around
        .min_by(|a, b| {
            let far = |&(cx, cz): &(i64, i64)| {
                let [x, z] = spot(cell_number(cx, cz), cx, cz);
                (x - near[0]).powi(2) + (z - near[1]).powi(2)
            };
            far(a).total_cmp(&far(b))
        })
        .expect("a block of cells")
}

/// One grass blade, in the terrain's local frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blade {
    pub root: [f32; 3],
    pub normal: [f32; 3],
    pub height: f32,
    pub width: f32,
    /// Radians about the ground normal.
    pub facing: f32,
    /// 0-1, which blades thin out first with distance.
    pub rank: f32,
    /// A small random lean, 0-1.
    pub lean: f32,
    pub shade: f32,
}

/// Blades in a local X, Z rectangle. Cells are fixed to the terrain, so a
/// blade belongs to exactly one rectangle of any tiling. Stops at `limit`.
pub fn grass_blades(
    ground: &Ground,
    grass: &GrassLayer,
    rules: Option<&Rules>,
    density_map: Option<&[u8]>,
    min: [f32; 2],
    max: [f32; 2],
    limit: usize,
) -> Vec<Blade> {
    let mut out = Vec::new();
    if grass.density <= 0.0 {
        return out;
    }
    let (origin, cell) = grass_grid(ground.shape, grass);
    let lo = [min[0].max(origin[0]), min[1].max(origin[1])];
    let hi = [max[0].min(-origin[0]), max[1].min(-origin[1])];
    if lo[0] >= hi[0] || lo[1] >= hi[1] {
        return out;
    }
    let (first, last) = cells(origin, cell, lo, hi);
    for cz in first[1]..last[1] {
        for cx in first[0]..last[0] {
            let n = cell_number(cx, cz);
            let [x, z] = grass_spot(origin, cell, grass.seed, n, cx, cz);
            // Half-open, so neighbouring rectangles never both take a blade.
            if x < lo[0] || x >= hi[0] || z < lo[1] || z >= hi[1] {
                continue;
            }
            if let Ok(blade) = blade(ground, grass, rules, density_map, n, [x, z], None) {
                out.push(blade);
                if out.len() >= limit {
                    return out;
                }
            }
        }
    }
    out
}

/// The blade whose cell lies nearest to a place, or why it isn't there.
pub(super) fn grass_near(
    ground: &Ground,
    grass: &GrassLayer,
    rules: &Rules,
    density_map: Option<&[u8]>,
    near: [f32; 2],
    trace: &mut Trace,
) -> Option<Result<Blade, Why>> {
    if grass.density <= 0.0 {
        return None;
    }
    let (origin, cell) = grass_grid(ground.shape, grass);
    let spot = |n, cx, cz| grass_spot(origin, cell, grass.seed, n, cx, cz);
    let (cx, cz) = nearest_cell(origin, cell, near, spot);
    let n = cell_number(cx, cz);
    let at = spot(n, cx, cz);
    trace.at = at;
    if !ground.shape.contains(at[0], at[1]) {
        return Some(Err(Why::Outside));
    }
    let rules = Some(rules);
    Some(blade(ground, grass, rules, density_map, n, at, Some(trace)))
}

fn grass_grid(shape: &Shape, grass: &GrassLayer) -> ([f32; 2], f32) {
    (shape.size.map(|s| -s * 0.5), 1.0 / grass.density.sqrt())
}

fn grass_spot(origin: [f32; 2], cell: f32, seed: u32, n: u32, cx: i64, cz: i64) -> [f32; 2] {
    [
        origin[0] + (cx as f32 + unit(hash(seed, n, 0))) * cell,
        origin[1] + (cz as f32 + unit(hash(seed, n, 1))) * cell,
    ]
}

fn blade(
    ground: &Ground,
    grass: &GrassLayer,
    rules: Option<&Rules>,
    density_map: Option<&[u8]>,
    n: u32,
    [x, z]: [f32; 2],
    mut trace: Option<&mut Trace>,
) -> Result<Blade, Why> {
    let shape = ground.shape;
    if ground.hole(x, z) {
        return Err(Why::Hole);
    }
    if let Some(mask) = rules.and_then(|r| r.cleared(shape, x, z)) {
        return Err(Why::Cleared(mask.to_string()));
    }
    let index = ground.nearest(x, z);
    let mut chance = ground.layer(grass.layer, x, z) * Ground::density(density_map, index);
    if let Some(trace) = trace.as_deref_mut() {
        let covered = ground.layer(grass.layer, x, z);
        trace.step("Paint", format!("{:.0}% covered", covered * 100.0), covered);
        if density_map.is_some() {
            let painted = Ground::density(density_map, index);
            let says = format!("{:.0}% painted in", painted * 100.0);
            trace.step("Density map", says, chance);
        }
    }
    let mut size = 1.0;
    if let Some(rules) = rules.filter(|r| !r.is_empty()) {
        (chance, size) = rules.weigh(ground, [x, z], chance, 1.0, trace.as_deref_mut());
    }
    let roll = unit(hash(grass.seed, n, 2));
    if let Some(trace) = trace {
        (trace.chance, trace.roll) = (chance, roll);
    }
    if roll >= chance {
        return Err(Why::Thin);
    }
    let normal = ground.field.normal_at(shape, x, z);
    if normal[1] < grass.max_slope.to_radians().cos() {
        return Err(Why::Slope(normal[1].clamp(-1.0, 1.0).acos().to_degrees()));
    }
    let Some(y) = ground.field.height_at(shape, x, z) else {
        return Err(Why::Outside);
    };
    let t = unit(hash(grass.seed, n, 3));
    Ok(Blade {
        root: [x, y, z],
        normal,
        height: (grass.height[0] + (grass.height[1] - grass.height[0]) * t) * size,
        width: grass.width * (0.7 + 0.6 * unit(hash(grass.seed, n, 4))),
        facing: unit(hash(grass.seed, n, 5)) * std::f32::consts::TAU,
        rank: unit(hash(grass.seed, n, 6)),
        lean: unit(hash(grass.seed, n, 7)),
        shade: unit(hash(grass.seed, n, 8)) * 2.0 - 1.0,
    })
}

/// Grass blades as one mesh: five vertices a blade, tapering to a point.
/// `uv` carries each vertex's height up its blade (0-1) and the blade's
/// height in metres, `color`'s alpha the blade's rank, for the grass shader's
/// wind and distance thinning.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GrassMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub colors: Vec<[f32; 4]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

pub fn grass_mesh(blades: &[Blade], grass: &GrassLayer, origin: [f32; 3]) -> GrassMesh {
    let base = hex_to_linear(&grass.base_color);
    let tip = hex_to_linear(&grass.tip_color);
    let mut mesh = GrassMesh::default();
    for blade in blades {
        let up = glam::Vec3::from(blade.normal)
            .lerp(glam::Vec3::Y, 0.6)
            .normalize();
        let lean = glam::Vec3::new(blade.facing.cos(), 0.0, blade.facing.sin());
        let side =
            glam::Vec3::new(-blade.facing.sin(), 0.0, blade.facing.cos()) * blade.width * 0.5;
        let root = glam::Vec3::from(blade.root) - glam::Vec3::from(origin);
        let shade = 1.0 + blade.shade * grass.variation;
        let first = mesh.positions.len() as u32;
        for (t, half) in [
            (0.0f32, 1.0f32),
            (0.0, -1.0),
            (0.55, 0.75),
            (0.55, -0.75),
            (1.0, 0.0),
        ] {
            let bend = lean * (t * t * blade.lean * 0.3 * blade.height);
            let p = root + up * (t * blade.height) + bend + side * half * (1.0 - t * 0.4);
            mesh.positions.push(p.to_array());
            mesh.normals.push(blade.normal);
            let c: [f32; 4] = std::array::from_fn(|k| {
                if k == 3 {
                    blade.rank
                } else {
                    (base[k] + (tip[k] - base[k]) * t) * shade
                }
            });
            mesh.colors.push(c);
            mesh.uvs.push([t, blade.height]);
        }
        mesh.indices.extend_from_slice(&[
            first,
            first + 1,
            first + 2,
            first + 2,
            first + 1,
            first + 3,
            first + 2,
            first + 3,
            first + 4,
        ]);
    }
    mesh
}

/// A footprint scatter keeps clear of, local X, Z.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Avoid {
    pub center: [f32; 2],
    pub radius: f32,
}

/// One scattered tree or rock, in the terrain's local frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Instance {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: f32,
    /// Multiplied over the layer's color.
    pub tint: f32,
}

/// Every instance of a scatter layer that was given its places, up to
/// `limit`. They stand on the ground as it is now, wherever it is not cut
/// away, painted out or under another actor.
pub fn placed_instances(
    ground: &Ground,
    layer: &ScatterLayer,
    spots: &[super::store::Spot],
    density_map: Option<&[u8]>,
    avoid: &[Avoid],
    limit: usize,
) -> Vec<Instance> {
    spots
        .iter()
        .filter_map(|spot| given(ground, layer, None, spot, density_map, avoid, None).ok())
        .take(limit)
        .collect()
}

/// [`placed_instances`] by rules, of the spots filed under one patch.
pub(super) fn placed_patch(
    ground: &Ground,
    layer: &ScatterLayer,
    rules: &Rules,
    spots: &[super::store::Spot],
    density_map: Option<&[u8]>,
    avoid: &[Avoid],
    limit: usize,
) -> Vec<Instance> {
    spots
        .iter()
        .filter_map(|spot| given(ground, layer, Some(rules), spot, density_map, avoid, None).ok())
        .take(limit)
        .collect()
}

fn given(
    ground: &Ground,
    layer: &ScatterLayer,
    rules: Option<&Rules>,
    spot: &super::store::Spot,
    density_map: Option<&[u8]>,
    avoid: &[Avoid],
    mut trace: Option<&mut Trace>,
) -> Result<Instance, Why> {
    let [x, z] = spot.at;
    // Rolled from where it stands, so painting one out moves no other.
    let roll = |salt| {
        unit(hash(
            x.to_bits() ^ layer.seed,
            z.to_bits().rotate_left(16),
            salt,
        ))
    };
    if !ground.shape.contains(x, z) {
        return Err(Why::Outside);
    }
    if ground.hole(x, z) {
        return Err(Why::Hole);
    }
    if let Some(mask) = rules.and_then(|r| r.cleared(ground.shape, x, z)) {
        return Err(Why::Cleared(mask.to_string()));
    }
    let mut chance = Ground::density(density_map, ground.nearest(x, z));
    if let Some(trace) = trace.as_deref_mut() {
        trace.step("Given place", "Put here by a World generator", 1.0);
        if density_map.is_some() {
            let says = format!("{:.0}% painted in", chance * 100.0);
            trace.step("Density map", says, chance);
        }
    }
    let mut size = 1.0;
    let rules = rules.filter(|r| !r.is_empty());
    if let Some(rules) = rules {
        (chance, size) = rules.weigh(ground, [x, z], chance, 1.0, trace.as_deref_mut());
    }
    if let Some(trace) = trace {
        (trace.chance, trace.roll) = (chance, roll(1));
    }
    if (density_map.is_some() || rules.is_some()) && roll(1) >= chance {
        return Err(Why::Thin);
    }
    let Some(y) = ground.field.height_at(ground.shape, x, z) else {
        return Err(Why::Outside);
    };
    let reach = spot.scale * size;
    if let Some(actor) = in_the_way(avoid, x, z, layer.radius * reach) {
        return Err(Why::Actor(actor));
    }
    let normal = glam::Vec3::from(ground.field.normal_at(ground.shape, x, z));
    let own = layer.scale[0] + (layer.scale[1] - layer.scale[0]) * roll(2);
    let scale = reach * own;
    Ok(Instance {
        position: [x, y - layer.sink * scale, z],
        rotation: stood(layer, normal, spot.turn),
        scale,
        tint: 1.0 + (roll(3) * 2.0 - 1.0) * layer.tint,
    })
}

fn in_the_way(avoid: &[Avoid], x: f32, z: f32, radius: f32) -> Option<usize> {
    avoid.iter().position(|a| {
        let (dx, dz) = (x - a.center[0], z - a.center[1]);
        let keep = a.radius + radius;
        dx * dx + dz * dz < keep * keep
    })
}

/// Turned about its own up, which leans with the ground as the layer says.
fn stood(layer: &ScatterLayer, normal: glam::Vec3, turn: f32) -> [f32; 4] {
    let yaw = glam::Quat::from_rotation_y(turn * std::f32::consts::TAU);
    let up = glam::Vec3::Y.lerp(normal, layer.align).normalize();
    (glam::Quat::from_rotation_arc(glam::Vec3::Y, up) * yaw).to_array()
}

/// Every instance of a scatter layer, up to `limit`.
pub fn scatter_instances(
    ground: &Ground,
    layer: &ScatterLayer,
    density_map: Option<&[u8]>,
    avoid: &[Avoid],
    limit: usize,
) -> Vec<Instance> {
    let mut out = Vec::new();
    let shape = ground.shape;
    if scatter_chance(layer) <= 0.0 {
        return out;
    }
    let (origin, seed) = scatter_grid(shape, layer);
    let count = shape.size.map(|s| (s / layer.spacing).ceil() as i64);
    for cz in 0..count[1] {
        for cx in 0..count[0] {
            let n = cell_number(cx, cz);
            let at = scatter_spot(origin, layer.spacing, seed, n, cx, cz);
            if let Ok(instance) = grown(ground, layer, None, density_map, avoid, n, at, None) {
                out.push(instance);
                if out.len() >= limit {
                    return out;
                }
            }
        }
    }
    out
}

/// [`scatter_instances`] by rules, in one half-open rectangle.
pub(super) fn scatter_patch(
    ground: &Ground,
    layer: &ScatterLayer,
    rules: &Rules,
    density_map: Option<&[u8]>,
    avoid: &[Avoid],
    (lo, hi): ([f32; 2], [f32; 2]),
    limit: usize,
) -> Vec<Instance> {
    let mut out = Vec::new();
    if scatter_chance(layer) <= 0.0 {
        return out;
    }
    let (origin, seed) = scatter_grid(ground.shape, layer);
    let (first, last) = cells(origin, layer.spacing, lo, hi);
    for cz in first[1]..last[1] {
        for cx in first[0]..last[0] {
            let n = cell_number(cx, cz);
            let at = scatter_spot(origin, layer.spacing, seed, n, cx, cz);
            if (0..2).any(|k| at[k] < lo[k] || at[k] >= hi[k]) {
                continue;
            }
            let rules = Some(rules);
            if let Ok(instance) = grown(ground, layer, rules, density_map, avoid, n, at, None) {
                out.push(instance);
                if out.len() >= limit {
                    return out;
                }
            }
        }
    }
    out
}

/// The spot of a layer nearest to a place, and what stands there or why
/// nothing does.
#[allow(clippy::too_many_arguments)]
pub(super) fn scatter_near(
    ground: &Ground,
    layer: &ScatterLayer,
    rules: &Rules,
    spots: Option<&[super::store::Spot]>,
    density_map: Option<&[u8]>,
    avoid: &[Avoid],
    near: [f32; 2],
    trace: &mut Trace,
) -> Option<Result<Instance, Why>> {
    let rules = Some(rules);
    if let Some(spots) = spots {
        let far =
            |s: &super::store::Spot| (s.at[0] - near[0]).powi(2) + (s.at[1] - near[1]).powi(2);
        let spot = spots.iter().min_by(|a, b| far(a).total_cmp(&far(b)))?;
        trace.at = spot.at;
        let trace = Some(trace);
        return Some(given(ground, layer, rules, spot, density_map, avoid, trace));
    }
    if scatter_chance(layer) <= 0.0 {
        return None;
    }
    let (origin, seed) = scatter_grid(ground.shape, layer);
    let spot = |n, cx, cz| scatter_spot(origin, layer.spacing, seed, n, cx, cz);
    let (cx, cz) = nearest_cell(origin, layer.spacing, near, spot);
    let n = cell_number(cx, cz);
    let at = spot(n, cx, cz);
    trace.at = at;
    let trace = Some(trace);
    Some(grown(
        ground,
        layer,
        rules,
        density_map,
        avoid,
        n,
        at,
        trace,
    ))
}

/// One candidate per spacing cell, kept with this chance where the layer
/// grows fully.
fn scatter_chance(layer: &ScatterLayer) -> f32 {
    (layer.density / 100.0 * layer.spacing * layer.spacing).min(1.0)
}

fn scatter_grid(shape: &Shape, layer: &ScatterLayer) -> ([f32; 2], u32) {
    let seed = layer.seed.wrapping_mul(31).wrapping_add(17);
    (shape.size.map(|s| -s * 0.5), seed)
}

/// Jitter inside the middle of the cell, so neighbours keep apart.
fn scatter_spot(origin: [f32; 2], cell: f32, seed: u32, n: u32, cx: i64, cz: i64) -> [f32; 2] {
    [
        origin[0] + (cx as f32 + 0.15 + 0.7 * unit(hash(seed, n, 0))) * cell,
        origin[1] + (cz as f32 + 0.15 + 0.7 * unit(hash(seed, n, 1))) * cell,
    ]
}

#[allow(clippy::too_many_arguments)]
fn grown(
    ground: &Ground,
    layer: &ScatterLayer,
    rules: Option<&Rules>,
    density_map: Option<&[u8]>,
    avoid: &[Avoid],
    n: u32,
    [x, z]: [f32; 2],
    mut trace: Option<&mut Trace>,
) -> Result<Instance, Why> {
    let shape = ground.shape;
    let (_, seed) = scatter_grid(shape, layer);
    if !shape.contains(x, z) {
        return Err(Why::Outside);
    }
    if ground.hole(x, z) {
        return Err(Why::Hole);
    }
    if let Some(mask) = rules.and_then(|r| r.cleared(shape, x, z)) {
        return Err(Why::Cleared(mask.to_string()));
    }
    let clump = if layer.clumping > 0.0 {
        let v = value_noise(x / layer.clump_size, z / layer.clump_size, seed ^ 0x5EED);
        let bunched = ((v - 0.35) / 0.3).clamp(0.0, 1.0) * 2.0;
        1.0 + (bunched - 1.0) * layer.clumping
    } else {
        1.0
    };
    let full = scatter_chance(layer);
    let index = ground.nearest(x, z);
    let covered = ground.layer(layer.layer, x, z);
    let painted = Ground::density(density_map, index);
    let mut p = full * clump * covered * painted;
    if let Some(trace) = trace.as_deref_mut() {
        let says = format!("{} in 100 square metres", layer.density);
        trace.step("Density", says, full);
        if layer.clumping > 0.0 {
            trace.step("Clumping", format!("Times {clump:.2} here"), full * clump);
        }
        if layer.layer >= 0 {
            let says = format!("{:.0}% covered", covered * 100.0);
            trace.step("Paint", says, full * clump * covered);
        }
        if density_map.is_some() {
            trace.step(
                "Density map",
                format!("{:.0}% painted in", painted * 100.0),
                p,
            );
        }
    }
    let mut size = 1.0;
    if let Some(rules) = rules.filter(|r| !r.is_empty()) {
        (p, size) = rules.weigh(ground, [x, z], p, full, trace.as_deref_mut());
    }
    let roll = unit(hash(seed, n, 2));
    if let Some(trace) = trace {
        (trace.chance, trace.roll) = (p, roll);
    }
    if roll >= p {
        return Err(Why::Thin);
    }
    let normal = ground.field.normal_at(shape, x, z);
    let slope = normal[1].clamp(-1.0, 1.0).acos().to_degrees();
    if slope < layer.slope[0] || slope > layer.slope[1] {
        return Err(Why::Slope(slope));
    }
    let Some(y) = ground.field.height_at(shape, x, z) else {
        return Err(Why::Outside);
    };
    if y < layer.altitude[0] || y > layer.altitude[1] {
        return Err(Why::Altitude(y));
    }
    let own = layer.scale[0] + (layer.scale[1] - layer.scale[0]) * unit(hash(seed, n, 3));
    let scale = own * size;
    if let Some(actor) = in_the_way(avoid, x, z, layer.radius * scale) {
        return Err(Why::Actor(actor));
    }
    Ok(Instance {
        position: [x, y - layer.sink * scale, z],
        rotation: stood(layer, glam::Vec3::from(normal), unit(hash(seed, n, 4))),
        scale,
        tint: 1.0 + (unit(hash(seed, n, 5)) * 2.0 - 1.0) * layer.tint,
    })
}

/// Everything about a layer that moves or sizes what it stands, as text. Its
/// rules and its looks aside.
pub(super) fn placing_of(layer: &ScatterLayer) -> String {
    let bare = ScatterLayer {
        name: String::new(),
        model: String::new(),
        model_lod1: String::new(),
        color: String::new(),
        billboard: String::new(),
        lod1_distance: 0.0,
        billboard_distance: 0.0,
        cull_distance: 0.0,
        collide: false,
        placed: String::new(),
        density_map: String::new(),
        rules: Vec::new(),
        ..layer.clone()
    };
    serde_json::to_string(&bare).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat() -> (Heightfield, Shape) {
        (
            Heightfield::flat(129, 0.5),
            Shape {
                size: [64.0, 64.0],
                height: 10.0,
                side: 129,
            },
        )
    }

    #[test]
    fn grass_fills_to_its_density_and_tiles_without_overlap() {
        let (field, shape) = flat();
        let ground = Ground {
            field: &field,
            shape: &shape,
            weights: None,
            holes: None,
        };
        let grass = GrassLayer {
            density: 4.0,
            ..GrassLayer::default()
        };
        let all = grass_blades(
            &ground,
            &grass,
            None,
            None,
            [-32.0; 2],
            [32.0; 2],
            usize::MAX,
        );
        // 64 x 64 m at 4 a square metre.
        assert!((all.len() as f32 - 16384.0).abs() < 200.0, "{}", all.len());
        let left = grass_blades(
            &ground,
            &grass,
            None,
            None,
            [-32.0, -32.0],
            [0.0, 32.0],
            usize::MAX,
        );
        let right = grass_blades(
            &ground,
            &grass,
            None,
            None,
            [0.0, -32.0],
            [32.0, 32.0],
            usize::MAX,
        );
        assert_eq!(left.len() + right.len(), all.len());
        assert!(all.iter().all(|b| (b.root[1] - 5.0).abs() < 1e-4));
    }

    #[test]
    fn grass_keeps_to_its_layer_and_out_of_holes() {
        let (field, shape) = flat();
        let side = shape.side as usize;
        let mut weights = vec![[255u8, 0, 0, 0]; side * side];
        for j in 0..side {
            for i in side / 2..side {
                weights[j * side + i] = [0, 255, 0, 0];
            }
        }
        let mut holes = vec![0u8; side * side];
        for j in 0..side / 4 {
            for i in 0..side {
                holes[j * side + i] = 255;
            }
        }
        let ground = Ground {
            field: &field,
            shape: &shape,
            weights: Some(&weights),
            holes: Some(&holes),
        };
        let grass = GrassLayer {
            layer: 1,
            density: 2.0,
            ..GrassLayer::default()
        };
        let blades = grass_blades(
            &ground,
            &grass,
            None,
            None,
            [-32.0; 2],
            [32.0; 2],
            usize::MAX,
        );
        assert!(!blades.is_empty());
        assert!(blades.iter().all(|b| b.root[0] > -0.5 && b.root[2] > -16.5));
    }

    #[test]
    fn a_grass_mesh_has_five_vertices_a_blade() {
        let (field, shape) = flat();
        let ground = Ground {
            field: &field,
            shape: &shape,
            weights: None,
            holes: None,
        };
        let grass = GrassLayer::default();
        let blades = grass_blades(&ground, &grass, None, None, [0.0; 2], [2.0; 2], usize::MAX);
        let mesh = grass_mesh(&blades, &grass, [0.0, 5.0, 0.0]);
        assert_eq!(mesh.positions.len(), blades.len() * 5);
        assert_eq!(mesh.indices.len(), blades.len() * 9);
        let tip = mesh.positions[4];
        assert!(tip[1] > 0.2, "tips stand up: {tip:?}");
    }

    #[test]
    fn scatter_respects_spacing_slope_and_footprints() {
        let (field, shape) = flat();
        let ground = Ground {
            field: &field,
            shape: &shape,
            weights: None,
            holes: None,
        };
        let layer = ScatterLayer {
            density: 100.0,
            spacing: 2.0,
            clumping: 0.0,
            ..ScatterLayer::default()
        };
        let avoid = [Avoid {
            center: [0.0, 0.0],
            radius: 10.0,
        }];
        let trees = scatter_instances(&ground, &layer, None, &avoid, usize::MAX);
        assert!(trees.len() > 500, "{}", trees.len());
        for (k, a) in trees.iter().enumerate() {
            let r = (a.position[0].powi(2) + a.position[2].powi(2)).sqrt();
            assert!(r >= 10.0);
            for b in &trees[k + 1..] {
                let d = ((a.position[0] - b.position[0]).powi(2)
                    + (a.position[2] - b.position[2]).powi(2))
                .sqrt();
                assert!(d >= 0.59, "too close: {d}");
            }
        }
        let steep_only = ScatterLayer {
            slope: [20.0, 90.0],
            ..layer.clone()
        };
        assert!(scatter_instances(&ground, &steep_only, None, &[], usize::MAX).is_empty());
        assert_eq!(scatter_instances(&ground, &layer, None, &[], 10).len(), 10);
        // Same inputs, same forest.
        assert_eq!(
            trees,
            scatter_instances(&ground, &layer, None, &avoid, usize::MAX)
        );
    }

    #[test]
    fn a_density_map_limits_scatter_to_what_was_painted() {
        let (field, shape) = flat();
        let side = shape.side as usize;
        let mut map = vec![0u8; side * side];
        for j in 0..side {
            for i in 0..side / 2 {
                map[j * side + i] = 255;
            }
        }
        let ground = Ground {
            field: &field,
            shape: &shape,
            weights: None,
            holes: None,
        };
        let layer = ScatterLayer {
            density: 50.0,
            ..ScatterLayer::default()
        };
        let trees = scatter_instances(&ground, &layer, Some(&map), &[], usize::MAX);
        assert!(!trees.is_empty());
        assert!(trees.iter().all(|t| t.position[0] < 0.5));
    }

    /// A rough, painted, cut ground for the sums below.
    fn rough() -> (Heightfield, Shape, Vec<[u8; 4]>, Vec<u8>, Vec<u8>) {
        let (side, shape) = (
            129u32,
            Shape {
                size: [96.0, 80.0],
                height: 24.0,
                side: 129,
            },
        );
        let mut field = Heightfield::flat(side, 0.0);
        let (mut weights, mut holes, mut map) = (vec![], vec![], vec![]);
        for j in 0..side {
            for i in 0..side {
                let (x, z) = (i as f32, j as f32);
                let k = field.index(i, j);
                field.samples[k] = super::super::sculpt::fbm(x / 23.0, z / 23.0, 5);
                let w = (value_noise(x / 9.0, z / 9.0, 8) * 255.0) as u8;
                weights.push([255 - w, w, 0, 0]);
                holes.push(if (40..52).contains(&i) && (70..80).contains(&j) {
                    255
                } else {
                    0
                });
                map.push((value_noise(x / 14.0, z / 14.0, 11) * 255.0) as u8);
            }
        }
        (field, shape, weights, holes, map)
    }

    fn sum(values: impl IntoIterator<Item = f32>) -> (usize, u64) {
        let mut count = 0;
        let sum = values.into_iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| {
            count += 1;
            (h ^ v.to_bits() as u64).wrapping_mul(0x100_0000_01b3)
        });
        (count, sum)
    }

    /// Ground without ecology keeps every tree and blade where it always was.
    #[test]
    fn plain_layers_stand_where_they_always_stood() {
        let (field, shape, weights, holes, map) = rough();
        let ground = Ground {
            field: &field,
            shape: &shape,
            weights: Some(&weights),
            holes: Some(&holes),
        };
        let layer = ScatterLayer {
            density: 30.0,
            spacing: 1.5,
            layer: 1,
            slope: [2.0, 38.0],
            altitude: [4.0, 18.0],
            align: 0.6,
            seed: 77,
            ..ScatterLayer::default()
        };
        let avoid = [Avoid {
            center: [5.0, -8.0],
            radius: 6.0,
        }];
        let flat = |all: &[Instance]| {
            sum(all.iter().flat_map(|i| {
                let [x, y, z] = i.position;
                let [a, b, c, d] = i.rotation;
                [x, y, z, a, b, c, d, i.scale, i.tint]
            }))
        };
        let all = scatter_instances(&ground, &layer, Some(&map), &avoid, usize::MAX);
        let few = scatter_instances(&ground, &layer, None, &[], 100);
        let spots: Vec<_> = (0..400)
            .map(|n| super::super::store::Spot {
                at: [(n % 20) as f32 * 4.6 - 45.0, (n / 20) as f32 * 3.9 - 38.0],
                scale: 0.5 + n as f32 / 400.0,
                turn: n as f32 / 400.0,
            })
            .collect();
        let placed = placed_instances(&ground, &layer, &spots, Some(&map), &avoid, usize::MAX);
        let grass = GrassLayer {
            layer: 1,
            density: 9.0,
            max_slope: 30.0,
            ..GrassLayer::default()
        };
        let blades = grass_blades(
            &ground,
            &grass,
            None,
            Some(&map),
            [-20.0, -32.0],
            [12.0, 0.0],
            usize::MAX,
        );
        let blades = sum(blades.iter().flat_map(|b| {
            let [x, y, z] = b.root;
            [
                x, y, z, b.height, b.width, b.facing, b.rank, b.lean, b.shade,
            ]
        }));
        assert_eq!(
            [flat(&all), flat(&few), flat(&placed), blades],
            [
                (3186, 16557591526553084002),
                (900, 692465880441281727),
                (1611, 10114302850675092326),
                (9711, 5237620240944997440),
            ]
        );
    }
}

//! Worldgen graphs: `.blockgen` assets shaped after Hytale's Worldgen V2.
//!
//! A world structure picks biomes by ranges of a `biome_map` density and
//! blends their terrain densities across `transition` cells; each biome is
//! a terrain density (positive is solid), a material provider and props.
//! Densities are typed node trees with `inputs`, and `exports` are named
//! trees any node can `import`. Every cell asks only its own coordinates,
//! the seed and the graph, so streamed pages never change the world.
//!
//! A version 2 graph may stack named `domains` at the same XZ (a floating
//! island over a valley over a cave), each with its own climate, biomes and
//! terrain. A solid cell belongs to the highest-priority domain whose
//! terrain is solid there; its material and props come from that domain's
//! biome, and depth counts within that domain's own run of cells. Air takes
//! the lowest-priority domain's materials, so its sea fills the low ground.

use crate::Matter;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

// Not streamed yet: only its tests call it until the grid asks for cubes.
mod cubic;
pub use cubic::{Canvas, Page};

mod bounds;
mod caves;
pub mod corridor;
pub mod field;
mod network;
mod positions;
pub mod prefab;
mod regions;
mod rivers;
pub mod routes;
pub mod runs;
mod structures;
pub mod survey;
pub mod volume;
use bounds::Proof;
use caves::{Carve, Caves, Piece};
use positions::{Cell, Cells, Q};
use prefab::Prefabs;
pub use rivers::Stream;
use rivers::{Cut, Rivers, Stretch};
use structures::Structures;
pub use structures::{Built, Chest, Plan as Placement, Site};

pub mod parameters;
// Not called yet: the editor's preview and the grid will ask through it.
pub mod preview;

/// Nodes one graph may hold after its imports are expanded.
pub const MAX_NODES: usize = 4096;
/// Trial compiles spent finding members that change no cell.
const MAX_TRIALS: usize = 1024;
/// The farthest a prop may reach from its anchor, in cells.
const MAX_EXTENT: i32 = 16;
/// Columns kept per cache.
const CACHED_COLUMNS: usize = 4096;
/// The most named surfaces one graph may stack.
const MAX_DOMAINS: usize = 8;
/// The most overlays one domain may hold.
const MAX_OVERLAYS: usize = 8;

type Id = usize;

#[derive(Debug, Clone)]
enum D {
    Constant(f64),
    X,
    Y,
    Z,
    /// `y - base`, or the base itself.
    BaseHeight(f64, bool),
    Noise2(Fbm),
    Noise3(Fbm),
    /// Distance to the nearest jittered cell point, or that cell's value.
    Cell2 {
        scale: f64,
        jitter: f64,
        seed: u32,
        value: bool,
    },
    Sum(Vec<Id>),
    Multiply(Vec<Id>),
    Min(Vec<Id>),
    Max(Vec<Id>),
    Abs(Id),
    Pow(Id, f64),
    Clamp(Id, f64, f64),
    Normalize(Id, [f64; 4]),
    Curve(Id, Vec<(f64, f64)>),
    /// Then when the first input is not 0, else otherwise.
    Select(Id, Id, Id),
    Less(Id, Id),
    Greater(Id, Id),
    /// `a + (b - a) * t`.
    Mix(Id, Id, Id),
    Scale(Id, [f64; 3]),
    Offset(Id, [f64; 3]),
    YOverride(Id, f64),
    /// Moves x and z by 2D noise before asking the input.
    Warp(Id, Fbm, f64),
    /// A value for every cell, unlike its neighbours'.
    WhiteNoise(u32),
    /// Cells from the origin.
    Distance,
    /// Moves the origin to the enclosing cell's or structure's point, or back.
    Anchor(Id, bool),
    /// Cells around a positions tree's points.
    Cells(positions::Cells),
    /// A swept corridor's hold on a column, or the height it wants there.
    Corridor(corridor::Corridor),
}

#[derive(Debug, Clone, Copy)]
struct Fbm {
    scale: f64,
    octaves: u32,
    persistence: f64,
    lacunarity: f64,
    seed: u32,
}

#[derive(Debug, Clone)]
enum M {
    /// A block, or air for `air`/`empty`.
    Constant(Matter),
    /// The first provider that answers.
    Queue(Vec<usize>),
    Solidity(Option<usize>, Option<usize>),
    /// Layers counted down from the surface (or up from a ceiling).
    Depth {
        layers: Vec<(i32, usize)>,
        min_space: i32,
        ceiling: bool,
    },
    Range(Id, Vec<(f64, f64, usize)>),
    Horizontal(f64, f64, usize),
    Weighted(u32, Vec<(f64, usize)>),
}

#[derive(Debug, Clone)]
enum P {
    Cuboid([i32; 3], [i32; 3], Matter),
    Sphere(f64, [i32; 3], Matter),
    Tree {
        trunk: Matter,
        leaves: Matter,
        height: (i32, i32),
        radius: i32,
    },
    Column(Matter, (i32, i32)),
    Weighted(Vec<(f64, usize)>),
    Prefab(prefab::Pick),
    /// Something the world has a model for, which takes no cells.
    Object(survey::Object),
}

#[derive(Debug, Clone)]
enum Positions {
    Grid {
        spacing: i32,
        jitter: f64,
        seed: u32,
        triangular: bool,
    },
    List(Vec<[i32; 2]>),
    /// A positions tree, for anything past a plain grid or list.
    Tree(usize),
}

/// What a prop rule rolls its places from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rolls {
    /// Seeds the rule's own positions.
    seed: u32,
    /// Tells its rolls from another rule's at the same anchor.
    salt: i32,
}

#[derive(Debug, Clone)]
struct PropRule {
    /// A name its rolls follow, so rules listed around it never move it and
    /// it never moves them. Without one its place among the unnamed does.
    id: Option<String>,
    positions: Positions,
    chance: f64,
    /// Thin out through a biome edge by the biome's weight at the anchor,
    /// instead of stopping where the centre biome changes.
    blend: bool,
    on: BTreeSet<Matter>,
    gate: Option<Id>,
    prop: usize,
    extent: i32,
}

#[derive(Debug, Clone)]
struct Biome {
    name: String,
    min: f64,
    max: f64,
    climate: Climate,
    terrain: Id,
    material: usize,
    props: Vec<PropRule>,
    /// The look its leaves take in packed terrain, 0 for their own.
    foliage: Matter,
}

/// Seed, x, z and height.
type ColumnKey = (u32, i32, i32, i32);

/// A biome's preferred rectangle on a version 2 climate chart.
#[derive(Debug, Clone, Copy)]
struct Climate {
    temperature: (f64, f64),
    moisture: (f64, f64),
    priority: i64,
}

impl Climate {
    /// Squared distance to the rectangle's nearest edge, 0 inside it.
    fn score(&self, t: f64, m: f64) -> f64 {
        let off = |v: f64, (lo, hi): (f64, f64)| (lo - v).max(v - hi).max(0.0);
        off(t, self.temperature).powi(2) + off(m, self.moisture).powi(2)
    }
}

/// How a column picks its biome.
#[derive(Debug)]
enum Selector {
    /// Version 1: first `min`/`max` range holding `biome_map`, else the default.
    Ranges { map: Id, default: usize },
    /// Version 2: nearest climate rectangle, then priority, then name.
    Chart { temperature: Id, moisture: Id },
}

/// One named surface of a stacked world: its own climate, biomes and blend.
#[derive(Debug)]
struct Domain {
    name: String,
    priority: i64,
    selector: Selector,
    /// Where its biomes sit in the graph's list.
    biomes: std::ops::Range<usize>,
    transition: i32,
    /// A 2D height read at y 0, which overlays measure depth from.
    surface: Option<usize>,
    /// First match wins; each names a biome after the domain's own.
    overlays: Vec<Overlay>,
    /// Version 2: biomes planned per region in place of read per column.
    regions: Option<regions::Regions>,
}

/// A band of cells inside a domain that takes another biome's materials
/// and props: a snowy summit, a lush cave under dry land.
#[derive(Debug)]
struct Overlay {
    biome: usize,
    altitude: (f64, f64),
    height: (f64, f64),
    depth: (f64, f64),
    gate: Option<usize>,
}

/// Each domain's centre biome and blend weights at one XZ, in domain order.
type Plan = Vec<(usize, Vec<(usize, f64)>)>;

/// Worlds fill from cubic pages; whole columns stay as the reference the
/// pages are tested against.
struct Column {
    blocks: Vec<Matter>,
    top: i32,
    /// The domain that owns the top cell.
    top_domain: usize,
}

/// How often an export is imported and the density nodes its copies add,
/// nested imports included. Each import is its own copy.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Fanout {
    pub imports: usize,
    pub nodes: usize,
}

/// A compiled `.blockgen`.
pub struct Graph {
    d: Vec<D>,
    depends_y: Vec<bool>,
    m: Vec<M>,
    p: Vec<P>,
    q: Vec<Q>,
    /// Exported positions trees that something imports.
    named: BTreeMap<String, usize>,
    /// Tells this graph's cached points from another's.
    uid: u64,
    /// The document without members that change no cell, and its prefabs.
    kept: Value,
    prefabs: Prefabs,
    biomes: Vec<Biome>,
    /// Highest priority first, then by name.
    domains: Vec<Domain>,
    caves: Caves,
    rivers: Rivers,
    routes: Vec<routes::Route>,
    structures: Structures,
    inspection: Option<Mutex<structures::report::Inspection>>,
    id: u64,
    fanout: BTreeMap<String, Fanout>,
    ignored: Vec<String>,
    terrain: Mutex<BTreeMap<ColumnKey, Arc<Column>>>,
    columns: Mutex<BTreeMap<ColumnKey, Arc<Vec<Matter>>>>,
}

impl std::fmt::Debug for Graph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Graph({} nodes, {} biomes)",
            self.d.len(),
            self.biomes.len()
        )
    }
}

impl Graph {
    /// Density nodes after every import is copied in.
    pub fn nodes(&self) -> usize {
        self.d.len()
    }

    /// Each export's imports and the nodes they copy in, by name.
    pub fn fanout(&self) -> &BTreeMap<String, Fanout> {
        &self.fanout
    }

    /// Whether any cave runs through it.
    pub fn has_caves(&self) -> bool {
        !self.caves.is_empty()
    }

    /// The ways it lays over its finished land, which cube worlds don't have.
    pub fn routes(&self) -> &[routes::Route] {
        &self.routes
    }

    /// JSON pointers of members that change no cell: notes, unknown
    /// fields, values equal to their default, exports nobody imports.
    pub fn ignored(&self) -> &[String] {
        &self.ignored
    }

    /// Whether both make the same cells from the same seed.
    pub fn makes_the_same(&self, other: &Graph) -> bool {
        self.shape() == other.shape()
    }

    /// Everything compiled, id and caches aside: two graphs with the same
    /// shape make the same cells.
    fn shape(&self) -> String {
        format!(
            "{:?}",
            (
                &self.d,
                &self.m,
                &self.p,
                &self.q,
                &self.biomes,
                &self.domains,
                &self.caves,
                &self.rivers,
                &self.routes,
                &self.structures,
            )
        )
    }
}

/// What can cut into one column's terrain.
struct Near {
    caves: Vec<Piece>,
    rivers: Vec<Stretch>,
}

fn name_seed(seed: u32, name: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5 ^ seed;
    for b in name.bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    h ^ (h >> 15)
}

pub(crate) fn hash(seed: u32, a: i32, b: i32, c: i32) -> u32 {
    let mut h = seed
        ^ (a as u32).wrapping_mul(0x8da6_b343)
        ^ (b as u32).wrapping_mul(0xd816_3841)
        ^ (c as u32).wrapping_mul(0xcb1a_b31f);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^ (h >> 16)
}

pub(crate) fn unit(h: u32) -> f64 {
    f64::from(h) / f64::from(u32::MAX)
}

fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

const R: f64 = std::f64::consts::FRAC_1_SQRT_2;

const G2: [[f64; 2]; 8] = [
    [1.0, 0.0],
    [-1.0, 0.0],
    [0.0, 1.0],
    [0.0, -1.0],
    [R, R],
    [-R, R],
    [R, -R],
    [-R, -R],
];

const G3: [[f64; 3]; 12] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
];

/// Gradient noise in about -1..1.
fn gradient2(seed: u32, x: f64, z: f64) -> f64 {
    let (x0, z0) = (x.floor(), z.floor());
    let (fx, fz) = (x - x0, z - z0);
    let (ix, iz) = (x0 as i32, z0 as i32);
    let dot = |cx: i32, cz: i32, dx: f64, dz: f64| {
        let g = G2[(hash(seed, ix + cx, iz + cz, 0) & 7) as usize];
        g[0] * dx + g[1] * dz
    };
    let (u, v) = (fade(fx), fade(fz));
    let a = lerp(dot(0, 0, fx, fz), dot(1, 0, fx - 1.0, fz), u);
    let b = lerp(dot(0, 1, fx, fz - 1.0), dot(1, 1, fx - 1.0, fz - 1.0), u);
    (lerp(a, b, v) * 1.414).clamp(-1.0, 1.0)
}

fn gradient3(seed: u32, x: f64, y: f64, z: f64) -> f64 {
    let (x0, y0, z0) = (x.floor(), y.floor(), z.floor());
    let (fx, fy, fz) = (x - x0, y - y0, z - z0);
    let (ix, iy, iz) = (x0 as i32, y0 as i32, z0 as i32);
    let dot = |cx: i32, cy: i32, cz: i32| {
        let g = G3[(hash(seed, ix + cx, iy + cy, iz + cz) % 12) as usize];
        g[0] * (fx - f64::from(cx)) + g[1] * (fy - f64::from(cy)) + g[2] * (fz - f64::from(cz))
    };
    let (u, v, w) = (fade(fx), fade(fy), fade(fz));
    let x00 = lerp(dot(0, 0, 0), dot(1, 0, 0), u);
    let x10 = lerp(dot(0, 1, 0), dot(1, 1, 0), u);
    let x01 = lerp(dot(0, 0, 1), dot(1, 0, 1), u);
    let x11 = lerp(dot(0, 1, 1), dot(1, 1, 1), u);
    lerp(lerp(x00, x10, v), lerp(x01, x11, v), w).clamp(-1.0, 1.0)
}

impl Fbm {
    fn sample(&self, x: f64, y: Option<f64>, z: f64) -> f64 {
        let (mut sum, mut amp, mut freq, mut norm) = (0.0, 1.0, 1.0 / self.scale, 0.0);
        for o in 0..self.octaves {
            let s = self.seed.wrapping_add(o.wrapping_mul(0x9e37_79b9));
            sum += amp
                * match y {
                    None => gradient2(s, x * freq, z * freq),
                    Some(y) => gradient3(s, x * freq, y * freq, z * freq),
                };
            norm += amp;
            amp *= self.persistence;
            freq *= self.lacunarity;
        }
        sum / norm.max(1e-9)
    }
}

/// Per-column values of nodes that don't depend on y.
struct Cache {
    values: Vec<f64>,
    /// The point `anchor` nodes measure from.
    anchor: Option<[f64; 3]>,
    /// Flat cell nodes' points, by node and column.
    cells: Vec<(Id, f64, f64, Option<[f64; 3]>)>,
}

impl Cache {
    fn new(n: usize) -> Cache {
        Cache {
            values: vec![f64::NAN; n],
            anchor: None,
            cells: Vec::new(),
        }
    }
}

impl Graph {
    fn eval(&self, id: Id, p: [f64; 3], cache: &mut Cache) -> f64 {
        if !self.depends_y[id] {
            let v = cache.values[id];
            if !v.is_nan() {
                return v;
            }
        }
        let v = self.eval_raw(id, p, cache);
        if !self.depends_y[id] {
            cache.values[id] = v;
        }
        v
    }

    fn eval_raw(&self, id: Id, p: [f64; 3], c: &mut Cache) -> f64 {
        let [x, y, z] = p;
        match &self.d[id] {
            D::Constant(v) => *v,
            D::X => x,
            D::Y => y,
            D::Z => z,
            D::BaseHeight(base, distance) => {
                if *distance {
                    y - base
                } else {
                    *base
                }
            }
            D::Noise2(f) => f.sample(x, None, z),
            D::Noise3(f) => f.sample(x, Some(y), z),
            D::Cell2 {
                scale,
                jitter,
                seed,
                value,
            } => {
                let (cx, cz) = (x / scale, z / scale);
                let (ix, iz) = (cx.floor() as i32, cz.floor() as i32);
                let mut best = (f64::MAX, 0u32);
                for dx in -1..=1 {
                    for dz in -1..=1 {
                        let h = hash(*seed, ix + dx, iz + dz, 1);
                        let px = f64::from(ix + dx) + 0.5 + (unit(h) - 0.5) * jitter;
                        let pz =
                            f64::from(iz + dz) + 0.5 + (unit(h.rotate_left(16)) - 0.5) * jitter;
                        let d = ((px - cx).powi(2) + (pz - cz).powi(2)).sqrt();
                        if d < best.0 {
                            best = (d, h);
                        }
                    }
                }
                if *value {
                    unit(best.1.wrapping_mul(0x2c1b_3c6d)) * 2.0 - 1.0
                } else {
                    best.0
                }
            }
            D::Sum(i) => i.iter().map(|i| self.eval(*i, p, c)).sum(),
            D::Multiply(i) => i.iter().map(|i| self.eval(*i, p, c)).product(),
            D::Min(i) => i
                .iter()
                .map(|i| self.eval(*i, p, c))
                .fold(f64::MAX, f64::min),
            D::Max(i) => i
                .iter()
                .map(|i| self.eval(*i, p, c))
                .fold(f64::MIN, f64::max),
            D::Abs(i) => self.eval(*i, p, c).abs(),
            D::Pow(i, e) => {
                let v = self.eval(*i, p, c);
                v.signum() * v.abs().powf(*e)
            }
            D::Clamp(i, lo, hi) => self.eval(*i, p, c).clamp(*lo, *hi),
            D::Normalize(i, [a, b, to_a, to_b]) => {
                let v = self.eval(*i, p, c);
                to_a + (v - a) / (b - a) * (to_b - to_a)
            }
            D::Curve(i, points) => {
                let v = self.eval(*i, p, c);
                curve(points, v)
            }
            D::Select(cond, then, other) => {
                if self.eval(*cond, p, c) != 0.0 {
                    self.eval(*then, p, c)
                } else {
                    self.eval(*other, p, c)
                }
            }
            D::Less(a, b) => f64::from(u8::from(self.eval(*a, p, c) < self.eval(*b, p, c))),
            D::Greater(a, b) => f64::from(u8::from(self.eval(*a, p, c) > self.eval(*b, p, c))),
            D::Mix(a, b, t) => {
                let t = self.eval(*t, p, c);
                lerp(self.eval(*a, p, c), self.eval(*b, p, c), t)
            }
            D::Scale(i, s) => self.eval(*i, [x * s[0], y * s[1], z * s[2]], c),
            D::Offset(i, o) => self.eval(*i, [x + o[0], y + o[1], z + o[2]], c),
            D::YOverride(i, v) => self.eval(*i, [x, *v, z], c),
            D::Warp(i, f, strength) => {
                let dx = f.sample(x, None, z) * strength;
                let dz = f.sample(x + 517.0, None, z - 211.0) * strength;
                self.eval(*i, [x + dx, y, z + dz], c)
            }
            D::WhiteNoise(seed) => {
                let [a, b, c] = p.map(|v| v.floor() as i32);
                unit(hash(*seed, a, b, c)) * 2.0 - 1.0
            }
            D::Distance => (x * x + y * y + z * z).sqrt(),
            D::Anchor(i, back) => {
                let a = c.anchor.unwrap_or_default();
                let sign = if *back { 1.0 } else { -1.0 };
                self.eval(*i, [0, 1, 2].map(|k| p[k] + a[k] * sign), c)
            }
            D::Cells(cells) => self.cell(id, cells, p, c),
            D::Corridor(c) => c.eval(x, z),
        }
    }

    /// Terrain solidity after caves and rivers, and the block a wet cave,
    /// a river or its bed leaves in place of the materials.
    /// Caves only hollow out rock, so a tunnel above ground adds nothing.
    fn after_caves(&self, near: &Near, p: [f64; 3], solid: bool) -> (bool, Option<Matter>) {
        if !solid {
            return (false, None);
        }
        if !near.caves.is_empty() {
            match self.caves.at(&near.caves, p) {
                Carve::Rock => {}
                Carve::Air => return (false, None),
                Carve::Water(b) => return (false, Some(b)),
            }
        }
        match self.river_cut(&near.rivers, p) {
            Cut::Rock => (true, None),
            Cut::Bed(b) => (true, Some(b)),
            Cut::Air => (false, None),
            Cut::Water(b) => (false, Some(b)),
        }
    }

    /// The cave pieces and river stretches that can touch column `x`, `z`.
    fn near(&self, x: i32, z: i32) -> Near {
        self.near_point(f64::from(x), f64::from(z))
    }

    fn near_point(&self, x: f64, z: f64) -> Near {
        Near {
            caves: self.caves.near(x, z),
            rivers: self.rivers_near(x, z),
        }
    }

    /// The biome whose materials and props cell `p` takes: the first
    /// overlay of domain `d` that holds there, or the domain's `centre`.
    fn cell_biome(&self, d: usize, centre: usize, p: [f64; 3], cache: &mut Cache) -> usize {
        let domain = &self.domains[d];
        if domain.overlays.is_empty() {
            return centre;
        }
        let height = domain
            .surface
            .map(|s| self.eval(s, [p[0], 0.0, p[2]], cache));
        let inside = |(lo, hi): (f64, f64), v: f64| lo <= v && v <= hi;
        for o in &domain.overlays {
            let fits = inside(o.altitude, p[1])
                && height.is_none_or(|h| inside(o.height, h) && inside(o.depth, h - p[1]))
                && o.gate.is_none_or(|g| self.eval(g, p, cache) > 0.0);
            if fits {
                return o.biome;
            }
        }
        centre
    }

    /// The biome of domain `d` at `x`, `z`.
    fn pick(&self, d: usize, x: f64, z: f64) -> usize {
        self.pick_in(d, x, z, &mut Cache::new(self.d.len()))
    }

    /// `pick` with the values already read for that column.
    fn pick_in(&self, d: usize, x: f64, z: f64, cache: &mut Cache) -> usize {
        let domain = &self.domains[d];
        match domain.selector {
            Selector::Ranges { map, default } => {
                let v = self.eval(map, [x, 0.0, z], cache);
                domain
                    .biomes
                    .clone()
                    .find(|&b| v >= self.biomes[b].min && v < self.biomes[b].max)
                    .unwrap_or(default)
            }
            Selector::Chart { .. } => match &domain.regions {
                Some(r) => self.region_pick(d, r, x, z),
                None => self.climate_pick(d, x, z, cache),
            },
        }
    }

    /// The nearest climate rectangle at `(x, z)` in a version 2 domain.
    fn climate_pick(&self, d: usize, x: f64, z: f64, cache: &mut Cache) -> usize {
        let domain = &self.domains[d];
        if domain.biomes.len() == 1 {
            return domain.biomes.start;
        }
        match domain.selector {
            Selector::Ranges { .. } => unreachable!("climate is version 2"),
            Selector::Chart {
                temperature,
                moisture,
            } => {
                let t = self.eval(temperature, [x, 0.0, z], cache);
                let m = self.eval(moisture, [x, 0.0, z], cache);
                // Lowest score, then highest priority, then name, so list order never matters.
                domain
                    .biomes
                    .clone()
                    .min_by(|&a, &b| {
                        let (ba, bb) = (&self.biomes[a], &self.biomes[b]);
                        ba.climate
                            .score(t, m)
                            .total_cmp(&bb.climate.score(t, m))
                            .then(bb.climate.priority.cmp(&ba.climate.priority))
                            .then(ba.name.cmp(&bb.name))
                    })
                    .unwrap_or(domain.biomes.start)
            }
        }
    }

    /// Domain `d`'s biome weights at a column: the centre's biome plus blending.
    fn biome_weights(&self, d: usize, x: i32, z: i32) -> (usize, Vec<(usize, f64)>) {
        self.biome_weights_in(d, x, z, &mut Cache::new(self.d.len()))
    }

    fn biome_weights_in(
        &self,
        d: usize,
        x: i32,
        z: i32,
        cache: &mut Cache,
    ) -> (usize, Vec<(usize, f64)>) {
        let at = |x: f64, z: f64| self.pick(d, x, z);
        let (fx, fz) = (f64::from(x), f64::from(z));
        let centre = self.pick_in(d, fx, fz, cache);
        let domain = &self.domains[d];
        if domain.transition == 0 || domain.biomes.len() < 2 {
            return (centre, vec![(centre, 1.0)]);
        }
        let r = f64::from(domain.transition);
        let mut weights: BTreeMap<usize, f64> = BTreeMap::new();
        *weights.entry(centre).or_default() += 1.0;
        for k in 0..8 {
            for ring in [0.5, 1.0] {
                let a = f64::from(k) * std::f64::consts::FRAC_PI_4;
                let b = at(fx + a.cos() * r * ring, fz + a.sin() * r * ring);
                *weights.entry(b).or_default() += 1.0 - ring * 0.5;
            }
        }
        let total: f64 = weights.values().sum();
        (
            centre,
            weights.into_iter().map(|(b, w)| (b, w / total)).collect(),
        )
    }

    /// Every domain's biomes at a column, read once per XZ.
    fn plan(&self, x: i32, z: i32) -> Plan {
        self.plan_in(x, z, &mut Cache::new(self.d.len()))
    }

    /// `plan`, keeping what it reads for the rest of the column.
    fn plan_in(&self, x: i32, z: i32, cache: &mut Cache) -> Plan {
        (0..self.domains.len())
            .map(|d| self.biome_weights_in(d, x, z, cache))
            .collect()
    }

    /// The domain that owns the cell at `p`: the first, by priority, whose
    /// blended terrain is solid there. Caves then carve what it gives.
    fn owner(
        &self,
        plan: &Plan,
        near: &Near,
        p: [f64; 3],
        cache: &mut Cache,
    ) -> (Option<usize>, Option<Matter>) {
        self.owner_from(plan, near, p, cache, 0)
    }

    fn owner_from(
        &self,
        plan: &Plan,
        near: &Near,
        p: [f64; 3],
        cache: &mut Cache,
        first: usize,
    ) -> (Option<usize>, Option<Matter>) {
        let owner = (first..plan.len()).find(|&d| {
            plan[d]
                .1
                .iter()
                .map(|(b, w)| w * self.eval(self.biomes[*b].terrain, p, cache))
                .sum::<f64>()
                > 0.0
        });
        match self.after_caves(near, p, owner.is_some()) {
            (true, wet) => (owner, wet),
            (false, wet) => (None, wet),
        }
    }

    fn material(&self, id: usize, ctx: &Here, cache: &mut Cache) -> Option<Matter> {
        match &self.m[id] {
            M::Constant(b) => Some(*b),
            M::Queue(list) => list.iter().find_map(|m| self.material(*m, ctx, cache)),
            M::Solidity(solid, empty) => {
                let pick = if ctx.solid { solid } else { empty };
                pick.and_then(|m| self.material(m, ctx, cache))
            }
            M::Depth {
                layers,
                min_space,
                ceiling,
            } => {
                if !ctx.solid || (!*ceiling && ctx.space < *min_space) {
                    return None;
                }
                let mut depth = if *ceiling { ctx.depth_up } else { ctx.depth };
                for (thickness, m) in layers {
                    if depth <= *thickness {
                        return self.material(*m, ctx, cache);
                    }
                    depth -= thickness;
                }
                None
            }
            M::Range(d, ranges) => {
                let v = self.eval(*d, ctx.p, cache);
                ranges
                    .iter()
                    .find(|(a, b, _)| v >= *a && v < *b)
                    .and_then(|(_, _, m)| self.material(*m, ctx, cache))
            }
            M::Horizontal(bottom, top, m) => {
                (ctx.p[1] >= *bottom && ctx.p[1] < *top).then_some(())?;
                self.material(*m, ctx, cache)
            }
            M::Weighted(seed, entries) => {
                let total: f64 = entries.iter().map(|(w, _)| w).sum();
                let [x, y, z] = ctx.p.map(|v| v as i32);
                let mut roll = unit(hash(*seed, x, y, z)) * total;
                for (w, m) in entries {
                    if roll < *w {
                        return self.material(*m, ctx, cache);
                    }
                    roll -= w;
                }
                None
            }
        }
    }

    fn terrain_column(&self, seed: u32, x: i32, z: i32, height: i32) -> Arc<Column> {
        let key = (seed, x, z, height);
        if let Some(c) = self.terrain.lock().unwrap().get(&key) {
            return c.clone();
        }
        let plan = self.plan(x, z);
        let mut cache = Cache::new(self.d.len());
        let h = height.max(0) as usize;
        let near = self.near(x, z);
        let (owner, wet): (Vec<Option<usize>>, Vec<Option<Matter>>) = (0..h)
            .map(|y| {
                self.owner(
                    &plan,
                    &near,
                    [f64::from(x), y as f64, f64::from(z)],
                    &mut cache,
                )
            })
            .unzip();
        // Depth into the floor counts down from the top of each run of one
        // domain's cells; space is the air above that run.
        let mut depth = vec![0; h];
        let mut space = vec![0; h];
        let (mut run, mut air, mut run_space) = (0, i32::MAX / 2, 0);
        for y in (0..h).rev() {
            let above = owner.get(y + 1).copied().flatten();
            match owner[y] {
                Some(o) => {
                    if above == Some(o) {
                        run += 1;
                    } else {
                        run = 1;
                        run_space = if above.is_none() { air } else { 0 };
                    }
                    depth[y] = run;
                    space[y] = run_space;
                }
                None => {
                    air = if above.is_some() { 1 } else { air + 1 };
                    run = 0;
                }
            }
        }
        let mut depth_up = vec![0; h];
        let mut run = 0;
        for y in 0..h {
            run = match owner[y] {
                Some(o) if y > 0 && owner[y - 1] == Some(o) => run + 1,
                Some(_) => 1,
                None => 0,
            };
            depth_up[y] = run;
        }
        let blocks: Vec<Matter> = (0..h)
            .map(|y| {
                let here = Here {
                    p: [f64::from(x), y as f64, f64::from(z)],
                    solid: owner[y].is_some(),
                    depth: depth[y],
                    depth_up: depth_up[y],
                    space: space[y],
                };
                // Air takes the lowest domain's materials, such as its sea.
                let o = owner[y].unwrap_or(plan.len() - 1);
                let material =
                    self.biomes[self.cell_biome(o, plan[o].0, here.p, &mut cache)].material;
                wet[y].unwrap_or_else(|| self.material(material, &here, &mut cache).unwrap_or(0))
            })
            .collect();
        let top = (0..h).rev().find(|y| owner[*y].is_some());
        let column = Arc::new(Column {
            blocks,
            top: top.map_or(-1, |y| y as i32),
            top_domain: top.and_then(|y| owner[y]).unwrap_or(0),
        });
        let mut map = self.terrain.lock().unwrap();
        if map.len() >= CACHED_COLUMNS {
            map.pop_first();
        }
        map.insert(key, column.clone());
        column
    }

    /// Every cell of one column, props included.
    pub fn column(&self, seed: u32, x: i32, z: i32, height: i32) -> Arc<Vec<Matter>> {
        let key = (seed, x, z, height);
        if let Some(c) = self.columns.lock().unwrap().get(&key) {
            return c.clone();
        }
        let mut blocks = self.terrain_column(seed, x, z, height).blocks.clone();
        let mut write = |cell: [i32; 3], block: Matter| {
            if cell[0] == x && cell[2] == z && (0..height).contains(&cell[1]) {
                let at = cell[1] as usize;
                if blocks[at] == 0 {
                    blocks[at] = block;
                }
            }
        };
        for (rolls, rule) in self.prop_rules(seed) {
            let extent = rule.extent;
            for anchor in rule.anchors(
                self,
                rolls.seed,
                [x - extent, z - extent],
                [x + extent, z + extent],
            ) {
                self.place(seed, rule, rolls.salt, anchor, height, &mut write);
            }
        }
        let column = Arc::new(blocks);
        let mut map = self.columns.lock().unwrap();
        if map.len() >= CACHED_COLUMNS {
            map.pop_first();
        }
        map.insert(key, column.clone());
        column
    }

    /// Every prop rule in placing order, with what it rolls from.
    fn prop_rules(&self, seed: u32) -> Vec<(Rolls, &PropRule)> {
        let mut unnamed = 0;
        self.biomes
            .iter()
            .flat_map(|b| &b.props)
            .map(|rule| {
                let rolls = match &rule.id {
                    Some(id) => Rolls {
                        seed: name_seed(seed, &format!("prop:{id}")),
                        salt: name_seed(0, id) as i32,
                    },
                    None => {
                        let n = unnamed;
                        unnamed += 1;
                        Rolls {
                            seed: name_seed(seed, &format!("prop{n}")),
                            salt: n,
                        }
                    }
                };
                (rolls, rule)
            })
            .collect()
    }

    /// Whether `rule` grows on a floor whose biome is `biome` (the centre
    /// biome `centre` or an overlay) given its roll `h`, already under the
    /// rule's chance. A blended rule grows where its own biome has weight,
    /// as often as that weight, unless an overlay holds.
    fn grows(
        &self,
        rule: &PropRule,
        biome: usize,
        centre: usize,
        weights: &[(usize, f64)],
        h: u32,
    ) -> bool {
        let owns = |b: usize| self.biomes[b].props.iter().any(|r| std::ptr::eq(r, rule));
        if !rule.blend || biome != centre {
            return owns(biome);
        }
        let weight: f64 = weights
            .iter()
            .filter(|(b, _)| owns(*b))
            .map(|(_, w)| w)
            .sum();
        // A second roll, so the first still decides the rule's own chance.
        weight > 0.0 && unit(h.rotate_left(16) ^ 0x5bd1_e995) < weight
    }

    fn place(
        &self,
        seed: u32,
        rule: &PropRule,
        salt: i32,
        [ax, az]: [i32; 2],
        height: i32,
        write: &mut impl FnMut([i32; 3], Matter),
    ) {
        let h = hash(name_seed(seed, "props"), ax, salt, az);
        if unit(h) >= rule.chance {
            return;
        }
        let ground = self.terrain_column(seed, ax, az, height);
        if ground.top < 0 || ground.top + 1 >= height {
            return;
        }
        // A prop belongs to the biome of the domain it stands on, or to the
        // overlay that holds at its floor.
        let (centre, weights) = self.biome_weights(ground.top_domain, ax, az);
        let floor = [f64::from(ax), f64::from(ground.top), f64::from(az)];
        let biome = self.cell_biome(
            ground.top_domain,
            centre,
            floor,
            &mut Cache::new(self.d.len()),
        );
        if !self.grows(rule, biome, centre, &weights, h) {
            return;
        }
        if !rule.on.is_empty() && !rule.on.contains(&ground.blocks[ground.top as usize]) {
            return;
        }
        let anchor = [ax, ground.top + 1, az];
        if let Some(gate) = rule.gate {
            let p = anchor.map(f64::from);
            if self.eval(gate, p, &mut Cache::new(self.d.len())) <= 0.0 {
                return;
            }
        }
        self.prop(rule.prop, anchor, h, write);
    }

    fn prop(&self, id: usize, a: [i32; 3], h: u32, write: &mut impl FnMut([i32; 3], Matter)) {
        let span = |(lo, hi): (i32, i32), h: u32| lo + (h % (hi - lo + 1).max(1) as u32) as i32;
        match &self.p[id] {
            P::Cuboid(from, to, b) => {
                for x in from[0]..=to[0] {
                    for y in from[1]..=to[1] {
                        for z in from[2]..=to[2] {
                            write([a[0] + x, a[1] + y, a[2] + z], *b);
                        }
                    }
                }
            }
            P::Sphere(r, offset, b) => {
                let c = [0, 1, 2].map(|i| a[i] + offset[i]);
                let n = r.ceil() as i32;
                for x in -n..=n {
                    for y in -n..=n {
                        for z in -n..=n {
                            if f64::from(x * x + y * y + z * z) <= r * r {
                                write([c[0] + x, c[1] + y, c[2] + z], *b);
                            }
                        }
                    }
                }
            }
            P::Tree {
                trunk,
                leaves,
                height,
                radius,
            } => {
                let tall = span(*height, h);
                for y in 0..tall {
                    write([a[0], a[1] + y, a[2]], *trunk);
                }
                let top = a[1] + tall;
                for y in -2..=1 {
                    let r = if y == 1 { radius - 1 } else { *radius };
                    for x in -r..=r {
                        for z in -r..=r {
                            let corner = x.abs() == r && z.abs() == r;
                            if !corner || hash(h, x, y, z) & 1 == 0 {
                                write([a[0] + x, top + y, a[2] + z], *leaves);
                            }
                        }
                    }
                }
            }
            P::Object(_) => {}
            P::Prefab(pick) => {
                for ([x, y, z], b) in pick.cells(h, 0) {
                    write([a[0] + x, a[1] + y, a[2] + z], b);
                }
            }
            P::Column(b, height) => {
                for y in 0..span(*height, h) {
                    write([a[0], a[1] + y, a[2]], *b);
                }
            }
            P::Weighted(entries) => {
                if let Some((p, h)) = weigh(entries, h) {
                    self.prop(p, a, h, write);
                }
            }
        }
    }

    /// The highest solid terrain cell in a column, before props.
    pub fn surface(&self, seed: u32, x: i32, z: i32, height: i32) -> i32 {
        self.terrain_column(seed, x, z, height).top
    }

    #[cfg(test)]
    pub fn biome_at(&self, x: i32, z: i32) -> &str {
        &self.biomes[self.biome_weights(0, x, z).0].name
    }
}

/// The prop roll `h` picks from a weighted list, and the roll it goes on with.
fn weigh(entries: &[(f64, usize)], h: u32) -> Option<(usize, u32)> {
    let total: f64 = entries.iter().map(|(w, _)| w).sum();
    let mut roll = unit(h.rotate_left(7)) * total;
    for (w, p) in entries {
        if roll < *w {
            return Some((*p, h.rotate_left(13)));
        }
        roll -= w;
    }
    None
}

struct Here {
    p: [f64; 3],
    solid: bool,
    depth: i32,
    depth_up: i32,
    space: i32,
}

fn curve(points: &[(f64, f64)], v: f64) -> f64 {
    if v <= points[0].0 {
        return points[0].1;
    }
    for w in points.windows(2) {
        if v <= w[1].0 {
            let t = (v - w[0].0) / (w[1].0 - w[0].0).max(1e-12);
            return lerp(w[0].1, w[1].1, t);
        }
    }
    points[points.len() - 1].1
}

impl PropRule {
    fn anchors(
        &self,
        g: &Graph,
        seed: u32,
        [x0, z0]: [i32; 2],
        [x1, z1]: [i32; 2],
    ) -> Vec<[i32; 2]> {
        match &self.positions {
            Positions::Tree(q) => {
                let mut out: Vec<_> = g
                    .positions(*q, [x0, z0], [x1, z1])
                    .into_iter()
                    .map(|[x, _, z]| [x, z])
                    .collect();
                out.dedup();
                out
            }
            Positions::List(points) => points
                .iter()
                .copied()
                .filter(|[x, z]| (x0..=x1).contains(x) && (z0..=z1).contains(z))
                .collect(),
            Positions::Grid {
                spacing,
                jitter,
                seed: own,
                triangular,
            } => positions::lattice(
                (*spacing, *jitter, seed ^ own, *triangular),
                [x0, z0],
                [x1, z1],
            ),
        }
    }
}

/// Reads a `.blockgen` document, resolving its materials through `block`.
pub fn parse(
    text: &str,
    seed: i64,
    block: &dyn Fn(&str) -> Result<Matter, String>,
) -> Result<Graph, String> {
    parse_with(text, seed, block, &Prefabs::default())
}

/// `parse` for a graph that places `prefabs`, read beforehand by path.
pub fn parse_with(
    text: &str,
    seed: i64,
    block: &dyn Fn(&str) -> Result<Matter, String>,
    prefabs: &Prefabs,
) -> Result<Graph, String> {
    let doc: Value =
        serde_json::from_str(text).map_err(|e| format!("not a worldgen graph ({e})"))?;
    let mut doc = parameters::resolve(doc)?;
    let pinned = prefab::pins::resolve(&mut doc, prefabs)?;
    let prefabs = pinned.as_ref().unwrap_or(prefabs);
    let (mut graph, used) = compile(&doc, seed, block, prefabs)?;
    // Members that change nothing (notes, unknown fields, unused exports)
    // stay out of the id, so editing them keeps saved worlds loading.
    let (kept, ignored) = effective(&doc, &graph.shape(), seed, block, prefabs);
    graph.id = preview::digest(&kept, seed, &used);
    // Unused exports do not take part in a world's checkpoint contract.
    graph
        .prefabs
        .retain(|key, _| used.contains_key(&format!("{key}#0")));
    graph.ignored = ignored;
    graph.kept = kept;
    Ok(graph)
}

/// The graph `doc` compiles to without the trial compiles that name it, for
/// trying many values of one recipe: the same cells `parse_with` makes, but
/// no generator id.
pub fn draft(
    doc: &Value,
    seed: i64,
    block: &dyn Fn(&str) -> Result<Matter, String>,
    prefabs: &Prefabs,
) -> Result<Graph, String> {
    let mut doc = parameters::resolve(doc.clone())?;
    let pinned = prefab::pins::resolve(&mut doc, prefabs)?;
    let (graph, _) = compile(&doc, seed, block, pinned.as_ref().unwrap_or(prefabs))?;
    Ok(graph)
}

/// A graph as data, for another thread to grow the same cells from.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Snapshot {
    kept: Value,
    cells: BTreeMap<String, Vec<([i32; 3], Matter)>>,
    id: u64,
}

impl Graph {
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            kept: self.kept.clone(),
            cells: self
                .prefabs
                .iter()
                .map(|(path, p)| (path.clone(), p.cells.clone()))
                .collect(),
            id: self.id,
        }
    }
}

impl Snapshot {
    /// The graph again, or `None` when its names no longer resolve to what
    /// they did.
    pub fn restore(
        self,
        seed: i64,
        block: &dyn Fn(&str) -> Result<Matter, String>,
    ) -> Option<Graph> {
        let mut prefabs = Prefabs::new();
        for (path, cells) in self.cells {
            prefabs.insert(path, Arc::new(prefab::Prefab::of(cells).ok()?));
        }
        let (mut graph, used) = compile(&self.kept, seed, block, &prefabs).ok()?;
        if preview::digest(&self.kept, seed, &used) != self.id {
            return None;
        }
        graph.id = self.id;
        graph.kept = self.kept;
        Some(graph)
    }
}

impl Graph {
    /// The same graph grown from another world seed.
    pub fn reseeded(
        &self,
        seed: i64,
        block: &dyn Fn(&str) -> Result<Matter, String>,
    ) -> Result<Graph, String> {
        let (mut graph, used) = compile(&self.kept, seed, block, &self.prefabs)?;
        graph.id = preview::digest(&self.kept, seed, &used);
        graph.ignored = self.ignored.clone();
        graph.kept = self.kept.clone();
        Ok(graph)
    }
}

/// `doc` without the object members whose removal leaves the compiled
/// graph as it was, and their JSON pointers. Array items always stay:
/// their order is meaning.
fn effective(
    doc: &Value,
    shape: &str,
    seed: i64,
    block: &dyn Fn(&str) -> Result<Matter, String>,
    prefabs: &Prefabs,
) -> (Value, Vec<String>) {
    fn prune(
        root: &mut Value,
        at: &mut Vec<Value>,
        same: &dyn Fn(&Value) -> bool,
        gone: &mut Vec<String>,
    ) {
        let node = match pointer_mut(root, at) {
            Some(n) => n.clone(),
            None => return,
        };
        match node {
            Value::Object(map) => {
                for key in map.keys() {
                    let mut trial = root.clone();
                    if let Some(Value::Object(o)) = pointer_mut(&mut trial, at) {
                        o.remove(key);
                    }
                    at.push(Value::String(key.clone()));
                    if same(&trial) {
                        *root = trial;
                        gone.push(pointer(at));
                    } else {
                        prune(root, at, same, gone);
                    }
                    at.pop();
                }
            }
            Value::Array(list) => {
                for n in 0..list.len() {
                    at.push(Value::from(n));
                    prune(root, at, same, gone);
                    at.pop();
                }
            }
            _ => {}
        }
    }
    // A trial compile per member; past the budget the rest count, so a
    // huge graph still loads fast and its id stays deterministic.
    let tried = std::cell::Cell::new(0);
    let same = |trial: &Value| {
        tried.set(tried.get() + 1);
        tried.get() <= MAX_TRIALS
            && compile(trial, seed, block, prefabs).is_ok_and(|(g, _)| g.shape() == shape)
    };
    let mut kept = doc.clone();
    let mut gone = Vec::new();
    prune(&mut kept, &mut Vec::new(), &same, &mut gone);
    (kept, gone)
}

/// `at` as a JSON pointer (RFC 6901).
fn pointer(at: &[Value]) -> String {
    at.iter()
        .map(|s| match s {
            Value::String(k) => format!("/{}", k.replace('~', "~0").replace('/', "~1")),
            other => format!("/{other}"),
        })
        .collect()
}

/// The value at `at` (keys and indices) inside `v`.
fn pointer_mut<'a>(v: &'a mut Value, at: &[Value]) -> Option<&'a mut Value> {
    let mut v = v;
    for s in at {
        v = match s {
            Value::String(k) => v.get_mut(k.as_str())?,
            Value::Number(n) => v.get_mut(n.as_u64()? as usize)?,
            _ => return None,
        };
    }
    Some(v)
}

/// The graph `doc` compiles to, with id 0, and the blocks its names resolved to.
fn compile(
    doc: &Value,
    seed: i64,
    block: &dyn Fn(&str) -> Result<Matter, String>,
    prefabs: &Prefabs,
) -> Result<(Graph, BTreeMap<String, Matter>), String> {
    let version = doc["version"].as_u64().unwrap_or(1);
    if !(1..=2).contains(&version) {
        return Err("this worldgen graph is a newer version".into());
    }
    let chart = version == 2;
    let mut b = Builder {
        seed: seed as u32 ^ (seed >> 32) as u32,
        constants: BTreeMap::new(),
        exports: doc["exports"].as_object().cloned().unwrap_or_default(),
        importing: Vec::new(),
        fanout: BTreeMap::new(),
        d: Vec::new(),
        m: Vec::new(),
        p: Vec::new(),
        q: Vec::new(),
        named: BTreeMap::new(),
        prop_ids: BTreeSet::new(),
        corridors: BTreeMap::new(),
        prefabs,
        block,
        used: Default::default(),
    };
    if let Some(constants) = doc["constants"].as_object() {
        for (name, v) in constants {
            let v = v
                .as_f64()
                .ok_or_else(|| format!("constant {name} is a number"))?;
            b.constants.insert(name.clone(), v);
        }
    }
    let present = |v: &Value, key: &str| v.get(key).is_some_and(|v| !v.is_null());
    let mut biomes: Vec<Biome> = Vec::new();
    let mut domains = Vec::new();
    match doc.get("domains").filter(|v| !v.is_null()) {
        None => domains.push(domain(&mut b, doc, chart, String::new(), 0, &mut biomes)?),
        Some(_) if !chart => return Err("domains are version 2: set version to 2".into()),
        Some(list) => {
            for key in ["climate", "biomes", "transition", "surface", "overlays"] {
                if present(doc, key) {
                    return Err(format!(
                        "a graph with domains gives each domain its own {key}: move it into a domain"
                    ));
                }
            }
            let list = list
                .as_array()
                .filter(|l| !l.is_empty() && l.len() <= MAX_DOMAINS)
                .ok_or(format!("domains lists 1 to {MAX_DOMAINS} named surfaces"))?;
            for (n, v) in list.iter().enumerate() {
                let name = v["name"].as_str().unwrap_or("").to_string();
                if name.is_empty() {
                    return Err(format!("domain {} needs a name", n + 1));
                }
                let priority = match v.get("priority") {
                    None | Some(Value::Null) => 0,
                    Some(p) => p
                        .as_i64()
                        .ok_or_else(|| format!("domain {name}: priority is a whole number"))?,
                };
                // Where two domains are solid in the same cell, priority
                // decides; a tie would leave it to list order.
                if let Some(other) = domains
                    .iter()
                    .find(|d: &&Domain| d.name == name || d.priority == priority)
                {
                    return Err(if other.name == name {
                        format!("two domains are named {name}: give each its own name")
                    } else {
                        format!(
                            "domains {} and {name} share priority {priority}: give one a higher priority so cells both make solid have an owner",
                            other.name
                        )
                    });
                }
                let d = domain(&mut b, v, chart, name.clone(), priority, &mut biomes)
                    .map_err(|e| format!("domain {name}: {e}"))?;
                domains.push(d);
            }
            domains.sort_by(|a, b| b.priority.cmp(&a.priority).then(a.name.cmp(&b.name)));
        }
    }
    let mut caves = match doc.get("caves") {
        None | Some(Value::Null) => Caves::default(),
        Some(_) if !chart => return Err("caves are version 2: set version to 2".into()),
        Some(list) => Caves::parse(list, &|v| b.seed_of(v), &|v| b.block(v))?,
    };
    match doc.get("cave_networks") {
        None | Some(Value::Null) => {}
        Some(_) if !chart => return Err("cave networks are version 2: set version to 2".into()),
        Some(list) => caves.add_networks(list, &|v| b.seed_of(v), &|v| b.block(v))?,
    }
    let mut rivers = Rivers::default();
    match doc.get("rivers") {
        None | Some(Value::Null) => {}
        Some(_) if !chart => return Err("rivers are version 2: set version to 2".into()),
        Some(list) => {
            let list = list
                .as_array()
                .filter(|l| !l.is_empty())
                .ok_or("rivers lists 1 to 4 networks")?;
            for (n, v) in list.iter().enumerate() {
                let at = |e: String| format!("river network {}: {e}", n + 1);
                let height = match v.get("height") {
                    None | Some(Value::Null) => {
                        return Err(at("give it a height: the land's height in cells".into()));
                    }
                    Some(h) => b.density(h).map_err(|e| at(format!("height: {e}")))?,
                };
                if depends_y(&b.d, height) {
                    return Err(at(
                        "height is read once per node: give it a density that does not read y"
                            .into(),
                    ));
                }
                let rule =
                    Graph::river_rule(v, height, b.seed_of(v), &|v| b.block(v)).map_err(at)?;
                rivers.push(rule)?;
            }
        }
    }
    let structures = match doc.get("structures") {
        None | Some(Value::Null) => Structures::default(),
        Some(_) if !chart => return Err("structures are version 2: set version to 2".into()),
        Some(list) => Structures::parse(list, &mut b)?,
    };
    let routes = match doc.get("routes") {
        None | Some(Value::Null) => Vec::new(),
        Some(_) if !chart => return Err("routes are version 2: set version to 2".into()),
        Some(list) => routes::parse(list)?,
    };
    let mut depends_y: Vec<bool> = (0..b.d.len()).map(|i| depends_y(&b.d, i)).collect();
    // Up a column a cell that isn't flat changes its point, so what it
    // anchors can't be kept.
    for i in 0..b.d.len() {
        if let D::Cells(Cells {
            returns: Cell::Density(inner),
            flat: false,
            ..
        }) = &b.d[i]
        {
            let mut under = vec![*inner];
            while let Some(i) = under.pop() {
                depends_y[i] = true;
                under.extend(children(&b.d[i]));
            }
        }
    }
    let used = b.used.take();
    let mut fanout = b.fanout;
    for name in b.exports.keys() {
        fanout.entry(name.clone()).or_default();
    }
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let graph = Graph {
        depends_y,
        id: 0,
        fanout,
        ignored: Vec::new(),
        d: b.d,
        m: b.m,
        p: b.p,
        q: b.q,
        named: b.named,
        uid: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        kept: Value::Null,
        prefabs: prefabs.clone(),
        biomes,
        domains,
        caves,
        rivers,
        routes,
        structures,
        inspection: None,
        terrain: Mutex::new(BTreeMap::new()),
        columns: Mutex::new(BTreeMap::new()),
    };
    if graph.has_stamps() {
        graph.stamp_budget()?;
    }
    Ok((graph, used))
}

/// One stack of biomes: the whole graph, or one of its `domains`, whose
/// biomes go on the end of `biomes`.
fn domain(
    b: &mut Builder,
    doc: &Value,
    chart: bool,
    name: String,
    priority: i64,
    biomes: &mut Vec<Biome>,
) -> Result<Domain, String> {
    let present = |v: &Value, key: &str| v.get(key).is_some_and(|v| !v.is_null());
    let selector = if chart {
        for key in ["biome_map", "default_biome"] {
            if present(doc, key) {
                return Err(format!(
                    "version 2 picks biomes from climate: drop {key} and give each biome temperature and moisture ranges"
                ));
            }
        }
        let fields = doc
            .get("climate")
            .filter(|v| v.is_object())
            .ok_or("version 2 needs a climate: give it temperature and moisture densities")?;
        let mut axis = |name: &str| match fields.get(name) {
            Some(v) if !v.is_null() => b.density(v).map_err(|e| format!("climate {name}: {e}")),
            _ => Err(format!("climate needs {name}: give it a density")),
        };
        let temperature = axis("temperature")?;
        let moisture = axis("moisture")?;
        Some((temperature, moisture))
    } else {
        if present(doc, "climate") {
            return Err("climate charts are version 2: set version to 2".into());
        }
        None
    };
    let biome_map = match (&selector, doc.get("biome_map")) {
        (Some(_), _) => 0,
        (None, Some(v)) if !v.is_null() => b.density(v)?,
        (None, _) => b.push(D::Constant(0.0))?,
    };
    let list = doc["biomes"]
        .as_array()
        .filter(|l| !l.is_empty() && l.len() <= 64)
        .ok_or("a worldgen graph lists 1 to 64 biomes")?;
    let start = biomes.len();
    for (n, v) in list.iter().enumerate() {
        let name = v["name"].as_str().unwrap_or("").to_string();
        if name.is_empty() {
            return Err(format!("biome {} needs a name", n + 1));
        }
        let at = |e: String| format!("biome {name}: {e}");
        let climate = if chart {
            for key in ["min", "max"] {
                if present(v, key) {
                    return Err(at(format!(
                        "version 2 has no {key}: use temperature and moisture ranges"
                    )));
                }
            }
            if biomes.iter().any(|b| b.name == name) {
                return Err(format!(
                    "two biomes are named {name}: give each its own name"
                ));
            }
            let priority = match v.get("priority") {
                None | Some(Value::Null) => 0,
                Some(p) => p
                    .as_i64()
                    .ok_or_else(|| at("priority is a whole number".into()))?,
            };
            Climate {
                temperature: climate_range(v, "temperature").map_err(at)?,
                moisture: climate_range(v, "moisture").map_err(at)?,
                priority,
            }
        } else {
            for key in ["temperature", "moisture", "priority"] {
                if present(v, key) {
                    return Err(at(format!(
                        "{key} belongs to climate charts: set version to 2"
                    )));
                }
            }
            Climate {
                temperature: (f64::NEG_INFINITY, f64::INFINITY),
                moisture: (f64::NEG_INFINITY, f64::INFINITY),
                priority: 0,
            }
        };
        let terrain = b.density(&v["terrain"]).map_err(at)?;
        let material = b.material(&v["materials"]).map_err(at)?;
        let mut props = Vec::new();
        for rule in v["props"].as_array().into_iter().flatten() {
            props.push(b.prop_rule(rule).map_err(at)?);
        }
        let foliage = foliage(v).map_err(at)?;
        biomes.push(Biome {
            min: v["min"].as_f64().unwrap_or(f64::MIN),
            max: v["max"].as_f64().unwrap_or(f64::MAX),
            climate,
            name,
            terrain,
            material,
            props,
            foliage,
        });
    }
    let selector = match selector {
        Some((temperature, moisture)) => Selector::Chart {
            temperature,
            moisture,
        },
        None => Selector::Ranges {
            map: biome_map,
            default: match doc["default_biome"].as_str() {
                None => start,
                Some(name) => biomes[start..]
                    .iter()
                    .position(|bm| bm.name == name)
                    .map(|n| start + n)
                    .ok_or_else(|| format!("default biome {name} is not listed"))?,
            },
        },
    };
    let transition = doc["transition"].as_i64().unwrap_or(8);
    if !(0..=64).contains(&transition) {
        return Err("transition is 0 to 64 cells".into());
    }
    let own = start..biomes.len();
    let surface = match doc.get("surface") {
        None | Some(Value::Null) => None,
        Some(_) if !chart => {
            return Err("surface and overlays are version 2: set version to 2".into());
        }
        Some(v) => {
            let s = b.density(v).map_err(|e| format!("surface: {e}"))?;
            if depends_y(&b.d, s) {
                return Err(
                    "surface is a height read once per column: give it a density that does not read y"
                        .into(),
                );
            }
            Some(s)
        }
    };
    let mut overlays = Vec::new();
    match doc.get("overlays") {
        None | Some(Value::Null) => {}
        Some(_) if !chart => {
            return Err("surface and overlays are version 2: set version to 2".into());
        }
        Some(list) => {
            let list = list
                .as_array()
                .filter(|l| l.len() <= MAX_OVERLAYS)
                .ok_or(format!("overlays lists up to {MAX_OVERLAYS} bands"))?;
            for (n, v) in list.iter().enumerate() {
                let name = v["name"].as_str().unwrap_or("").to_string();
                if name.is_empty() {
                    return Err(format!("overlay {} needs a name", n + 1));
                }
                if biomes.iter().any(|b| b.name == name) {
                    return Err(format!(
                        "two biomes are named {name}: give each its own name"
                    ));
                }
                let at = |e: String| format!("overlay {name}: {e}");
                let height = band(v, "height").map_err(at)?;
                let depth = band(v, "depth").map_err(at)?;
                let measured = height != (f64::NEG_INFINITY, f64::INFINITY)
                    || depth != (f64::NEG_INFINITY, f64::INFINITY);
                if measured && surface.is_none() {
                    return Err(at(
                        "height and depth measure from the surface: give the domain a surface density".into(),
                    ));
                }
                let gate = match v.get("where") {
                    None | Some(Value::Null) => None,
                    Some(g) => Some(b.density(g).map_err(at)?),
                };
                let material = b.material(&v["materials"]).map_err(at)?;
                let mut props = Vec::new();
                for rule in v["props"].as_array().into_iter().flatten() {
                    props.push(b.prop_rule(rule).map_err(at)?);
                }
                let foliage = foliage(v).map_err(at)?;
                overlays.push(Overlay {
                    biome: biomes.len(),
                    altitude: band(v, "altitude").map_err(at)?,
                    height,
                    depth,
                    gate,
                });
                biomes.push(Biome {
                    min: f64::MIN,
                    max: f64::MAX,
                    climate: Climate {
                        temperature: (f64::NEG_INFINITY, f64::INFINITY),
                        moisture: (f64::NEG_INFINITY, f64::INFINITY),
                        priority: 0,
                    },
                    name,
                    terrain: b.push(D::Constant(0.0))?,
                    material,
                    props,
                    foliage,
                });
            }
        }
    }
    let regions = match doc.get("regions") {
        None | Some(Value::Null) => None,
        Some(_) if !chart => return Err("regions are version 2: set version to 2".into()),
        Some(v) => Some(
            regions(b, v, &name, &biomes[own.clone()], own.start)
                .map_err(|e| format!("regions: {e}"))?,
        ),
    };
    Ok(Domain {
        name,
        priority,
        selector,
        biomes: own,
        transition: transition as i32,
        surface,
        overlays,
        regions,
    })
}

/// A domain's `regions` block, with biome names read from its own list.
fn regions(
    b: &Builder,
    v: &Value,
    domain: &str,
    own: &[Biome],
    start: usize,
) -> Result<regions::Regions, String> {
    if !v.is_object() {
        return Err("give regions as an object".into());
    }
    let find = |n: &Value| -> Result<usize, String> {
        let name = n.as_str().ok_or("name biomes as strings")?;
        own.iter()
            .position(|bm| bm.name == name)
            .map(|k| start + k)
            .ok_or_else(|| format!("{name} is not one of this domain's biomes"))
    };
    let whole = |key: &str, default: i64| -> Result<i32, String> {
        match v.get(key) {
            None | Some(Value::Null) => Ok(default as i32),
            Some(n) => n
                .as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .ok_or_else(|| format!("{key} is a whole number")),
        }
    };
    let one = |key: &str| match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(n) => find(n).map(Some),
    };
    let list = |key: &str| match v.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(l)) => Ok(l.clone()),
        Some(_) => Err(format!("{key} is a list")),
    };
    let mut rare = Vec::new();
    for n in list("rare")? {
        let k = find(&n)?;
        if rare.contains(&k) {
            return Err("rare lists each biome once".into());
        }
        rare.push(k);
    }
    let mut apart = Vec::new();
    for pair in list("apart")? {
        let pair = pair
            .as_array()
            .filter(|p| p.len() == 2)
            .ok_or("apart lists pairs of two biome names")?;
        let (x, y) = (find(&pair[0])?, find(&pair[1])?);
        if x == y {
            return Err("apart pairs two different biomes".into());
        }
        apart.push((x, y));
    }
    let buffer = one("buffer")?;
    match buffer {
        None if !apart.is_empty() => {
            return Err("apart needs a buffer biome to put between the pairs".into());
        }
        Some(k) if apart.iter().any(|&(x, y)| x == k || y == k) => {
            return Err(format!(
                "the buffer {} cannot be in an apart pair",
                own[k - start].name
            ));
        }
        _ => {}
    }
    let spawn = one("spawn")?;
    let kept = |k: usize| rare.contains(&k) || spawn == Some(k);
    if let Some(&(x, y)) = apart.iter().find(|(x, y)| kept(*x) && kept(*y)) {
        let name = |k: usize| own[k - start].name.as_str();
        return Err(format!(
            "{} and {} are both kept in their regions, so they cannot be kept apart",
            name(x),
            name(y)
        ));
    }
    let num = |key: &str, default: f64| match v.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(n) => n.as_f64().ok_or_else(|| format!("{key} is a number")),
    };
    regions::Regions::new(regions::Settings {
        size: whole("size", 512)?,
        sites: whole("sites", 4)?,
        jitter: num("jitter", 0.1)?,
        warp: num("warp", 0.0)?,
        seed: name_seed(b.seed, &format!("regions {domain}")),
        rare,
        spawn,
        apart,
        buffer,
    })
}

/// A `[lo, hi]` band where either end may be null for open, unbounded when
/// absent.
fn band(v: &Value, key: &str) -> Result<(f64, f64), String> {
    let wrong = || format!("{key} is [low, high], either one null for open, with low at most high");
    match v.get(key) {
        None | Some(Value::Null) => Ok((f64::NEG_INFINITY, f64::INFINITY)),
        Some(r) => match r.as_array().map(|a| a.as_slice()) {
            Some([lo, hi]) => {
                let end = |e: &Value, open: f64| match e {
                    Value::Null => Some(open),
                    e => e.as_f64().filter(|x| x.is_finite()),
                };
                match (end(lo, f64::NEG_INFINITY), end(hi, f64::INFINITY)) {
                    (Some(lo), Some(hi)) if lo <= hi => Ok((lo, hi)),
                    _ => Err(wrong()),
                }
            }
            _ => Err(wrong()),
        },
    }
}

/// A `[lo, hi]` climate range, unbounded when absent.
fn climate_range(v: &Value, key: &str) -> Result<(f64, f64), String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok((f64::NEG_INFINITY, f64::INFINITY)),
        Some(r) => match r.as_array().map(|a| a.as_slice()) {
            Some([lo, hi]) => match (lo.as_f64(), hi.as_f64()) {
                (Some(lo), Some(hi)) if lo.is_finite() && hi.is_finite() && lo <= hi => {
                    Ok((lo, hi))
                }
                _ => Err(format!("{key} is [low, high] with low at most high")),
            },
            _ => Err(format!("{key} is [low, high] with low at most high")),
        },
    }
}

fn depends_y(d: &[D], i: Id) -> bool {
    match &d[i] {
        D::Y | D::Noise3(_) | D::WhiteNoise(_) | D::Distance => true,
        D::BaseHeight(_, distance) => *distance,
        D::YOverride(..) => false,
        // A flat cell's point holds for the column; its own value may not.
        D::Cells(c) => !c.flat || matches!(c.returns, Cell::Density(i) if depends_y(d, i)),
        other => children(other).iter().any(|c| depends_y(d, *c)),
    }
}

/// The density nodes a node reads where it is read itself.
fn children(d: &D) -> Vec<Id> {
    match d {
        D::Constant(_)
        | D::X
        | D::Y
        | D::Z
        | D::BaseHeight(..)
        | D::Noise2(_)
        | D::Noise3(_)
        | D::Cell2 { .. }
        | D::WhiteNoise(_)
        | D::Corridor(_)
        | D::Distance => Vec::new(),
        D::Sum(v) | D::Multiply(v) | D::Min(v) | D::Max(v) => v.clone(),
        D::Abs(c)
        | D::Pow(c, _)
        | D::Clamp(c, ..)
        | D::Normalize(c, _)
        | D::Curve(c, _)
        | D::Scale(c, _)
        | D::Offset(c, _)
        | D::YOverride(c, _)
        | D::Anchor(c, _)
        | D::Warp(c, ..) => vec![*c],
        D::Select(a, b, c) | D::Mix(a, b, c) => vec![*a, *b, *c],
        D::Less(a, b) | D::Greater(a, b) => vec![*a, *b],
        D::Cells(c) => match c.returns {
            Cell::Density(i) => vec![i],
            _ => Vec::new(),
        },
    }
}

/// How packed terrain can tint a biome's leaves, from style 33 up.
pub const FOLIAGE: [&str; 6] = ["autumn", "jungle", "dry", "boreal", "frost", "birch"];

fn foliage(v: &Value) -> Result<Matter, String> {
    match v.get("foliage") {
        None | Some(Value::Null) => Ok(0),
        Some(f) => FOLIAGE
            .iter()
            .position(|name| f == name)
            .map(|n| 33 + n as Matter)
            .ok_or_else(|| format!("foliage is one of {}", FOLIAGE.join(", "))),
    }
}

struct Builder<'a> {
    seed: u32,
    constants: BTreeMap<String, f64>,
    exports: serde_json::Map<String, Value>,
    importing: Vec<String>,
    fanout: BTreeMap<String, Fanout>,
    d: Vec<D>,
    m: Vec<M>,
    p: Vec<P>,
    q: Vec<Q>,
    named: BTreeMap<String, usize>,
    prop_ids: BTreeSet<String>,
    corridors: BTreeMap<String, Arc<corridor::Print>>,
    prefabs: &'a Prefabs,
    block: &'a dyn Fn(&str) -> Result<Matter, String>,
    /// Every block name resolved, for the generator id.
    used: std::cell::RefCell<BTreeMap<String, Matter>>,
}

fn num(v: &Value, key: &str, default: f64) -> Result<f64, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(n) => n
            .as_f64()
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("{key} is a number")),
    }
}

fn triple(v: &Value, key: &str, default: f64) -> Result<[f64; 3], String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok([default; 3]),
        Some(Value::Number(n)) => Ok([n.as_f64().unwrap_or(default); 3]),
        Some(Value::Array(a)) if a.len() == 3 => {
            let mut out = [0.0; 3];
            for (o, n) in out.iter_mut().zip(a) {
                *o = n.as_f64().ok_or_else(|| format!("{key} holds numbers"))?;
            }
            Ok(out)
        }
        _ => Err(format!("{key} is a number or [x, y, z]")),
    }
}

fn cells(v: &Value, key: &str) -> Result<[i32; 3], String> {
    Ok(triple(v, key, 0.0)?.map(|n| n.round() as i32))
}

fn range(v: &Value, key: &str, default: (i32, i32)) -> Result<(i32, i32), String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Number(n)) => {
            let n = n.as_i64().unwrap_or(0) as i32;
            Ok((n, n))
        }
        Some(Value::Array(a)) if a.len() == 2 => {
            let lo = a[0].as_i64().ok_or("a range is two whole numbers")? as i32;
            let hi = a[1].as_i64().ok_or("a range is two whole numbers")? as i32;
            Ok((lo.min(hi), lo.max(hi)))
        }
        _ => Err(format!("{key} is a whole number or [min, max]")),
    }
}

impl Builder<'_> {
    fn push(&mut self, node: D) -> Result<Id, String> {
        if self.d.len() >= MAX_NODES {
            if !self.importing.is_empty() {
                return Err(format!(
                    "a worldgen graph holds at most {MAX_NODES} nodes, and copying export {} passes it: each import is its own copy, so import it less or make it smaller",
                    self.importing.join(" inside ")
                ));
            }
            return Err(format!("a worldgen graph holds at most {MAX_NODES} nodes"));
        }
        self.d.push(node);
        Ok(self.d.len() - 1)
    }

    fn seed_of(&self, v: &Value) -> u32 {
        match v.get("seed") {
            Some(Value::String(s)) => name_seed(self.seed, s),
            Some(Value::Number(n)) => name_seed(self.seed, &n.to_string()),
            _ => name_seed(self.seed, "default"),
        }
    }

    fn fbm(&self, v: &Value) -> Result<Fbm, String> {
        let scale = num(v, "scale", 64.0)?;
        let octaves = num(v, "octaves", 1.0)?;
        if scale <= 0.0 || !(1.0..=8.0).contains(&octaves) {
            return Err("noise needs a positive scale and 1 to 8 octaves".into());
        }
        Ok(Fbm {
            scale,
            octaves: octaves as u32,
            persistence: num(v, "persistence", 0.5)?,
            lacunarity: num(v, "lacunarity", 2.0)?,
            seed: self.seed_of(v),
        })
    }

    fn inputs(&mut self, v: &Value, want: usize) -> Result<Vec<Id>, String> {
        let list: Vec<Value> = match (v.get("inputs"), v.get("input")) {
            (Some(Value::Array(list)), _) => list.clone(),
            (_, Some(one)) if !one.is_null() => vec![one.clone()],
            _ => Vec::new(),
        };
        if want > 0 && list.len() != want {
            let kind = v["type"].as_str().unwrap_or("");
            return Err(format!("{kind} takes {want} input(s)"));
        }
        if want == 0 && list.is_empty() {
            let kind = v["type"].as_str().unwrap_or("");
            return Err(format!("{kind} needs inputs"));
        }
        list.iter().map(|i| self.density(i)).collect()
    }

    fn density(&mut self, v: &Value) -> Result<Id, String> {
        if let Some(n) = v.as_f64() {
            return self.push(D::Constant(n));
        }
        let kind = v["type"]
            .as_str()
            .ok_or("a density node is a number or an object with a type")?;
        let one = |b: &mut Self| b.inputs(v, 1).map(|i| i[0]);
        let node = match kind {
            "constant" => D::Constant(num(v, "value", 0.0)?),
            "x" => D::X,
            "y" => D::Y,
            "z" => D::Z,
            "base_height" => {
                let name = v["name"].as_str().unwrap_or("base");
                let base = *self
                    .constants
                    .get(name)
                    .ok_or_else(|| format!("no constant called {name}"))?;
                D::BaseHeight(base, v["distance"].as_bool().unwrap_or(true))
            }
            "noise2d" => D::Noise2(self.fbm(v)?),
            "noise3d" => D::Noise3(self.fbm(v)?),
            "cell2d" => D::Cell2 {
                scale: num(v, "scale", 64.0)?.max(1e-6),
                jitter: num(v, "jitter", 1.0)?.clamp(0.0, 1.0),
                seed: self.seed_of(v),
                value: v["returns"].as_str() == Some("value"),
            },
            "sum" => D::Sum(self.inputs(v, 0)?),
            "multiply" => D::Multiply(self.inputs(v, 0)?),
            "min" => D::Min(self.inputs(v, 0)?),
            "max" => D::Max(self.inputs(v, 0)?),
            "abs" => D::Abs(one(self)?),
            "pow" => D::Pow(one(self)?, num(v, "exponent", 2.0)?),
            "clamp" => D::Clamp(one(self)?, num(v, "min", -1.0)?, num(v, "max", 1.0)?),
            "normalize" => {
                let [a, b] = [num(v, "from_min", -1.0)?, num(v, "from_max", 1.0)?];
                if a == b {
                    return Err("normalize needs from_min and from_max to differ".into());
                }
                D::Normalize(
                    one(self)?,
                    [a, b, num(v, "to_min", 0.0)?, num(v, "to_max", 1.0)?],
                )
            }
            "curve" => {
                let points = v["points"]
                    .as_array()
                    .filter(|p| (2..=32).contains(&p.len()))
                    .ok_or("a curve has 2 to 32 points")?
                    .iter()
                    .map(|p| {
                        match (
                            p.get(0).and_then(Value::as_f64),
                            p.get(1).and_then(Value::as_f64),
                        ) {
                            (Some(i), Some(o)) => Ok((i, o)),
                            _ => Err("a curve point is [in, out]".to_string()),
                        }
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let mut points = points;
                points.sort_by(|a, b| a.0.total_cmp(&b.0));
                D::Curve(one(self)?, points)
            }
            "select" => {
                let i = self.inputs(v, 3)?;
                D::Select(i[0], i[1], i[2])
            }
            "less" | "greater" => {
                let i = self.inputs(v, 2)?;
                if kind == "less" {
                    D::Less(i[0], i[1])
                } else {
                    D::Greater(i[0], i[1])
                }
            }
            "mix" => {
                let i = self.inputs(v, 3)?;
                D::Mix(i[0], i[1], i[2])
            }
            "scale" => {
                let s = triple(v, "scale", 1.0)?;
                D::Scale(one(self)?, s)
            }
            "offset" => {
                let o = triple(v, "offset", 0.0)?;
                D::Offset(one(self)?, o)
            }
            "y_override" => D::YOverride(one(self)?, num(v, "value", 0.0)?),
            "warp" => {
                let f = self.fbm(v)?;
                D::Warp(one(self)?, f, num(v, "strength", 8.0)?)
            }
            "white_noise" => D::WhiteNoise(self.seed_of(v)),
            "distance" => D::Distance,
            "anchor" => D::Anchor(one(self)?, v["reversed"].as_bool().unwrap_or(false)),
            "positions_cell" => self.cell_node(v)?,
            "corridor" => D::Corridor(corridor::Corridor::read(v, &mut self.corridors)?),
            "import" => {
                let name = v["name"].as_str().unwrap_or("").to_string();
                if self.importing.contains(&name) {
                    return Err(format!("export {name} imports itself"));
                }
                let tree = self
                    .exports
                    .get(&name)
                    .cloned()
                    .ok_or_else(|| format!("no export called {name}"))?;
                // Each import is its own copy, so every node has one path.
                let before = self.d.len();
                self.importing.push(name.clone());
                let id = self.density(&tree);
                self.importing.pop();
                let use_ = self.fanout.entry(name).or_default();
                use_.imports += 1;
                use_.nodes += self.d.len() - before;
                return id;
            }
            other => return Err(format!("no density node called {other}")),
        };
        self.push(node)
    }

    fn block(&self, v: &Value) -> Result<Matter, String> {
        let name = v.as_str().ok_or("a material names a block")?;
        if name.eq_ignore_ascii_case("air") || name.eq_ignore_ascii_case("empty") {
            return Ok(0);
        }
        let id = (self.block)(name)?;
        self.used.borrow_mut().insert(name.to_string(), id);
        Ok(id)
    }

    fn material(&mut self, v: &Value) -> Result<usize, String> {
        let node = if v.is_string() {
            M::Constant(self.block(v)?)
        } else {
            let kind = v["type"]
                .as_str()
                .ok_or("a material is a block name or a typed provider")?;
            let sub = |b: &mut Self, key: &str| -> Result<Option<usize>, String> {
                match v.get(key) {
                    None | Some(Value::Null) => Ok(None),
                    Some(m) => b.material(m).map(Some),
                }
            };
            match kind {
                "constant" => M::Constant(self.block(&v["material"])?),
                "queue" => {
                    let list = v["queue"]
                        .as_array()
                        .ok_or("a queue lists providers")?
                        .clone();
                    M::Queue(
                        list.iter()
                            .map(|m| self.material(m))
                            .collect::<Result<_, _>>()?,
                    )
                }
                "solidity" => M::Solidity(sub(self, "solid")?, sub(self, "empty")?),
                "depth" => {
                    let mut layers = Vec::new();
                    for layer in v["layers"].as_array().ok_or("depth lists its layers")? {
                        let t = layer["thickness"]
                            .as_i64()
                            .filter(|t| (1..=256).contains(t));
                        let t = t.ok_or("a layer is 1 to 256 cells thick")? as i32;
                        layers.push((t, self.material(&layer["material"])?));
                    }
                    M::Depth {
                        layers,
                        min_space: num(v, "min_space", 0.0)? as i32,
                        ceiling: v["from"].as_str() == Some("ceiling"),
                    }
                }
                "range" => {
                    let d = self.density(&v["density"])?;
                    let mut ranges = Vec::new();
                    for r in v["ranges"].as_array().ok_or("range lists its ranges")? {
                        ranges.push((
                            num(r, "from", f64::MIN)?,
                            num(r, "to", f64::MAX)?,
                            self.material(&r["material"])?,
                        ));
                    }
                    M::Range(d, ranges)
                }
                "horizontal" => {
                    let base = match v["base"].as_str() {
                        None => 0.0,
                        Some(name) => *self
                            .constants
                            .get(name)
                            .ok_or_else(|| format!("no constant called {name}"))?,
                    };
                    let m = self.material(&v["material"])?;
                    M::Horizontal(
                        base + num(v, "bottom", f64::MIN)?,
                        base + num(v, "top", f64::MAX)?,
                        m,
                    )
                }
                "weighted" => {
                    let seed = self.seed_of(v);
                    let mut entries = Vec::new();
                    for e in v["entries"]
                        .as_array()
                        .ok_or("weighted lists its entries")?
                    {
                        entries.push((
                            num(e, "weight", 1.0)?.max(0.0),
                            self.material(&e["material"])?,
                        ));
                    }
                    M::Weighted(seed, entries)
                }
                other => return Err(format!("no material provider called {other}")),
            }
        };
        if self.m.len() >= MAX_NODES {
            return Err(format!(
                "a worldgen graph holds at most {MAX_NODES} providers"
            ));
        }
        self.m.push(node);
        Ok(self.m.len() - 1)
    }

    /// A prop and how far it reaches from its anchor.
    fn prop(&mut self, v: &Value) -> Result<(usize, i32), String> {
        let kind = v["type"].as_str().ok_or("a prop has a type")?;
        let (node, extent) = match kind {
            "cuboid" => {
                let (from, to) = (cells(v, "from")?, cells(v, "to")?);
                let lo = [0, 1, 2].map(|a| from[a].min(to[a]));
                let hi = [0, 1, 2].map(|a| from[a].max(to[a]));
                let reach = [lo[0], hi[0], lo[2], hi[2]]
                    .iter()
                    .map(|c| c.abs())
                    .max()
                    .unwrap();
                (P::Cuboid(lo, hi, self.block(&v["material"])?), reach)
            }
            "sphere" => {
                let r = num(v, "radius", 2.0)?;
                let offset = cells(v, "offset")?;
                let reach = r.ceil() as i32 + offset[0].abs().max(offset[2].abs());
                (P::Sphere(r, offset, self.block(&v["material"])?), reach)
            }
            "tree" => {
                let radius = num(v, "radius", 2.0)? as i32;
                (
                    P::Tree {
                        trunk: self.block(&v["trunk"])?,
                        leaves: self.block(&v["leaves"])?,
                        height: range(v, "height", (4, 6))?,
                        radius: radius.max(1),
                    },
                    radius.max(1),
                )
            }
            "column" => (
                P::Column(self.block(&v["material"])?, range(v, "height", (1, 3))?),
                0,
            ),
            "prefab" => {
                let pick = self.prefab(v, false)?;
                pick.check_prop()?;
                let (lo, hi) = pick.bounds();
                let reach = [lo[0], hi[0], lo[2], hi[2]].map(i32::abs);
                (P::Prefab(pick), reach.into_iter().max().unwrap_or(0))
            }
            "object" => {
                let object = survey::Object::read(v)?;
                let reach = object.radius.ceil() as i32;
                (P::Object(object), reach)
            }
            "weighted" => {
                let mut entries = Vec::new();
                let mut reach = 0;
                for e in v["entries"]
                    .as_array()
                    .ok_or("weighted lists its entries")?
                {
                    let (p, r) = self.prop(&e["prop"])?;
                    reach = reach.max(r);
                    entries.push((num(e, "weight", 1.0)?.max(0.0), p));
                }
                (P::Weighted(entries), reach)
            }
            other => return Err(format!("no prop called {other}")),
        };
        if extent > MAX_EXTENT {
            return Err(format!(
                "a prop reaches at most {MAX_EXTENT} cells from its anchor"
            ));
        }
        if self.p.len() >= MAX_NODES {
            return Err(format!("a worldgen graph holds at most {MAX_NODES} props"));
        }
        self.p.push(node);
        Ok((self.p.len() - 1, extent))
    }

    fn prop_rule(&mut self, v: &Value) -> Result<PropRule, String> {
        let pos = &v["positions"];
        let positions = match pos["type"].as_str().unwrap_or("grid") {
            kind @ ("grid" | "triangular") => {
                let spacing = num(pos, "spacing", 16.0)? as i32;
                if !(1..=4096).contains(&spacing) {
                    return Err("positions are 1 to 4096 cells apart".into());
                }
                Positions::Grid {
                    spacing,
                    jitter: num(pos, "jitter", 0.0)?.clamp(0.0, 1.0),
                    seed: self.seed_of(pos),
                    triangular: kind == "triangular",
                }
            }
            "list" if pos["points"][0].as_array().is_none_or(|p| p.len() != 3) => Positions::List(
                pos["points"]
                    .as_array()
                    .ok_or("a list names its points")?
                    .iter()
                    .map(|p| {
                        match (
                            p.get(0).and_then(Value::as_i64),
                            p.get(1).and_then(Value::as_i64),
                        ) {
                            (Some(x), Some(z)) => Ok([x as i32, z as i32]),
                            _ => Err("a point is [x, z]".to_string()),
                        }
                    })
                    .collect::<Result<_, _>>()?,
            ),
            _ => Positions::Tree(self.positions(pos)?),
        };
        let on = v["on"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|b| self.block(b))
            .collect::<Result<BTreeSet<_>, _>>()?;
        let gate = match v.get("where") {
            None | Some(Value::Null) => None,
            Some(d) => Some(self.density(d)?),
        };
        let id = match v.get("id") {
            None | Some(Value::Null) => None,
            Some(id) => {
                let id = id
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or("a prop rule's id is a word")?;
                if !self.prop_ids.insert(id.to_string()) {
                    return Err(format!(
                        "two prop rules have the id {id}: give each its own"
                    ));
                }
                Some(id.to_string())
            }
        };
        let (prop, extent) = self.prop(&v["prop"])?;
        Ok(PropRule {
            id,
            positions,
            chance: num(v, "chance", 1.0)?.clamp(0.0, 1.0),
            blend: match v.get("blend") {
                None | Some(Value::Null) => false,
                Some(b) => b.as_bool().ok_or("blend is true or false")?,
            },
            on,
            gate,
            prop,
            extent,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn blocks(name: &str) -> Result<Matter, String> {
        match name {
            "stone" => Ok(1),
            "dirt" => Ok(2),
            "grass" => Ok(3),
            "sand" => Ok(4),
            "wood" => Ok(5),
            "leaves" => Ok(6),
            "snow" => Ok(7),
            "moss" => Ok(8),
            "basalt" => Ok(9),
            "water" => Ok(20),
            other => Err(format!("no block called {other}")),
        }
    }

    pub(super) const PLAINS: &str = r#"{
      "constants": {"base": 20, "water": 18},
      "exports": {"hills": {"type": "noise2d", "scale": 40, "octaves": 3, "seed": "hills"}},
      "biome_map": {"type": "noise2d", "scale": 200, "seed": "biomes"},
      "default_biome": "plains",
      "transition": 6,
      "biomes": [
        {"name": "plains", "min": -2, "max": 0.1,
         "terrain": {"type": "sum", "inputs": [
            {"type": "multiply", "inputs": [{"type": "import", "name": "hills"}, 4]},
            {"type": "curve", "points": [[-10, 10], [10, -10]],
             "input": {"type": "base_height", "name": "base"}}]},
         "materials": {"type": "solidity",
            "solid": {"type": "queue", "queue": [
               {"type": "depth", "layers": [{"thickness": 1, "material": "grass"}, {"thickness": 3, "material": "dirt"}]},
               "stone"]},
            "empty": {"type": "horizontal", "base": "water", "bottom": 0, "top": 1, "material": "water"}},
         "props": [{"positions": {"type": "triangular", "spacing": 9, "jitter": 0.6, "seed": "trees"},
                    "on": ["grass"], "chance": 0.8,
                    "prop": {"type": "tree", "trunk": "wood", "leaves": "leaves", "height": [4, 5], "radius": 2}}]},
        {"name": "desert", "min": 0.1, "max": 2,
         "terrain": {"type": "curve", "points": [[-10, 10], [10, -10]],
             "input": {"type": "base_height", "name": "base"}},
         "materials": {"type": "solidity", "solid": "sand"}}
      ]
    }"#;

    #[test]
    fn a_graph_layers_its_terrain_and_grows_props_on_grass() {
        let g = parse(PLAINS, 42, &blocks).unwrap();
        let mut grass = 0;
        let mut trees = 0;
        for x in 0..64 {
            for z in 0..64 {
                let col = g.column(1, x, z, 48);
                let top = g.surface(1, x, z, 48);
                assert!((10..30).contains(&top), "{top}");
                assert_eq!(col[0], if g.biome_at(x, z) == "plains" { 1 } else { 4 });
                if col[top as usize] == 3 {
                    grass += 1;
                    assert_eq!(col[top as usize - 1], 2, "dirt under grass");
                }
                trees += usize::from(col.contains(&5));
            }
        }
        assert!(grass > 100, "{grass}");
        assert!(trees > 5, "{trees}");
    }

    #[test]
    fn columns_are_the_same_whatever_order_they_are_asked_in() {
        let a = parse(PLAINS, 7, &blocks).unwrap();
        let b = parse(PLAINS, 7, &blocks).unwrap();
        let mut first = Vec::new();
        for x in 0..24 {
            for z in 0..24 {
                first.push(a.column(3, x, z, 40));
            }
        }
        let mut n = first.len();
        for x in (0..24).rev() {
            for z in (0..24).rev() {
                n -= 1;
                assert_eq!(*b.column(3, x, z, 40), *first[n]);
            }
        }
    }

    #[test]
    fn biomes_split_the_map_and_water_fills_low_ground() {
        let g = parse(
            r#"{"constants": {"base": 10, "sea": 12},
                "biome_map": {"type": "x"}, "transition": 0,
                "biomes": [
                  {"name": "low", "max": 16, "terrain": {"type": "curve", "points": [[0, 1], [1, -1]],
                     "input": {"type": "base_height", "name": "base"}},
                   "materials": {"type": "solidity", "solid": "stone",
                     "empty": {"type": "horizontal", "top": 12, "material": "water"}}},
                  {"name": "high", "min": 16, "terrain": {"type": "less", "inputs": [{"type": "y"}, 14]},
                   "materials": {"type": "solidity", "solid": "dirt"}}]}"#,
            1,
            &blocks,
        )
        .unwrap();
        assert_eq!(g.biome_at(3, 0), "low");
        assert_eq!(g.biome_at(20, 0), "high");
        let low = g.column(1, 3, 0, 20);
        assert_eq!(low[10], 1);
        assert_eq!(low[11], 20, "water up to the sea");
        assert_eq!(low[12], 0);
        let high = g.column(1, 20, 0, 20);
        assert_eq!(high[13], 2);
        assert_eq!(high[14], 0);
    }

    #[test]
    fn bad_graphs_say_what_is_wrong() {
        let bad = |text: &str| parse(text, 1, &blocks).err().unwrap();
        assert!(bad("{}").contains("biomes"));
        assert!(
            bad(r#"{"biomes":[{"name":"a","terrain":{"type":"wobble"},"materials":"stone"}]}"#)
                .contains("wobble")
        );
        assert!(bad(r#"{"biomes":[{"name":"a","terrain":1,"materials":"mud"}]}"#).contains("mud"));
        assert!(bad(r#"{"exports":{"a":{"type":"import","name":"a"}},"biomes":[{"name":"a","terrain":{"type":"import","name":"a"},"materials":"stone"}]}"#).contains("itself"));
        assert!(bad(r#"{"biomes":[{"name":"a","terrain":1,"materials":"stone","props":[{"prop":{"type":"sphere","radius":30,"material":"stone"}}]}]}"#).contains("reaches"));
        assert!(bad(r#"{"version":3,"biomes":[]}"#).contains("newer"));
        assert!(
            bad(r#"{"climate":{"temperature":0,"moisture":0},"biomes":[{"name":"a","terrain":1,"materials":"stone"}]}"#)
                .contains("set version to 2")
        );
        assert!(
            bad(r#"{"biomes":[{"name":"a","temperature":[0,1],"terrain":1,"materials":"stone"}]}"#)
                .contains("set version to 2")
        );
        assert!(
            bad(r#"{"version":2,"biomes":[{"name":"a","terrain":1,"materials":"stone"}]}"#)
                .contains("needs a climate")
        );
        assert!(
            bad(r#"{"version":2,"climate":{"temperature":0},"biomes":[{"name":"a","terrain":1,"materials":"stone"}]}"#)
                .contains("climate needs moisture")
        );
        assert!(
            bad(r#"{"version":2,"climate":{"temperature":0,"moisture":0},"biome_map":0,"biomes":[{"name":"a","terrain":1,"materials":"stone"}]}"#)
                .contains("drop biome_map")
        );
        assert!(
            bad(r#"{"version":2,"climate":{"temperature":0,"moisture":0},"biomes":[{"name":"a","max":1,"terrain":1,"materials":"stone"}]}"#)
                .contains("no max")
        );
        assert!(
            bad(r#"{"version":2,"climate":{"temperature":0,"moisture":0},"biomes":[{"name":"a","moisture":[1,0],"terrain":1,"materials":"stone"}]}"#)
                .contains("low at most high")
        );
        assert!(
            bad(r#"{"version":2,"climate":{"temperature":0,"moisture":0},"biomes":[{"name":"a","terrain":1,"materials":"stone"},{"name":"a","terrain":1,"materials":"dirt"}]}"#)
                .contains("two biomes are named a")
        );
    }

    /// Temperature runs with x and moisture with z, in blocks.
    fn chart(biomes: &str, transition: i32) -> Graph {
        let text = format!(
            r#"{{"version": 2, "transition": {transition},
                "climate": {{"temperature": {{"type": "x"}}, "moisture": {{"type": "z"}}}},
                "biomes": [{biomes}]}}"#
        );
        parse(&text, 1, &blocks).unwrap()
    }

    const DRY: &str = r#"{"name": "dry", "temperature": [0, 100], "moisture": [-100, 30],
        "terrain": {"type": "less", "inputs": [{"type": "y"}, 10]},
        "materials": {"type": "solidity", "solid": "sand"}}"#;
    const WET: &str = r#"{"name": "wet", "temperature": [0, 100], "moisture": [70, 200],
        "terrain": {"type": "less", "inputs": [{"type": "y"}, 10]},
        "materials": {"type": "solidity", "solid": "grass"}}"#;

    #[test]
    fn the_nearest_climate_rectangle_wins() {
        let g = chart(&format!("{DRY}, {WET}"), 0);
        assert_eq!(g.biome_at(50, 0), "dry", "inside dry");
        assert_eq!(g.biome_at(50, 100), "wet", "inside wet");
        // In the gap dry is 15 away and wet 25.
        assert_eq!(g.biome_at(50, 45), "dry");
        assert_eq!(g.biome_at(50, 55), "wet");
        // Past a corner both axes count.
        assert_eq!(g.biome_at(120, 50), "dry", "an exact tie goes to the name");
        assert_eq!(g.biome_at(102, 51), "wet");
        assert_eq!(g.biome_at(102, 49), "dry");
        // Squared, not plain, distance: 10 and 10 off (200) beats 0 and 18 off (324).
        let near = r#"{"name": "near", "temperature": [20, 100], "moisture": [-100, 30],
            "terrain": 1, "materials": "stone"}"#;
        let far = r#"{"name": "far", "temperature": [0, 100], "moisture": [58, 200],
            "terrain": 1, "materials": "stone"}"#;
        assert_eq!(chart(&format!("{near}, {far}"), 0).biome_at(10, 40), "near");
        // Materials follow the picked biome.
        assert_eq!(g.column(1, 50, 0, 12)[0], 4);
        assert_eq!(g.column(1, 50, 100, 12)[0], 3);
    }

    #[test]
    fn ties_go_to_priority_then_name_never_list_order() {
        // Moisture 50 is 20 from both rectangles.
        assert_eq!(chart(&format!("{DRY}, {WET}"), 0).biome_at(50, 50), "dry");
        assert_eq!(chart(&format!("{WET}, {DRY}"), 0).biome_at(50, 50), "dry");
        let wet = WET.replace(r#""name": "wet","#, r#""name": "wet", "priority": 2,"#);
        assert_eq!(chart(&format!("{DRY}, {wet}"), 0).biome_at(50, 50), "wet");
        assert_eq!(chart(&format!("{wet}, {DRY}"), 0).biome_at(50, 50), "wet");
        // Priority only breaks ties: off the tie the nearer rectangle still wins.
        assert_eq!(chart(&format!("{wet}, {DRY}"), 0).biome_at(50, 45), "dry");
    }

    #[test]
    fn a_lone_rectangle_wins_the_gap_around_it() {
        let oasis = r#"{"name": "oasis", "temperature": [40, 60], "moisture": [40, 60],
            "terrain": 1, "materials": "water"}"#;
        let g = chart(&format!("{DRY}, {WET}, {oasis}"), 0);
        assert_eq!(g.biome_at(50, 50), "oasis");
        assert_eq!(g.biome_at(50, 36), "oasis", "4 from the oasis, 6 from dry");
        assert_eq!(g.biome_at(50, 34), "dry");
        // A biome with no ranges prefers everywhere, so it always scores 0.
        let any = r#"{"name": "any", "terrain": 1, "materials": "stone"}"#;
        assert_eq!(chart(&format!("{DRY}, {any}"), 0).biome_at(50, 0), "any");
    }

    #[test]
    fn chart_biomes_blend_terrain_across_the_border() {
        // Surface at `top`: solid below it, sloping so heights can blend.
        let slope = |name: &str, moisture: &str, top: i32| {
            format!(
                r#"{{"name": "{name}", "temperature": [0, 100], "moisture": {moisture},
                  "terrain": {{"type": "sum", "inputs": [{top}.5,
                    {{"type": "multiply", "inputs": [{{"type": "y"}}, -1]}}]}},
                  "materials": {{"type": "solidity", "solid": "stone"}}}}"#
            )
        };
        let g = chart(
            &format!(
                "{}, {}",
                slope("low", "[-100, 30]", 9),
                slope("high", "[70, 200]", 29)
            ),
            8,
        );
        let (_, at_border) = g.biome_weights(0, 50, 50);
        assert_eq!(at_border.len(), 2, "both sides of the border blend");
        let (_, deep) = g.biome_weights(0, 50, 0);
        assert_eq!(deep.len(), 1);
        let top = |z: i32| {
            let c = g.column(1, 50, z, 40);
            c.iter().rposition(|&b| b != 0).unwrap()
        };
        assert_eq!(top(0), 9);
        assert_eq!(top(100), 29);
        assert!(
            top(46) < top(50) && top(50) < top(54),
            "a slope, not a cliff"
        );
        assert!(top(46) > 9 && top(54) < 29);
    }
}

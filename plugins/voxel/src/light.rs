//! Block and sky light, 0 to 15, flood-filled around a region so its faces
//! can be shaded. Light loses one level a cell, so a margin of 16 cells is
//! all a region's faces can see: the result is exact, not an estimate.

use crate::grid::{Block, Grid, SECTION, Shape};
use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

mod sky;
#[cfg(test)]
mod trials;

#[derive(Default)]
pub(crate) struct Timings {
    pub fields: usize,
    pub proof: f64,
    pub gather: f64,
    pub init: f64,
    pub seed: f64,
    pub sky: f64,
    pub block: f64,
    pub queue: usize,
    #[cfg(test)]
    pub all_direct: bool,
}

fn lap(clock: &mut Option<Instant>) -> f64 {
    clock.as_mut().map_or(0., |at| {
        let now = Instant::now();
        let elapsed = now.duration_since(*at).as_secs_f64() * 1000.;
        *at = now;
        elapsed
    })
}

pub const MAX: u8 = 15;
/// Cells around a region that can still light the cells beside its faces.
const MARGIN: i32 = MAX as i32 + 1;

/// How each block treats light: what it gives off and whether it lets light
/// through (cutout and translucent blocks do).
///
/// Kept as tables indexed by block id: a light field asks once per cell.
#[derive(Clone, Debug, Default)]
pub struct LightRules {
    emit: Vec<u8>,
    clear: Vec<bool>,
}

impl LightRules {
    pub fn new(registry: &crate::registry::Registry, palette: &crate::palette::Palette) -> Self {
        let mut rules = LightRules::default();
        for id in 1..=palette.len() {
            let def = registry.get(id);
            let glows = palette.get(id).is_some_and(|m| m.emission > 0.0);
            let level = def
                .and_then(|d| d.light)
                .unwrap_or(if glows { MAX } else { 0 });
            if level > 0 {
                rules.set_emit(id, level);
            }
            if def.is_some_and(|d| d.layer != crate::registry::Layer::Opaque) {
                rules.set_clear(id);
            }
        }
        for def in registry.ids().into_iter().filter_map(|id| registry.get(id)) {
            if let Some(level) = def.light.filter(|l| *l > 0) {
                rules.set_emit(def.id, level);
            }
            if def.layer != crate::registry::Layer::Opaque {
                rules.set_clear(def.id);
            }
        }
        rules
    }

    fn set_emit(&mut self, id: Block, level: u8) {
        let i = id as usize;
        if self.emit.len() <= i {
            self.emit.resize(i + 1, 0);
        }
        self.emit[i] = level;
    }

    fn set_clear(&mut self, id: Block) {
        let i = id as usize;
        if self.clear.len() <= i {
            self.clear.resize(i + 1, false);
        }
        self.clear[i] = true;
    }

    fn emit_of(&self, id: Block) -> Option<u8> {
        self.emit.get(id as usize).copied().filter(|l| *l > 0)
    }

    /// Whether a block lets light (and the faces behind it) be seen.
    pub fn is_clear(&self, id: Block) -> bool {
        id == 0 || self.clear.get(id as usize).copied().unwrap_or(false)
    }

    /// Whether swapping one block for the other leaves every light level alone.
    pub fn same_light(&self, a: Block, b: Block) -> bool {
        self.is_clear(a) == self.is_clear(b) && self.emit_of(a) == self.emit_of(b)
    }

    /// The block light a cell gives off: its block's, or the brightest part
    /// set into it, such as a lamp in a carved wall.
    fn emits(&self, grid: &Grid, cell: [i32; 3], id: Block) -> Option<u8> {
        let own = self.emit_of(id);
        if !grid.has_contents() {
            return own;
        }
        let Some(contents) = grid.contents(cell) else {
            return own;
        };
        contents
            .parts
            .iter()
            .filter_map(|part| self.emit_of(part.block))
            .chain(own)
            .max()
    }

    fn blocks(&self, grid: &Grid, cell: [i32; 3], id: Block) -> bool {
        !self.is_clear(id) && grid.shape_of(cell, id) == Shape::Cube
    }
}

/// Cells a column may read one at a time above a light field before it
/// counts as shaded: a graph whose bounds prove nothing up there is taken as
/// roofed, never as open sky it has not seen.
const SKY_READS: i32 = 2048;
/// Columns proven together before each is asked alone.
const SKY_BLOCK: i32 = 8;

/// Whether open sky reaches the top of a field, column by column.
///
/// In a graph world a column is open only when every cell above the field
/// is proven air, by the graph's bounds or by reading the cells themselves;
/// pages the bounds clear are never generated. Other worlds scan down from
/// their known height.
struct Sky {
    from: i32,
    lo: [i32; 3],
    /// Where each block of columns stops being proven air, for graph worlds.
    blocks: Option<Vec<i32>>,
    across: i32,
}

impl Sky {
    fn new(grid: &Grid, lo: [i32; 3], dims: [i32; 3], from: i32) -> Sky {
        let hi = [lo[0] + dims[0] - 1, lo[2] + dims[2] - 1];
        let across = (dims[0] + SKY_BLOCK - 1) / SKY_BLOCK;
        let blocks = grid.graph_air_until([lo[0], lo[2]], hi, from).map(|whole| {
            let top = grid.max()[1] - 1;
            let down = (dims[2] + SKY_BLOCK - 1) / SKY_BLOCK;
            (0..down)
                .flat_map(|bz| (0..across).map(move |bx| (bx, bz)))
                .map(|(bx, bz)| {
                    if whole > top {
                        return whole;
                    }
                    let a = [lo[0] + bx * SKY_BLOCK, lo[2] + bz * SKY_BLOCK];
                    let b = [
                        (a[0] + SKY_BLOCK - 1).min(hi[0]),
                        (a[1] + SKY_BLOCK - 1).min(hi[1]),
                    ];
                    grid.graph_air_until(a, b, whole).unwrap_or(whole)
                })
                .collect()
        });
        Sky {
            from,
            lo,
            blocks,
            across,
        }
    }

    fn open(&self, grid: &Grid, rules: &LightRules, x: i32, z: i32) -> bool {
        let Some(blocks) = &self.blocks else {
            return grid.height_at(x, z).is_none_or(|top| {
                !(self.from..=top).any(|y| {
                    let cell = [x, y, z];
                    rules.blocks(grid, cell, grid.get(cell))
                })
            });
        };
        let top = grid.max()[1] - 1;
        let (bx, bz) = ((x - self.lo[0]) / SKY_BLOCK, (z - self.lo[2]) / SKY_BLOCK);
        let mut y = blocks[(bz * self.across + bx) as usize];
        let mut read = 0;
        while y <= top {
            // Read the rest of this page, then ask the bounds again.
            let end = ((y.div_euclid(SECTION) + 1) * SECTION - 1).min(top);
            for y in y..=end {
                let cell = [x, y, z];
                if rules.blocks(grid, cell, grid.get(cell)) {
                    return false;
                }
            }
            read += end - y + 1;
            if read >= SKY_READS {
                return false;
            }
            y = grid
                .graph_air_until([x, z], [x, z], end + 1)
                .unwrap_or(end + 1);
        }
        true
    }
}

/// Sky and block light over a region and its margin.
#[derive(Debug)]
pub struct LightField {
    lo: [i32; 3],
    dims: [i32; 3],
    sky: Vec<u8>,
    block: Vec<u8>,
}

impl LightField {
    #[cfg(test)]
    pub fn compute(grid: &Grid, rules: &LightRules, base: [i32; 3], extent: [i32; 3]) -> Self {
        Self::profiled(grid, rules, base, extent, None)
    }

    pub fn profiled(
        grid: &Grid,
        rules: &LightRules,
        base: [i32; 3],
        extent: [i32; 3],
        timings: Option<&mut Timings>,
    ) -> Self {
        #[cfg(test)]
        if timings.as_ref().is_some_and(|t| t.all_direct) {
            return Self::calculate::<false>(grid, rules, base, extent, timings);
        }
        Self::calculate::<true>(grid, rules, base, extent, timings)
    }

    fn calculate<const EDGES: bool>(
        grid: &Grid,
        rules: &LightRules,
        base: [i32; 3],
        extent: [i32; 3],
        timings: Option<&mut Timings>,
    ) -> Self {
        let mut clock = timings.as_ref().map(|_| Instant::now());
        let lo = base.map(|b| b - MARGIN);
        let dims = extent.map(|e| e + 2 * MARGIN);
        let total = (dims[0] * dims[1] * dims[2]) as usize;
        let mut field = LightField {
            lo,
            dims,
            sky: vec![0; total],
            block: vec![0; total],
        };
        let mut solid = vec![false; total];
        let mut queue = VecDeque::new();
        let top_y = lo[1] + dims[1] - 1;
        let sky = Sky::new(grid, lo, dims, top_y + 1);
        let proof = lap(&mut clock);
        // One read of the whole box: cell by cell, unloaded neighbours
        // would be generated again for every cell.
        let ids = grid.gather(lo, dims);
        let gather = lap(&mut clock);
        let mut columns = EDGES.then(|| sky::Columns::new(dims));
        for z in 0..dims[2] {
            for x in 0..dims[0] {
                let (wx, wz) = (lo[0] + x, lo[2] + z);
                // Shade the field's top when anything opaque stands above it.
                let mut lit = sky.open(grid, rules, wx, wz);
                let mut bottom = if lit { 0 } else { dims[1] };
                for y in (0..dims[1]).rev() {
                    let cell = [wx, lo[1] + y, wz];
                    let i = field.index([x, y, z]);
                    let id = ids[i];
                    if rules.blocks(grid, cell, id) {
                        solid[i] = true;
                        if lit {
                            bottom = y + 1;
                        }
                        lit = false;
                    } else if lit {
                        field.sky[i] = MAX;
                        if !EDGES {
                            queue.push_back(i);
                        }
                    }
                    if let Some(level) = rules.emits(grid, cell, id) {
                        field.block[i] = level;
                    }
                }
                if let Some(columns) = &mut columns {
                    columns.set(x, z, bottom);
                }
            }
        }
        let init = lap(&mut clock);
        if let Some(columns) = columns {
            columns.seed(&mut field, &solid, &mut queue);
        }
        let count = queue.len();
        let seed = lap(&mut clock);
        field.spread(&solid, queue, true);
        let sky = lap(&mut clock);
        let emitters = (0..total).filter(|&i| field.block[i] > 0).collect();
        field.spread(&solid, emitters, false);
        if let Some(t) = timings {
            t.fields += 1;
            t.proof += proof;
            t.gather += gather;
            t.init += init;
            t.queue += count;
            t.seed += seed;
            t.sky += sky;
            t.block += lap(&mut clock);
        }
        field
    }

    fn index(&self, at: [i32; 3]) -> usize {
        ((at[2] * self.dims[1] + at[1]) * self.dims[0] + at[0]) as usize
    }

    fn spread(&mut self, solid: &[bool], mut queue: VecDeque<usize>, sky: bool) {
        let [dx, dy, _] = self.dims;
        let (sx, sy) = (1usize, dx as usize);
        let sz = (dx * dy) as usize;
        while let Some(i) = queue.pop_front() {
            let levels = if sky { &mut self.sky } else { &mut self.block };
            let level = levels[i];
            if level <= 1 {
                continue;
            }
            let x = i % sy;
            let y = (i / sy) % dy as usize;
            let z = i / sz;
            let mut visit = |j: usize, levels: &mut Vec<u8>| {
                if !solid[j] && levels[j] < level - 1 {
                    levels[j] = level - 1;
                    queue.push_back(j);
                }
            };
            let levels = if sky { &mut self.sky } else { &mut self.block };
            if x > 0 {
                visit(i - sx, levels);
            }
            if x + 1 < dx as usize {
                visit(i + sx, levels);
            }
            if y > 0 {
                visit(i - sy, levels);
            }
            if y + 1 < dy as usize {
                visit(i + sy, levels);
            }
            if z > 0 {
                visit(i - sz, levels);
            }
            if z + 1 < self.dims[2] as usize {
                visit(i + sz, levels);
            }
        }
    }

    /// A cell's sky light scaled by the time of day, and its block light.
    pub fn parts(&self, cell: [i32; 3], daylight: f32) -> (f32, u8) {
        let at = [0, 1, 2].map(|a| cell[a] - self.lo[a]);
        if (0..3).any(|a| at[a] < 0 || at[a] >= self.dims[a]) {
            return (f32::from(MAX) * daylight, 0);
        }
        let i = self.index(at);
        (
            f32::from(self.sky[i]) * daylight.clamp(0.0, 1.0),
            self.block[i],
        )
    }

    /// The light at a cell: its block light or its sky light dimmed by the
    /// time of day, whichever is brighter. Outside the field is open sky.
    pub fn level(&self, cell: [i32; 3], daylight: f32) -> u8 {
        let at = [0, 1, 2].map(|a| cell[a] - self.lo[a]);
        if (0..3).any(|a| at[a] < 0 || at[a] >= self.dims[a]) {
            return (f32::from(MAX) * daylight).round() as u8;
        }
        let i = self.index(at);
        let sky = (f32::from(self.sky[i]) * daylight.clamp(0.0, 1.0)).round() as u8;
        sky.max(self.block[i])
    }
}

/// How far a sun ray looks for tinting blocks, in cells.
pub const SUN_REACH: f32 = 64.0;

/// Colored sunlight for presentation only (study 035): each clear cell's sun
/// ray, filtered by the see-through blocks it crosses, blended by how much
/// of the cell's light is sky. Light levels and gameplay never read it.
#[derive(Debug)]
pub struct SunTint {
    lo: [i32; 3],
    dims: [i32; 3],
    index: Vec<u8>,
    /// Color multipliers by index; 0 is white.
    pub tints: Vec<[f32; 3]>,
}

impl SunTint {
    /// Tints for a region and a one-cell halo, where its faces sample.
    /// `sun` points from the sun toward the ground.
    #[allow(clippy::too_many_arguments)]
    pub fn compute(
        grid: &Grid,
        rules: &LightRules,
        filters: &BTreeMap<Block, [f32; 3]>,
        field: &LightField,
        daylight: f32,
        sun: [f32; 3],
        base: [i32; 3],
        extent: [i32; 3],
    ) -> Self {
        let lo = base.map(|b| b - 1);
        let dims = extent.map(|e| e + 2);
        let mut tint = SunTint {
            lo,
            dims,
            index: vec![0; (dims[0] * dims[1] * dims[2]) as usize],
            tints: vec![[1.0; 3]],
        };
        let len = sun.iter().map(|c| c * c).sum::<f32>().sqrt();
        if filters.is_empty() || daylight <= 0.0 || !len.is_finite() || len <= 1e-6 || sun[1] >= 0.0
        {
            return tint;
        }
        let toward = sun.map(|c| -c / len);
        let mut known: BTreeMap<[u8; 3], u8> = BTreeMap::new();
        for z in 0..dims[2] {
            for y in 0..dims[1] {
                for x in 0..dims[0] {
                    let cell = [lo[0] + x, lo[1] + y, lo[2] + z];
                    if !rules.is_clear(grid.get(cell)) {
                        continue;
                    }
                    // Only cells beside a block show on a face.
                    let beside = [
                        [1, 0, 0],
                        [-1, 0, 0],
                        [0, 1, 0],
                        [0, -1, 0],
                        [0, 0, 1],
                        [0, 0, -1],
                    ]
                    .iter()
                    .any(|d| {
                        !rules.is_clear(grid.get([cell[0] + d[0], cell[1] + d[1], cell[2] + d[2]]))
                    });
                    if !beside {
                        continue;
                    }
                    let (sky, block) = field.parts(cell, daylight);
                    if sky <= 0.0 {
                        continue;
                    }
                    let Some(filter) = march(grid, rules, filters, cell, toward) else {
                        continue;
                    };
                    let w = sky / (sky + f32::from(block));
                    let m = filter.map(|f| 1.0 - w + w * f);
                    let key = m.map(|c| (c.clamp(0.0, 1.0) * 31.0).round() as u8);
                    if key == [31; 3] {
                        continue;
                    }
                    // Past 255 tints the rest draw untinted.
                    let at = match known.get(&key) {
                        Some(&at) => at,
                        None if tint.tints.len() < 256 => {
                            let at = tint.tints.len() as u8;
                            tint.tints.push(key.map(|k| f32::from(k) / 31.0));
                            known.insert(key, at);
                            at
                        }
                        None => continue,
                    };
                    let i = ((z * dims[1] + y) * dims[0] + x) as usize;
                    tint.index[i] = at;
                }
            }
        }
        tint
    }

    /// The tint index of the cell a face looks into; 0 outside.
    pub fn at(&self, cell: [i32; 3]) -> u8 {
        let at = [0, 1, 2].map(|a| cell[a] - self.lo[a]);
        if (0..3).any(|a| at[a] < 0 || at[a] >= self.dims[a]) {
            return 0;
        }
        self.index[((at[2] * self.dims[1] + at[1]) * self.dims[0] + at[0]) as usize]
    }
}

/// The product of the filters a ray from `cell` toward the sun crosses,
/// stopping at an opaque block or the reach; `None` when it crosses none.
fn march(
    grid: &Grid,
    rules: &LightRules,
    filters: &BTreeMap<Block, [f32; 3]>,
    cell: [i32; 3],
    dir: [f32; 3],
) -> Option<[f32; 3]> {
    let mut at = cell;
    let step = dir.map(|d| if d > 0.0 { 1 } else { -1 });
    let delta = dir.map(|d| {
        if d == 0.0 {
            f32::INFINITY
        } else {
            1.0 / d.abs()
        }
    });
    let mut next = delta.map(|d| d * 0.5);
    let mut product = None::<[f32; 3]>;
    loop {
        let a = (0..3).min_by(|&i, &j| next[i].total_cmp(&next[j])).unwrap();
        if next[a] > SUN_REACH {
            return product;
        }
        at[a] += step[a];
        next[a] += delta[a];
        let id = grid.get(at);
        if let Some(f) = filters.get(&id) {
            let p = product.unwrap_or([1.0; 3]);
            product = Some([0, 1, 2].map(|c| p[c] * f[c]));
        } else if !rules.is_clear(id) {
            return product;
        }
    }
}

/// What a light level does to a surface's color: full at 15, a fifth less
/// each level below, never quite black.
pub fn brightness(level: u8) -> f32 {
    if level >= MAX {
        1.0
    } else {
        0.03 + 0.97 * 0.8f32.powi(i32::from(MAX - level))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules_with_lamp(lamp: Block) -> LightRules {
        let mut rules = LightRules::default();
        rules.set_emit(lamp, 14);
        rules
    }

    #[test]
    fn sky_fills_the_open_and_stops_under_a_roof() {
        let mut grid = Grid::new([32, 32, 32]);
        for x in 0..32 {
            for z in 0..32 {
                grid.set([x, 10, z], 1);
            }
        }
        let field = LightField::compute(&grid, &LightRules::default(), [0, 0, 0], [32, 32, 32]);
        assert_eq!(field.level([5, 20, 5], 1.0), 15);
        // A sealed roof over the whole world: dark below, unless the edge
        // of the world lets the sky in from the side.
        assert_eq!(field.level([16, 5, 16], 1.0), 0);
        assert!(field.level([0, 5, 0], 1.0) > 0);
        // Night dims the sky but not block light.
        assert_eq!(field.level([5, 20, 5], 0.2), 3);
    }

    #[test]
    fn a_lamp_lights_one_level_less_a_cell_and_walls_stop_it() {
        let mut grid = Grid::new([32, 32, 32]);
        // A closed box from y 1 to 9 with a lamp inside.
        for x in 0..32 {
            for z in 0..32 {
                grid.set([x, 10, z], 1);
            }
        }
        grid.set([16, 5, 16], 2);
        grid.set([20, 5, 16], 1);
        let rules = rules_with_lamp(2);
        let field = LightField::compute(&grid, &rules, [0, 0, 0], [32, 32, 32]);
        assert_eq!(field.level([16, 5, 16], 0.0), 14);
        assert_eq!(field.level([17, 5, 16], 0.0), 13);
        assert_eq!(field.level([19, 5, 16], 0.0), 11);
        // Around the stone, not through it.
        assert_eq!(field.level([21, 5, 16], 0.0), 7);
        // A see-through block lets it pass.
        let mut clear = rules.clone();
        clear.set_clear(1);
        let field = LightField::compute(&grid, &clear, [0, 0, 0], [32, 32, 32]);
        assert_eq!(field.level([21, 5, 16], 0.0), 9);
    }

    /// Land from 26 to 59 and a wide island from 400 to 407 over x and z
    /// -40 to 40.
    const ISLAND: &str = r#"{
      "version": 2,
      "domains": [
        {"name": "ground", "priority": 0, "transition": 0,
         "climate": {"temperature": 0, "moisture": 0},
         "biomes": [{"name": "meadow",
           "terrain": {"type": "multiply", "inputs": [
             {"type": "less", "inputs": [{"type": "y"}, 60]},
             {"type": "greater", "inputs": [{"type": "y"}, 25]}]},
           "materials": {"type": "solidity", "solid": "stone"},
           "props": [{"positions": {"type": "grid", "spacing": 7}, "chance": 1,
                      "prop": {"type": "column", "material": "stone", "height": 3}}]}]},
        {"name": "island", "priority": 1, "transition": 0,
         "climate": {"temperature": 0, "moisture": 0},
         "biomes": [{"name": "rock",
           "terrain": {"type": "multiply", "inputs": [
             {"type": "greater", "inputs": [{"type": "y"}, 399]},
             {"type": "less", "inputs": [{"type": "y"}, 408]},
             {"type": "less", "inputs": [{"type": "abs", "input": {"type": "x"}}, 41]},
             {"type": "less", "inputs": [{"type": "abs", "input": {"type": "z"}}, 41]}]},
           "materials": {"type": "solidity", "solid": "stone"}}]}
      ]
    }"#;

    pub(super) fn island_world() -> Grid {
        let graph = crate::graphgen::parse(ISLAND, 5, &|_| Ok(1)).expect("the island graph parses");
        let mut grid = Grid::with_bounds([-2048, -8192, -2048], [4096, 16384, 4096]);
        grid.stream("graph", 5);
        grid.set_graph(std::sync::Arc::new(graph));
        grid
    }

    #[test]
    fn graph_sky_is_proven_open_or_shaded_without_the_pages_between() {
        let mut grid = island_world();
        let rules = LightRules::default();
        // A field over the land, far from the island: open sky, proven
        // without generating a single page above the field.
        let open = LightField::compute(&grid, &rules, [492, 100, 492], [16, 16, 16]);
        assert_eq!(open.level([500, 110, 500], 1.0), MAX);
        assert!(
            grid.cached_graph_pages()
                .iter()
                .all(|p| p[1] <= 131 / SECTION),
            "nothing above the field is generated"
        );
        // Under the middle of the island, 270 cells below it, the sky is
        // shaded. The pages between the field and the island are never made.
        let under = LightField::compute(&grid, &rules, [-8, 100, -8], [16, 16, 16]);
        assert_eq!(under.level([0, 110, 0], 1.0), 0);
        let pages = grid.cached_graph_pages();
        assert!(
            pages
                .iter()
                .all(|p| p[1] <= 131 / SECTION || p[1] == 400 / SECTION),
            "only the field's pages and the island's are made: {pages:?}"
        );
        // An edited roof 3000 cells up shades its column too; light from the
        // open columns beside it still reaches in one level down.
        grid.set([500, 3000, 500], 1);
        let roofed = LightField::compute(&grid, &rules, [492, 100, 492], [16, 16, 16]);
        assert_eq!(roofed.level([500, 110, 500], 1.0), MAX - 1);
        assert_eq!(roofed.level([501, 110, 500], 1.0), MAX);
    }

    #[test]
    fn a_lamp_set_into_a_carved_wall_lights_the_room() {
        let mut grid = Grid::new([32, 32, 32]);
        for x in 0..32 {
            for z in 0..32 {
                grid.set([x, 10, z], 1);
            }
        }
        // A wall cell with a lamp set flush into its face.
        let face = crate::grid::Mask::block([3, 3, 0], [5, 5, 2]);
        grid.set([16, 5, 16], 1);
        grid.carve([16, 5, 16], face, None).unwrap();
        let lamp = grid.place_part([16, 5, 16], 2, face, None).unwrap();
        let rules = rules_with_lamp(2);
        let field = LightField::compute(&grid, &rules, [0, 0, 0], [32, 32, 32]);
        assert_eq!(field.level([16, 5, 16], 0.0), 14);
        assert_eq!(field.level([16, 5, 15], 0.0), 13);
        // Switched off, the wall gives no light.
        grid.set_part_block([16, 5, 16], lamp, 3, None).unwrap();
        let field = LightField::compute(&grid, &rules, [0, 0, 0], [32, 32, 32]);
        assert_eq!(field.level([16, 5, 15], 0.0), 0);
    }

    #[test]
    fn light_from_beyond_the_region_reaches_its_faces() {
        let mut grid = Grid::new([64, 32, 32]);
        for x in 0..64 {
            for z in 0..32 {
                grid.set([x, 10, z], 1);
            }
        }
        grid.set([30, 5, 16], 2);
        let rules = rules_with_lamp(2);
        let whole = LightField::compute(&grid, &rules, [0, 0, 0], [64, 32, 32]);
        let part = LightField::compute(&grid, &rules, [32, 0, 0], [32, 32, 32]);
        for x in 31..48 {
            assert_eq!(
                part.level([x, 5, 16], 0.0),
                whole.level([x, 5, 16], 0.0),
                "{x}"
            );
        }
        assert_eq!(brightness(15), 1.0);
        assert!(brightness(0) > 0.0 && brightness(0) < brightness(1));
    }

    #[test]
    fn a_field_over_unloaded_pages_reads_what_loading_them_would() {
        let world = || {
            let mut grid = Grid::with_bounds([-64, 0, -64], [128, 128, 128]);
            grid.stream("infinite", 7);
            grid.set_worldgen(crate::worldgen::Worldgen::default());
            grid
        };
        let rules = rules_with_lamp(2);
        let mut sparse = world();
        sparse.load_page([0, 2, 0]);
        let base = [0, 32, 0];
        // A lamp in the field's margin, on a page that stays generated.
        sparse.set([-6, 40, 4], 2);
        let mut full = world();
        for chunk in full.section_addresses().collect::<Vec<_>>() {
            full.load_page(chunk);
        }
        full.set([-6, 40, 4], 2);
        let a = LightField::compute(&sparse, &rules, base, [SECTION; 3]);
        let b = LightField::compute(&full, &rules, base, [SECTION; 3]);
        for z in -1..=SECTION {
            for y in base[1] - 1..=base[1] + SECTION {
                for x in -1..=SECTION {
                    let cell = [x, y, z];
                    assert_eq!(a.level(cell, 1.0), b.level(cell, 1.0), "{cell:?}");
                }
            }
        }
        assert!(b.level([0, 40, 4], 0.0) > 0, "the margin's lamp reaches in");
    }
}

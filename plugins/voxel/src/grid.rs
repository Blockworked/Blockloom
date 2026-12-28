//! Authoritative cells in sparse 32-cell sections, grouped into full-height columns.
//!
//! A section that holds only air is not allocated. Cell coordinates are signed:
//! the box runs from `min` (a multiple of the section width, below zero if the
//! world reaches down there) for `size` cells, and anything outside it reads
//! as air and ignores writes.

pub(crate) mod patch;
mod save_runs;
mod sync;
#[cfg(test)]
mod wet;
pub(crate) use sync::GridClock;

pub use crate::shape::Shape;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

pub const SECTION: i32 = 32;
/// Edge of one mesh tile; a section draws as eight of them.
pub const TILE: i32 = 16;
/// Every tile of a section.
pub const ALL_TILES: u8 = 0xFF;
pub type ColumnAddress = [i32; 2];
pub type SectionAddress = [i32; 3];
pub const SECTION_CELLS: usize = (SECTION * SECTION * SECTION) as usize;

/// A block id: 0 is air. Ids up to `MAX_BLOCK`; `KEEP` marks an unchanged cell.
pub type Block = u16;
pub const MAX_BLOCK: Block = u16::MAX - 1;
pub const KEEP: Block = u16::MAX;

pub type Cells = crate::section::Packed;

/// Cubic graph pages kept for cells read before their page loads; an air
/// page is kept as an empty buffer, so a tall sky costs almost nothing.
const GRAPH_PAGES: usize = 1024;
/// Width of a narrow graph query, one full section high.
const AIR_WIDTH: i32 = 8;
const AIR_TILES: usize = GRAPH_PAGES * (SECTION / AIR_WIDTH).pow(2) as usize;
/// Leave room for graph sampling beyond the outermost cells.
const PLAY_LIMIT: i32 = 1 << 30;
/// The highest block of each column of a section, along x then z.
type Tops = std::sync::Arc<Vec<Option<i32>>>;
/// How far under a graph world's top `height_at` looks for ground.
pub const GROUND_SEARCH: i32 = 2048;
/// How far from zero a world's lowest corner may sit on each axis.
pub const MAX_MIN: i32 = 1 << 24;

pub use crate::subcell::Mask;

/// A part set into a carved cell, named by an id the world never reuses, so
/// a click or an update aimed at one lamp can't land on its replacement.
pub type PartId = u64;
/// Parts one cell can hold, as the embedding rules study proposes.
pub const MAX_PARTS: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub id: PartId,
    /// Its block or block state: a lamp toggles by changing this, keeping
    /// its id.
    pub block: Block,
    /// The subcells it fills, none of them the host's or another part's.
    pub mask: Mask,
}

/// Water in a carved cell's free room. It counts whole subcells, so an
/// edit can show it kept every one: each pocket's water lies in its lowest
/// subcells, and an edit that leaves water nowhere to go is refused.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pool {
    /// The fluid's type (its source state).
    pub family: Block,
    /// The subcells it fills, all of them free.
    pub wet: Mask,
}

/// What a carved cell holds besides its block: the subcells the host block
/// still fills and the parts in the rest. Ordinary cells have none.
#[derive(Debug, Clone, PartialEq)]
pub struct Contents {
    pub host: Mask,
    /// A partial cut of a cube stays editable even when it resembles a stock shape.
    refill_cube: bool,
    pub parts: Vec<Part>,
    /// Water held in the free room, if any.
    pub water: Option<Pool>,
    /// The grid revision of its last change: a click carries it, and a
    /// change since makes the click stale.
    pub revision: u64,
}

impl Contents {
    /// Which member fills a subcell: `Some(None)` the host, `Some(Some(id))`
    /// a part, `None` nothing.
    pub fn at(&self, sub: [u8; 3]) -> Option<Option<PartId>> {
        let [x, y, z] = sub.map(usize::from);
        if self.host.get(x, y, z) {
            return Some(None);
        }
        self.parts
            .iter()
            .find(|part| part.mask.get(x, y, z))
            .map(|part| Some(part.id))
    }

    pub(crate) fn blocking(&self, grid: &Grid, material: Block) -> Mask {
        let mut occupied = if grid.block_stops(material) {
            self.host
        } else {
            Mask::EMPTY
        };
        for part in &self.parts {
            if grid.block_stops(part.block) {
                occupied = occupied.or(part.mask);
            }
        }
        occupied
    }

    /// Everything solid in the cell.
    pub fn filled(&self) -> Mask {
        self.parts
            .iter()
            .fold(self.host, |all, part| all.or(part.mask))
    }

    /// The room nothing solid fills.
    pub fn free(&self) -> Mask {
        Mask::FULL.without(self.filled())
    }

    /// How many subcells of water the cell holds.
    pub fn volume(&self) -> u32 {
        self.water.map_or(0, |pool| pool.wet.count())
    }

    /// Lays the water out again after an edit changed the room, given the
    /// free room before it. Water still in free room stays with its pocket;
    /// water an edit filled over moves to the free room left in the pocket
    /// it was in, lowest pocket first; pockets an edit joined pool their
    /// water. Each pocket's water then rests in its lowest subcells. Every
    /// subcell of water is kept, or the edit is refused.
    pub fn settle(&mut self, before: Mask) -> Result<(), String> {
        let Some(pool) = self.water else {
            return Ok(());
        };
        let free = self.free();
        let pockets = free.pieces();
        let mut volume: Vec<u32> = pockets.iter().map(|p| pool.wet.and(*p).count()).collect();
        for old in before.pieces() {
            let mut moved = pool.wet.and(old).without(free).count();
            if moved == 0 {
                continue;
            }
            for (pocket, held) in pockets.iter().zip(volume.iter_mut()) {
                if !pocket.overlaps(&old) {
                    continue;
                }
                let room = pocket.count() - *held;
                let take = room.min(moved);
                *held += take;
                moved -= take;
            }
            if moved > 0 {
                return Err("there's no room for the water there".into());
            }
        }
        let wet = pockets
            .iter()
            .zip(&volume)
            .fold(Mask::EMPTY, |wet, (pocket, &held)| {
                wet.or(pocket.lowest(held))
            });
        debug_assert_eq!(wet.count(), pool.wet.count());
        self.water = (!wet.is_empty()).then_some(Pool { wet, ..pool });
        Ok(())
    }

    /// The cell's contents after `quarters` quarter turns of positive yaw,
    /// keeping part ids and fluid volume. Water is settled again in each
    /// turned pocket so the rotated cell stays valid.
    pub fn yawed(&self, quarters: i32) -> Contents {
        let quarters = quarters.rem_euclid(4);
        if quarters == 0 {
            return self.clone();
        }
        let mut out = Contents {
            host: self.host.yawed(quarters),
            refill_cube: self.refill_cube,
            parts: self
                .parts
                .iter()
                .map(|part| Part {
                    id: part.id,
                    block: part.block,
                    mask: part.mask.yawed(quarters),
                })
                .collect(),
            water: self.water.map(|pool| Pool {
                family: pool.family,
                wet: pool.wet.yawed(quarters),
            }),
            revision: self.revision,
        };
        if let Some(pool) = out.water {
            let wet = out.free().pieces().iter().fold(Mask::EMPTY, |wet, pocket| {
                wet.or(pocket.lowest(pool.wet.and(*pocket).count()))
            });
            debug_assert_eq!(pool.wet.count(), wet.count());
            out.water = (!wet.is_empty()).then_some(Pool {
                family: pool.family,
                wet,
            });
        }
        out
    }

    pub fn part(&self, id: PartId) -> Option<&Part> {
        self.parts.iter().find(|part| part.id == id)
    }
}

/// The pocket of free room around a subcell.
fn pocket_at(contents: &Contents, sub: [u8; 3]) -> Result<Mask, String> {
    if sub.iter().any(|&c| usize::from(c) >= crate::subcell::N) {
        return Err("that subcell is outside the cell".into());
    }
    let [x, y, z] = sub.map(usize::from);
    contents
        .free()
        .pieces()
        .into_iter()
        .find(|pocket| pocket.get(x, y, z))
        .ok_or_else(|| "that subcell is solid".into())
}

pub struct Grid {
    /// The lowest cell on each axis, a multiple of `SECTION`.
    min: [i32; 3],
    /// Exact logical bounds in cells; section padding is air.
    size: [i32; 3],
    sections: BTreeMap<SectionAddress, Box<Cells>>,
    resident: BTreeSet<SectionAddress>,
    generator: Option<(String, i64)>,
    /// Infinite config for the `infinite` preset (noise, biomes, features).
    worldgen: Option<crate::worldgen::Worldgen>,
    /// The `.blockgen` a `graph` preset samples, one cubic page per section.
    /// Over Highlands land it fills the cells from `worldgen::LAND` up.
    graph: Option<std::sync::Arc<crate::graphgen::Graph>>,
    /// Recent cubic pages, for cells read before their page is resident.
    graph_pages: Mutex<BTreeMap<SectionAddress, std::sync::Arc<Vec<Block>>>>,
    /// Occupied heights by the first cell of a narrow column tile.
    graph_occupied: Mutex<BTreeMap<[i32; 3], u32>>,
    /// Tops of what the graph puts above Highlands land, a section across.
    graph_tops: Mutex<BTreeMap<[i32; 2], Tops>>,
    /// Registry block names to ids for infinite sampling.
    block_ids: BTreeMap<String, Block>,
    columns: Mutex<BTreeMap<ColumnAddress, crate::worldgen::Column>>,
    edits: BTreeMap<[i32; 3], Block>,
    // Counts overrides by section even after the stream drops its cell buffer.
    authored: BTreeMap<(ColumnAddress, i32), usize>,
    /// The cells that are not whole cubes.
    shapes: BTreeMap<[i32; 3], Shape>,
    /// Carved cells' host subcells and parts (their shape is `Carved`).
    contents: BTreeMap<[i32; 3], Contents>,
    next_part: PartId,
    sources: BTreeMap<[i32; 3], u64>,
    next_source: u64,
    /// Only cells in undo history watch for out-of-band edits.
    watched_edits: BTreeMap<[i32; 3], u64>,
    /// Parts whose host went away, each listed once, for the world to drop.
    dropped: Vec<([i32; 3], Part)>,
    /// Water whose carved cell was written over, for the world to report.
    spilled: Vec<([i32; 3], Pool)>,
    /// The shape a block's model gives every cell of it (a stair state).
    block_shapes: std::sync::Arc<BTreeMap<Block, Shape>>,
    solids: std::sync::Arc<BTreeMap<Block, crate::solid::Binding>>,
    /// Blocks rays pass through (fluids and other non-colliding blocks).
    passable: std::sync::Arc<std::collections::BTreeSet<Block>>,
    /// Signed density at cell centres, quantized to 1/256 cell.
    densities: BTreeMap<[i32; 3], i16>,
    /// Sections whose meshes are out of date: those written to, and the
    /// neighbours that see one of their cells across a boundary.
    dirty: BTreeSet<[i32; 3]>,
    /// For dirty sections, which of their eight 16-cube mesh tiles an edit
    /// reached (bit `(z * 2 + y) * 2 + x`). A section dirty for any other
    /// reason has all eight bits set.
    dirty_tiles: BTreeMap<[i32; 3], u8>,
    dirty_bounds: Option<([i32; 3], [i32; 3])>,
    dirty_sites: Option<Vec<[i32; 3]>>,
    /// Non-destructive cosmetic tint overrides (quantized sRGB) per solid cube
    /// cell, separate from block ids, shapes, densities and colliders.
    paint_tints: BTreeMap<[i32; 3], [u8; 3]>,
    /// Monotonic per-cell paint version for ABA detection across undo/repaint.
    /// Populated lazily only for painted cells or previewed cells later mutated.
    paint_versions: BTreeMap<[i32; 3], u64>,
    /// Transient cells observed by `paint_preview` (never persisted) so a block
    /// swap between preview and commit invalidates the preview without bloating
    /// unpainted worlds.
    paint_watched: BTreeSet<[i32; 3]>,
    /// Sections and 16-cube tiles needing visual-only paint remesh (never
    /// touches `dirty`, `collision_ready`, `ticks` or `walk_edits`).
    paint_dirty_tiles: BTreeMap<[i32; 3], u8>,
    /// Sections whose own cells changed since multiplayer sync last asked.
    edited: BTreeSet<SectionAddress>,
    /// Walk clusters written to since mobs last asked; `None` until they
    /// ask, and again once their walk graphs must start over.
    walk_edits: Option<BTreeSet<[i32; 3]>>,
    walk_pages: BTreeSet<SectionAddress>,
    lod: crate::lod::Cache,
    revision: u64,
    lod_changes: Option<([i32; 3], [i32; 3])>,
}

pub(crate) fn override_name(shape: Shape) -> String {
    if shape == Shape::Cube {
        "force_cube".into()
    } else {
        shape.name()
    }
}

pub(crate) fn parse_override(name: &str) -> Result<Option<Shape>, String> {
    match name {
        "force_cube" => Ok(Some(Shape::Cube)),
        "default" => Ok(None),
        _ => Shape::from_name(name).map(|shape| (shape != Shape::Cube).then_some(shape)),
    }
}

fn decoded_cell(section: SectionAddress, index: usize, width: i32) -> [i32; 3] {
    let n = width as usize;
    [
        section[0] * width + (index % n) as i32,
        section[1] * width + ((index / n) % n) as i32,
        section[2] * width + (index / (n * n)) as i32,
    ]
}

pub(crate) fn local(cell: [i32; 3]) -> usize {
    let [x, y, z] = cell.map(|c| c.rem_euclid(SECTION) as usize);
    (z * SECTION as usize + y) * SECTION as usize + x
}

impl Grid {
    pub fn new(size: [i32; 3]) -> Grid {
        Grid::with_bounds([0; 3], size)
    }

    /// A box of `size` cells whose lowest corner is `min`, which is rounded
    /// down to a section boundary.
    pub fn with_bounds(min: [i32; 3], size: [i32; 3]) -> Grid {
        let size = size.map(|s| s.max(1));
        Grid {
            min: min.map(|m| m.div_euclid(SECTION) * SECTION),
            size,
            sections: BTreeMap::new(),
            resident: BTreeSet::new(),
            generator: None,
            worldgen: None,
            graph: None,
            graph_pages: Mutex::new(BTreeMap::new()),
            graph_occupied: Mutex::new(BTreeMap::new()),
            graph_tops: Mutex::new(BTreeMap::new()),
            block_ids: BTreeMap::new(),
            columns: Mutex::new(BTreeMap::new()),
            edits: BTreeMap::new(),
            authored: BTreeMap::new(),
            shapes: BTreeMap::new(),
            contents: BTreeMap::new(),
            next_part: 1,
            sources: BTreeMap::new(),
            next_source: 1,
            watched_edits: BTreeMap::new(),
            dropped: Vec::new(),
            spilled: Vec::new(),
            block_shapes: Default::default(),
            solids: Default::default(),
            passable: Default::default(),
            densities: BTreeMap::new(),
            dirty: BTreeSet::new(),
            dirty_tiles: BTreeMap::new(),
            dirty_bounds: None,
            dirty_sites: Some(Vec::new()),
            paint_tints: BTreeMap::new(),
            paint_versions: BTreeMap::new(),
            paint_watched: BTreeSet::new(),
            paint_dirty_tiles: BTreeMap::new(),
            edited: BTreeSet::new(),
            walk_edits: None,
            walk_pages: BTreeSet::new(),
            lod: crate::lod::Cache::default(),
            revision: 0,
            lod_changes: None,
        }
    }

    pub fn size(&self) -> [i32; 3] {
        self.size
    }

    /// The lowest cell on each axis.
    pub fn min(&self) -> [i32; 3] {
        self.min
    }

    /// One past the highest cell on each axis.
    pub fn max(&self) -> [i32; 3] {
        [0, 1, 2].map(|a| self.min[a] + self.size[a])
    }

    // Snapshot pages are checked before the generator is reattached.
    pub(crate) fn endless(&self) -> bool {
        self.size == [16384, crate::worldgen::TALL, 16384]
            && self.procedural_infinite()
            && self.worldgen.as_ref().is_none_or(|wg| wg.highlands())
    }
    // Keep the snapshot extent stable. Procedural pages are addressed independently.
    pub(crate) fn play_bounds(&self) -> ([i32; 3], [i32; 3]) {
        if self.endless() {
            (
                [-PLAY_LIMIT, 0, -PLAY_LIMIT],
                [PLAY_LIMIT, self.size[1], PLAY_LIMIT],
            )
        } else {
            (self.min, self.max())
        }
    }

    /// Intersect an ordered, inclusive cell box with the playable world.
    pub(crate) fn clip_box(&self, lo: [i32; 3], hi: [i32; 3]) -> Option<([i32; 3], [i32; 3])> {
        let (min, max) = self.play_bounds();
        let lo = [0, 1, 2].map(|a| lo[a].max(min[a]));
        let hi = [0, 1, 2].map(|a| hi[a].min(max[a] - 1));
        (0..3).all(|a| lo[a] <= hi[a]).then_some((lo, hi))
    }

    /// The first section on each axis and one past the last.
    pub fn section_bounds(&self) -> ([i32; 3], [i32; 3]) {
        let (min, max) = self.play_bounds();
        (
            min.map(|m| m.div_euclid(SECTION)),
            max.map(|m| (m + SECTION - 1).div_euclid(SECTION)),
        )
    }

    /// Every section address inside the declared snapshot extent, x fastest.
    pub fn section_addresses(&self) -> impl Iterator<Item = SectionAddress> + use<> {
        let lo = self.min.map(|m| m.div_euclid(SECTION));
        let hi = self.max().map(|m| (m + SECTION - 1).div_euclid(SECTION));
        (lo[2]..hi[2]).flat_map(move |z| {
            (lo[1]..hi[1]).flat_map(move |y| (lo[0]..hi[0]).map(move |x| [x, y, z]))
        })
    }

    #[cfg(feature = "engine")]
    pub fn edited_cells(&self) -> impl Iterator<Item = ([i32; 3], Block)> + '_ {
        self.edits.iter().map(|(&p, &id)| (p, id))
    }

    #[cfg(feature = "engine")]
    pub fn edited_block(&self, cell: [i32; 3]) -> Option<Block> {
        self.edits.get(&cell).copied()
    }

    #[cfg(feature = "engine")]
    pub fn horizon_edits(&self, x: i32, z: i32, width: i32) -> Vec<([i32; 3], Block)> {
        self.edits
            .range([x - 1, i32::MIN, i32::MIN]..[x + width + 1, i32::MIN, i32::MIN])
            .filter(|(p, _)| (z - 1..=z + width).contains(&p[2]))
            .map(|(&p, &b)| (p, b))
            .collect()
    }

    pub fn authored_pages(&self) -> impl Iterator<Item = SectionAddress> + '_ {
        self.authored.keys().map(|&([x, z], y)| [x, y, z])
    }

    pub fn authored(&self, page: SectionAddress) -> bool {
        let [x, y, z] = page;
        self.authored.contains_key(&([x, z], y))
    }

    pub fn authored_above(&self, [x, y, z]: SectionAddress) -> bool {
        self.authored
            .range(([x, z], y + 1)..=([x, z], i32::MAX))
            .next()
            .is_some()
    }

    pub fn empty_generator(&self) -> bool {
        self.generator
            .as_ref()
            .is_some_and(|(name, _)| name == "empty")
    }

    fn override_count(&mut self, cell: [i32; 3], before: bool, after: bool) {
        if before == after || self.generator.is_none() {
            return;
        }
        let [x, y, z] = cell.map(|v| v.div_euclid(SECTION));
        let page = ([x, z], y);
        if after {
            *self.authored.entry(page).or_default() += 1;
        } else if let Some(count) = self.authored.get_mut(&page) {
            *count -= 1;
            if *count == 0 {
                self.authored.remove(&page);
            }
        }
    }

    fn write_shape(&mut self, cell: [i32; 3], shape: Option<Shape>) {
        let old = match shape {
            Some(shape) => self.shapes.insert(cell, shape),
            None => self.shapes.remove(&cell),
        };
        self.override_count(cell, old.is_some(), shape.is_some());
    }

    pub fn procedural_infinite(&self) -> bool {
        self.generator
            .as_ref()
            .is_some_and(|(preset, _)| preset == "infinite")
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Carries on past `earlier`'s revisions when this grid replaces it, as
    /// a restore does, so a pick made before the restore can't match a
    /// carved cell again by chance.
    pub fn resume_after(&mut self, earlier: u64) {
        self.revision = self.revision.max(earlier).wrapping_add(1);
        let revision = self.revision;
        for contents in self.contents.values_mut() {
            contents.revision = revision;
        }
    }

    pub fn take_lod_changes(&mut self) -> Option<([i32; 3], [i32; 3])> {
        self.lod_changes.take()
    }

    pub fn lod_nodes(&self) -> usize {
        self.lod.nodes()
    }

    pub fn lod_samples(&self) -> usize {
        self.lod.samples()
    }

    /// The level-`level` samples of the lattice box `lo..hi`, x fastest:
    /// what `lod_sample` gives each, reduced from one bulk read of the cells
    /// beneath instead of a lookup per cell (study 046).
    pub fn lod_box(&self, level: u8, lo: [i32; 3], hi: [i32; 3]) -> Vec<crate::lod::Sample> {
        use crate::lod::Sample;
        let scale = 1 << level;
        let n = [0, 1, 2].map(|a| (hi[a] - lo[a]).max(0));
        let base_lo = lo.map(|c| c * scale);
        let base_n = n.map(|c| c * scale);
        let world_lo = [0, 1, 2].map(|a| base_lo[a] + self.min[a]);
        let blocks = self.gather(world_lo, base_n);
        let width = base_n.map(|c| c as usize);
        let at = |i: usize| {
            [
                (i % width[0]) as i32,
                ((i / width[0]) % width[1]) as i32,
                (i / (width[0] * width[1])) as i32,
            ]
        };
        // Shapes by block model, then each cell's own shape over it.
        let mut shapes: Vec<Shape> = blocks
            .iter()
            .map(|b| {
                if *b == 0 || self.block_shapes.is_empty() {
                    Shape::Cube
                } else {
                    self.block_shapes.get(b).copied().unwrap_or_default()
                }
            })
            .collect();
        let index = |c: [i32; 3]| {
            let l = [0, 1, 2].map(|a| (c[a] - world_lo[a]) as usize);
            (l[2] * width[1] + l[1]) * width[0] + l[0]
        };
        let world_hi = [0, 1, 2].map(|a| world_lo[a] + base_n[a]);
        let inside = |c: &[i32; 3]| (0..3).all(|a| (world_lo[a]..world_hi[a]).contains(&c[a]));
        for x in world_lo[0]..world_hi[0] {
            for (cell, shape) in self
                .shapes
                .range([x, world_lo[1], i32::MIN]..[x, world_hi[1], i32::MIN])
            {
                if inside(cell) {
                    shapes[index(*cell)] = *shape;
                }
            }
        }
        let mut samples: Vec<Sample> = blocks
            .iter()
            .zip(&shapes)
            .enumerate()
            .map(|(i, (&material, &shape))| {
                let c = at(i);
                let lattice = [0, 1, 2].map(|a| base_lo[a] + c[a]);
                if (0..3).any(|a| lattice[a] < 0 || lattice[a] >= self.size[a]) {
                    return Sample::AIR;
                }
                let opacity = if material == 0 {
                    0
                } else {
                    match shape {
                        Shape::Cube => 255,
                        Shape::Slab | Shape::TopSlab | Shape::Ramp(_) => 128,
                        Shape::Post => 64,
                        Shape::Stair(_) => 192,
                        Shape::Carved | Shape::Defined(_) => {
                            let cell = [0, 1, 2].map(|a| world_lo[a] + c[a]);
                            (self.filled_fraction(cell) * 255.0) as u8
                        }
                    }
                };
                let density = if shape != Shape::Cube || material == 0 {
                    256
                } else {
                    -256
                };
                Sample {
                    material,
                    opacity,
                    density,
                    density_material: if density < 0 { material } else { 0 },
                    children: 0,
                }
            })
            .collect();
        for x in world_lo[0]..world_hi[0] {
            for (cell, density) in self
                .densities
                .range([x, world_lo[1], i32::MIN]..[x, world_hi[1], i32::MIN])
            {
                if !inside(cell) || !self.contains(*cell) {
                    continue;
                }
                let i = index(*cell);
                if shapes[i] == Shape::Cube {
                    samples[i].density = *density;
                    samples[i].density_material = if *density < 0 { blocks[i] } else { 0 };
                }
            }
        }
        // Halve the box a level at a time, as `lod_sample` reduces.
        let mut dims = base_n;
        for l in 1..=level {
            let next = dims.map(|d| d / 2);
            let step = 1 << (level - l);
            let mut reduced = Vec::with_capacity(next.iter().map(|d| *d as usize).product());
            for z in 0..next[2] {
                for y in 0..next[1] {
                    for x in 0..next[0] {
                        let lattice = [lo[0] * step + x, lo[1] * step + y, lo[2] * step + z];
                        let s = 1 << l;
                        if (0..3)
                            .any(|a| lattice[a] < 0 || lattice[a] >= (self.size[a] + s - 1) / s)
                        {
                            reduced.push(Sample {
                                density: 256 >> l,
                                ..Sample::AIR
                            });
                            continue;
                        }
                        let children = std::array::from_fn(|i| {
                            let c = [
                                x * 2 + (i & 1) as i32,
                                y * 2 + ((i >> 1) & 1) as i32,
                                z * 2 + ((i >> 2) & 1) as i32,
                            ];
                            samples[((c[2] * dims[1] + c[1]) * dims[0] + c[0]) as usize]
                        });
                        reduced.push(Sample::reduce(children));
                    }
                }
            }
            samples = reduced;
            dims = next;
        }
        samples
    }

    /// Build only requested samples; full-detail section residency is independent.
    /// LOD cells count from the world's lowest corner, so they start at zero.
    pub fn lod_sample(&mut self, level: u8, cell: [i32; 3]) -> Result<crate::lod::Sample, String> {
        if level > crate::lod::MAX_LEVEL {
            return Err("voxel LOD level must be between 0 and 4".into());
        }
        let scale = 1 << level;
        if (0..3).any(|a| cell[a] < 0 || cell[a] >= (self.size[a] + scale - 1) / scale) {
            return Ok(crate::lod::Sample {
                density: 256 >> level,
                ..crate::lod::Sample::AIR
            });
        }
        if level == 0 {
            let cell = [0, 1, 2].map(|a| cell[a] + self.min[a]);
            return Ok(crate::lod::Sample::base(self, cell));
        }
        let address = crate::lod::Address { level, cell };
        if let Some(sample) = self.lod.get(address) {
            return Ok(sample);
        }
        let mut children = [crate::lod::Sample::AIR; 8];
        for (i, child) in children.iter_mut().enumerate() {
            let at = [
                cell[0] * 2 + (i & 1) as i32,
                cell[1] * 2 + ((i >> 1) & 1) as i32,
                cell[2] * 2 + ((i >> 2) & 1) as i32,
            ];
            *child = self.lod_sample(level - 1, at)?;
        }
        let sample = crate::lod::Sample::reduce(children);
        self.lod.insert(address, sample);
        Ok(sample)
    }

    /// How many section columns the bounds span on x and z.
    pub fn column_counts(&self) -> ColumnAddress {
        let (lo, hi) = self.section_bounds();
        [hi[0] - lo[0], hi[2] - lo[2]]
    }

    pub fn resident_columns(&self) -> usize {
        self.resident
            .iter()
            .chain(self.sections.keys())
            .map(|c| [c[0], c[2]])
            .collect::<BTreeSet<ColumnAddress>>()
            .len()
    }

    pub fn allocated_bytes(&self) -> usize {
        self.sections.values().map(|c| c.bytes()).sum()
    }

    pub fn contains(&self, cell: [i32; 3]) -> bool {
        let (lo, hi) = self.play_bounds();
        (0..3).all(|a| (lo[a]..hi[a]).contains(&cell[a]))
    }

    fn slot(&self, chunk: [i32; 3]) -> Option<()> {
        let (lo, hi) = self.section_bounds();
        (0..3)
            .all(|a| (lo[a]..hi[a]).contains(&chunk[a]))
            .then_some(())
    }

    pub(crate) fn plain_cubes(&self) -> bool {
        self.shapes.is_empty() && self.block_shapes.is_empty() && self.densities.is_empty()
    }

    pub fn section(&self, chunk: [i32; 3]) -> Option<&Cells> {
        self.sections.get(&chunk).map(Box::as_ref)
    }

    pub fn get(&self, cell: [i32; 3]) -> Block {
        if !self.contains(cell) {
            return 0;
        }
        self.edits.get(&cell).copied().unwrap_or_else(|| {
            let chunk = cell.map(|c| c.div_euclid(SECTION));
            self.section(chunk).map_or_else(
                || {
                    if self.resident.contains(&chunk) {
                        0
                    } else {
                        self.base(cell)
                    }
                },
                |cells| cells.get(local(cell)),
            )
        })
    }

    /// The blocks of the box from `lo` spanning `size` cells, x fastest:
    /// what `get` gives each cell, read one section at a time rather than
    /// with a map lookup per cell.
    pub fn gather(&self, lo: [i32; 3], size: [i32; 3]) -> Vec<Block> {
        self.gather_with(lo, size, false)
    }

    /// `gather`, leaving air in any section the box meets only along its
    /// outer edges and corners. A mesh halo reads its neighbours across
    /// faces only, so a page beside the tile on a diagonal need not be
    /// generated just to answer cells nobody reads.
    fn gather_with(&self, lo: [i32; 3], size: [i32; 3], faces_only: bool) -> Vec<Block> {
        let hi = [0, 1, 2].map(|a| lo[a] + size[a]);
        let width = size.map(|n| n.max(0) as usize);
        let mut out = vec![0 as Block; width.iter().product()];
        let index = |c: [i32; 3]| {
            let at = [0, 1, 2].map(|a| (c[a] - lo[a]) as usize);
            (at[2] * width[1] + at[1]) * width[0] + at[0]
        };
        // Only cells inside the bounds hold anything.
        let (min, max) = self.play_bounds();
        let clip_lo = [0, 1, 2].map(|a| lo[a].max(min[a]));
        let clip_hi = [0, 1, 2].map(|a| hi[a].min(max[a]));
        if (0..3).any(|a| clip_lo[a] >= clip_hi[a]) {
            return out;
        }
        let first = clip_lo.map(|c| c.div_euclid(SECTION));
        let last = clip_hi.map(|c| (c - 1).div_euclid(SECTION));
        for sz in first[2]..=last[2] {
            for sy in first[1]..=last[1] {
                for sx in first[0]..=last[0] {
                    let chunk = [sx, sy, sz];
                    let a = [0, 1, 2].map(|i| clip_lo[i].max(chunk[i] * SECTION));
                    let b = [0, 1, 2].map(|i| clip_hi[i].min(chunk[i] * SECTION + SECTION));
                    let rims = (0..3)
                        .filter(|&i| b[i] - a[i] == 1 && (a[i] == lo[i] || b[i] == hi[i]))
                        .count();
                    if faces_only && rims >= 2 && (0..3).all(|i| size[i] > 2) {
                        continue;
                    }
                    let cells = self.section(chunk);
                    if cells.is_none() && self.resident.contains(&chunk) {
                        continue;
                    }
                    // A graph page proven to be air past here needs no
                    // generating; edits land below either way.
                    if cells.is_none()
                        && self
                            .graph_air_until([a[0], a[2]], [b[0] - 1, b[2] - 1], a[1])
                            .is_some_and(|air| air >= b[1])
                    {
                        continue;
                    }
                    if let Some(cells) = cells {
                        for z in a[2]..b[2] {
                            for y in a[1]..b[1] {
                                let row = index([a[0], y, z]);
                                for x in a[0]..b[0] {
                                    out[row + (x - a[0]) as usize] = cells.get(local([x, y, z]));
                                }
                            }
                        }
                        continue;
                    }
                    let infinite = self
                        .generator
                        .as_ref()
                        .is_some_and(|(preset, _)| preset == "infinite");
                    let page = self
                        .graph_makes(chunk[1])
                        .then(|| self.graph_page(chunk))
                        .flatten();
                    for z in a[2]..b[2] {
                        for x in a[0]..b[0] {
                            // One column lookup serves every height.
                            let column = (infinite && a[1] < crate::worldgen::LAND)
                                .then(|| self.infinite_column(x, z))
                                .flatten();
                            for y in a[1]..b[1] {
                                let cell = [x, y, z];
                                out[index(cell)] = if let Some(page) = &page {
                                    page.get(local(cell)).copied().unwrap_or(0)
                                } else if let Some(column) = &column {
                                    column.sample(y)
                                } else if infinite {
                                    0
                                } else {
                                    self.base(cell)
                                };
                            }
                        }
                    }
                }
            }
        }
        for x in clip_lo[0]..clip_hi[0] {
            for (&cell, &block) in self
                .edits
                .range([x, clip_lo[1], i32::MIN]..[x, clip_hi[1], i32::MIN])
            {
                if (clip_lo[2]..clip_hi[2]).contains(&cell[2]) {
                    out[index(cell)] = block;
                }
            }
        }
        out
    }

    /// `gather`, keeping only cells that draw as whole cubes: each holds its
    /// block where `get` is solid and `shape_at` is a cube, else air.
    #[cfg(test)]
    pub fn gather_cubes(&self, lo: [i32; 3], size: [i32; 3]) -> Vec<Block> {
        self.cubes_of(self.gather(lo, size), lo, size)
    }

    /// The cube blocks of a tile from `base` spanning `extent`, with a
    /// one-cell halo read across the tile's faces: the box from `base - 1`
    /// spanning `extent + 2`, as `gather_cubes` gives it, except that cells
    /// on the box's edges and corners may read as air.
    pub fn halo_cubes(&self, base: [i32; 3], extent: [i32; 3]) -> Vec<Block> {
        let (lo, size) = (base.map(|c| c - 1), extent.map(|n| n + 2));
        self.cubes_of(self.gather_with(lo, size, true), lo, size)
    }

    fn cubes_of(&self, mut out: Vec<Block>, lo: [i32; 3], size: [i32; 3]) -> Vec<Block> {
        if !self.block_shapes.is_empty() {
            for block in &mut out {
                if *block != 0
                    && self.block_shapes.get(block).copied().unwrap_or_default() != Shape::Cube
                {
                    *block = 0;
                }
            }
        }
        let hi = [0, 1, 2].map(|a| lo[a] + size[a]);
        let width = size.map(|n| n.max(0) as usize);
        for x in lo[0]..hi[0] {
            for (&cell, &shape) in self
                .shapes
                .range([x, lo[1], i32::MIN]..[x, hi[1], i32::MIN])
            {
                if !(lo[2]..hi[2]).contains(&cell[2]) {
                    continue;
                }
                let at = [0, 1, 2].map(|a| (cell[a] - lo[a]) as usize);
                let i = (at[2] * width[1] + at[1]) * width[0] + at[0];
                if shape != Shape::Cube {
                    out[i] = 0;
                } else if out[i] == 0 && self.contains(cell) {
                    // A cube shape set on a block whose model is not a cube.
                    out[i] = self.get(cell);
                }
            }
        }
        out
    }

    /// A loaded tile lies inside one section; air pages have no cell buffer.
    pub fn loaded_region_has_solid(&self, base: [i32; 3], extent: [i32; 3]) -> bool {
        let Some(cells) = self.section(base.map(|c| c.div_euclid(SECTION))) else {
            return false;
        };
        if cells.is_uniform(0) {
            return false;
        }
        for z in 0..extent[2] {
            for y in 0..extent[1] {
                let offset = local([base[0], base[1] + y, base[2] + z]);
                if (offset..offset + extent[0] as usize).any(|i| cells.get(i) != 0) {
                    return true;
                }
            }
        }
        false
    }

    /// A cell's own shape, else the one its block's model gives it.
    pub fn shape_at(&self, cell: [i32; 3]) -> Shape {
        if let Some(shape) = self.shapes.get(&cell) {
            return *shape;
        }
        if self.block_shapes.is_empty() {
            return Shape::Cube;
        }
        self.block_shapes
            .get(&self.get(cell))
            .copied()
            .unwrap_or_default()
    }

    /// `shape_at` for a cell whose block is already known.
    pub fn shape_of(&self, cell: [i32; 3], id: Block) -> Shape {
        if !self.shapes.is_empty()
            && let Some(shape) = self.shapes.get(&cell)
        {
            return *shape;
        }
        if self.block_shapes.is_empty() {
            return Shape::Cube;
        }
        self.block_shapes.get(&id).copied().unwrap_or_default()
    }

    pub(crate) fn geometry(&self, block: Block, shape: Shape) -> Option<&crate::shape::Geometry> {
        match shape {
            Shape::Defined(facing) => self
                .solids
                .get(&block)
                .map(|model| model.solid.geometry(facing)),
            _ => shape.geometry(),
        }
    }

    pub fn shape_name(&self, cell: [i32; 3]) -> String {
        match self.shape_at(cell) {
            Shape::Defined(facing) => format!(
                "{} {}",
                self.solids[&self.get(cell)].recipe().id,
                facing.name()
            ),
            shape => shape.name(),
        }
    }

    pub fn shape_override(&self, cell: [i32; 3]) -> Option<String> {
        self.shapes.get(&cell).copied().map(override_name)
    }

    pub(crate) fn has_forced_cubes(&self) -> bool {
        self.shapes.values().any(|s| *s == Shape::Cube)
    }

    pub(crate) fn set_models(
        &mut self,
        shapes: BTreeMap<Block, Shape>,
        solids: BTreeMap<Block, crate::solid::Binding>,
    ) {
        if *self.solids != solids || *self.block_shapes != shapes {
            self.solids = std::sync::Arc::new(solids);
            self.block_shapes = std::sync::Arc::new(shapes);
            self.invalidate_models();
        }
    }

    /// Which blocks draw as a shape by their model.
    pub fn set_block_shapes(&mut self, shapes: std::sync::Arc<BTreeMap<Block, Shape>>) {
        let mut shapes = shapes;
        if shapes
            .values()
            .any(|s| matches!(s, Shape::Defined(_) | Shape::Carved))
        {
            std::sync::Arc::make_mut(&mut shapes)
                .retain(|_, s| !matches!(s, Shape::Defined(_) | Shape::Carved));
        }
        if self.block_shapes != shapes || !self.solids.is_empty() {
            self.block_shapes = shapes;
            self.solids = Default::default();
            self.invalidate_models();
        }
    }

    fn invalidate_models(&mut self) {
        self.walk_edits = None;
        self.dirty_sites = None;
        // Only resident sections can have an installed mesh.
        self.dirty.extend(self.sections.keys().copied());
        self.dirty.extend(self.resident.iter().copied());
        for page in &self.dirty {
            self.dirty_tiles.insert(*page, ALL_TILES);
        }
    }

    pub fn set_passable(&mut self, passable: std::sync::Arc<std::collections::BTreeSet<Block>>) {
        self.passable = passable;
        self.walk_edits = None;
    }

    /// Whether a ray stops at this cell's block.
    pub fn stops(&self, cell: [i32; 3]) -> bool {
        self.block_stops(self.get(cell))
    }

    pub(crate) fn block_stops(&self, block: Block) -> bool {
        block != 0 && !self.passable.contains(&block)
    }

    /// A solid cell that fills its whole cell, so it hides what it touches.
    pub fn is_full(&self, cell: [i32; 3]) -> bool {
        self.get(cell) != 0 && self.shape_at(cell) == Shape::Cube
    }

    /// The shaped cells inside one section.
    pub fn shaped_in(&self, chunk: [i32; 3]) -> Vec<([i32; 3], Shape)> {
        self.shaped_region(chunk.map(|c| c * SECTION), [SECTION; 3])
    }

    /// Read only the dirty tile when a section is published in pieces.
    pub(crate) fn shaped_region(&self, lo: [i32; 3], extent: [i32; 3]) -> Vec<([i32; 3], Shape)> {
        if extent.iter().any(|&n| n <= 0) {
            return Vec::new();
        }
        let hi = [0, 1, 2].map(|i| lo[i] + extent[i]);
        let mut out: BTreeMap<[i32; 3], Shape> = self
            .shapes
            .range(lo..hi)
            .filter(|(cell, _)| (0..3).all(|a| (lo[a]..hi[a]).contains(&cell[a])))
            .map(|(&cell, &shape)| (cell, shape))
            .collect();
        if !self.block_shapes.is_empty() {
            let [x, y, _] = extent.map(|n| n as usize);
            for (i, id) in self.gather(lo, extent).into_iter().enumerate() {
                if id != 0
                    && let Some(&shape) = self.block_shapes.get(&id)
                {
                    let cell = [
                        lo[0] + (i % x) as i32,
                        lo[1] + (i / x % y) as i32,
                        lo[2] + (i / x / y) as i32,
                    ];
                    out.entry(cell).or_insert(shape);
                }
            }
        }
        out.into_iter()
            .filter(|(_, shape)| *shape != Shape::Cube)
            .collect()
    }

    /// Negative is solid. Shaped cells are drawn separately from the field.
    pub fn density(&self, cell: [i32; 3]) -> i16 {
        if !self.contains(cell) || self.shape_at(cell) != Shape::Cube {
            return 256;
        }
        self.densities
            .get(&cell)
            .copied()
            .unwrap_or_else(|| if self.get(cell) == 0 { 256 } else { -256 })
    }

    pub fn set_density(&mut self, cell: [i32; 3], density: i16, material: Block) -> bool {
        if !self.contains(cell) {
            return false;
        }
        // Keep every intersection away from lattice vertices.
        let density = if density == 0 {
            1
        } else {
            density.clamp(-256, 256)
        };
        let material = if density < 0 { material } else { 0 };
        let old = self.density(cell);
        if old == density && self.get(cell) == material && self.shape_at(cell) == Shape::Cube {
            return false;
        }
        let changed = self.set_shaped(cell, material, Shape::Cube);
        if density.abs() == 256 {
            self.densities.remove(&cell);
        } else {
            self.densities.insert(cell, density);
        }
        if old != density {
            self.invalidate_paint_cell(cell);
            self.dirty_sample(cell);
        }
        changed || old != density
    }

    /// Include the density-gradient halo and diagonal neighbours.
    fn dirty_sample(&mut self, cell: [i32; 3]) {
        self.revision = self.revision.wrapping_add(1);
        if let Some(observed) = self.watched_edits.get_mut(&cell) {
            *observed = observed.wrapping_add(1);
        }
        self.sources.remove(&cell);
        self.edited.insert(cell.map(|v| v.div_euclid(SECTION)));
        if let Some(walks) = &mut self.walk_edits {
            walks.insert(cell.map(|v| v.div_euclid(crate::walk::CLUSTER)));
            if walks.len() > 4096 {
                self.walk_edits = None;
            }
        }
        // The LOD tree counts from the lowest corner.
        let at = [0, 1, 2].map(|a| cell[a] - self.min[a]);
        self.lod.invalidate(at);
        let (lo, hi) = self.lod_changes.get_or_insert((at, at));
        for a in 0..3 {
            lo[a] = lo[a].min(at[a]);
            hi[a] = hi[a].max(at[a]);
        }
        if let Some(sites) = &mut self.dirty_sites {
            if sites.len() < 2048 {
                sites.push(cell);
            } else {
                self.dirty_sites = None;
            }
        }
        let (lo, hi) = self.dirty_bounds.get_or_insert((cell, cell));
        for a in 0..3 {
            lo[a] = lo[a].min(cell[a]);
            hi[a] = hi[a].max(cell[a]);
        }
        Self::mesh_tiles(cell, |chunk, bit| {
            if self.slot(chunk).is_some() {
                self.dirty.insert(chunk);
                *self.dirty_tiles.entry(chunk).or_default() |= bit;
            }
        });
    }

    /// One halo for admission and publication, including signed page corners.
    pub(crate) fn mesh_tiles(cell: [i32; 3], mut visit: impl FnMut([i32; 3], u8)) {
        let lo = cell.map(|v| (v - 2).div_euclid(TILE));
        let hi = cell.map(|v| (v + 1).div_euclid(TILE));
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    let tile = [x, y, z];
                    let chunk = tile.map(|t| t.div_euclid(SECTION / TILE));
                    let [bx, by, bz] = tile.map(|t| t.rem_euclid(SECTION / TILE));
                    visit(chunk, 1 << ((bz * 2 + by) * 2 + bx));
                }
            }
        }
    }

    /// Writes a whole cube; true when that changed the cell.
    pub fn set(&mut self, cell: [i32; 3], material: Block) -> bool {
        self.set_shaped(cell, material, Shape::Cube)
    }

    // An authored clear must survive even when the current generator also returns air.
    pub(crate) fn set_authored(
        &mut self,
        cell: [i32; 3],
        material: Block,
        shape: Option<Shape>,
    ) -> bool {
        if !self.contains(cell) {
            return false;
        }
        let prior = self.edits.get(&cell).copied();
        let changed = self.write_cell(cell, material, shape);
        if self.generator.is_none() {
            return changed;
        }
        if self.edits.insert(cell, material).is_none() {
            self.override_count(cell, false, true);
        }
        if !changed && prior != Some(material) {
            self.dirty_sample(cell);
        }
        changed || prior != Some(material)
    }

    /// Changes the shape of a solid cell; true when that changed it.
    pub fn reshape(&mut self, cell: [i32; 3], shape: Shape) -> bool {
        match self.get(cell) {
            0 => false,
            material => self.set_shaped(cell, material, shape),
        }
    }

    /// Writes a cell and its shape; true when that changed it.
    pub fn set_shaped(&mut self, cell: [i32; 3], material: Block, shape: Shape) -> bool {
        let explicit = match shape {
            Shape::Cube | Shape::Carved => None,
            Shape::Defined(_) if self.block_shapes.get(&material) == Some(&shape) => None,
            Shape::Defined(_) => return false,
            stock => Some(stock),
        };
        self.write_cell(cell, material, explicit)
    }

    /// Legacy "cube" clears an override. "force_cube" keeps a full cube over a shaped model.
    pub fn reshape_named(&mut self, cell: [i32; 3], name: &str) -> Result<bool, String> {
        let shape = parse_override(name)?;
        let block = self.get(cell);
        if block == 0 {
            return Ok(false);
        }
        if let Some(contents) = self.contents(cell)
            && (!contents.parts.is_empty() || contents.water.is_some())
        {
            return Err("This shape holds parts or water: remove them before reshaping".into());
        }
        Ok(self.write_cell(cell, block, shape))
    }

    fn write_cell(&mut self, cell: [i32; 3], material: Block, shape: Option<Shape>) -> bool {
        if !self.contains(cell) {
            return false;
        }
        let shape = if material == 0 { None } else { shape };
        let chunk = cell.map(|c| c.div_euclid(SECTION));
        let before = self.get(cell);
        let density_changed = self.densities.remove(&cell).is_some();
        if density_changed {
            self.dirty_sample(cell);
        }
        if material == 0 && before == 0 && !self.shapes.contains_key(&cell) {
            return density_changed;
        }
        if before == material && self.shapes.get(&cell).copied() == shape {
            return density_changed;
        }
        // Writing over a carved cell replaces the host, so its parts lose
        // their support and drop, once each. Carving itself goes through
        // `carve`, never through here.
        if let Some(contents) = self.contents.remove(&cell) {
            if let Some(pool) = contents.water {
                self.spilled.push((cell, pool));
            }
            self.dropped
                .extend(contents.parts.into_iter().map(|part| (cell, part)));
        }
        if self.generator.is_none() {
            self.sections
                .entry(chunk)
                .or_insert_with(|| Box::new(Cells::filled(0)))
                .set(local(cell), material);
        } else if before != material {
            // A shape-only edit keeps the material's inherited or explicit binding.
            if self.base(cell) == material {
                let old = self.edits.remove(&cell);
                self.override_count(cell, old.is_some(), false);
            } else {
                let old = self.edits.insert(cell, material);
                self.override_count(cell, old.is_some(), true);
            }
        }
        // A resident page without a buffer was entirely air before this write.
        if material != 0 && self.resident.contains(&chunk) {
            self.sections
                .entry(chunk)
                .or_insert_with(|| Box::new(Cells::filled(0)));
        }
        if let Some(cells) = self.sections.get_mut(&chunk) {
            cells.set(local(cell), material);
        }
        self.invalidate_paint_cell(cell);
        self.write_shape(cell, shape);
        self.dirty_sample(cell);
        true
    }

    /// Registers `cell` as observed by `paint_preview` so any subsequent block
    /// replacement invalidates the previewed version without allocating version
    /// entries for untouched terrain.
    pub fn watch_paint_cell(&mut self, cell: [i32; 3]) {
        const MAX_WATCHED: usize = 65_536;
        if self.paint_watched.len() >= MAX_WATCHED && !self.paint_watched.contains(&cell) {
            self.paint_watched.clear();
        }
        self.paint_watched.insert(cell);
    }

    /// Clears any cosmetic paint on `cell` and bumps its monotonic paint version
    /// only when the cell was painted or watched by a preview.
    fn invalidate_paint_cell(&mut self, cell: [i32; 3]) {
        let had_tint = self.paint_tints.remove(&cell).is_some();
        if had_tint || self.paint_versions.contains_key(&cell) || self.paint_watched.contains(&cell)
        {
            let entry = self.paint_versions.entry(cell).or_insert(0);
            *entry = entry.saturating_add(1);
        }
    }

    #[cfg(test)]
    pub fn paint_versions_len(&self) -> usize {
        self.paint_versions.len()
    }

    /// Reads a cell's cosmetic tint (quantized sRGB), if painted.
    pub fn paint_tint_rgb8(&self, cell: [i32; 3]) -> Option<[u8; 3]> {
        self.paint_tints.get(&cell).copied()
    }

    /// Monotonic per-cell paint version (0 if never painted).
    pub fn paint_version(&self, cell: [i32; 3]) -> u64 {
        self.paint_versions.get(&cell).copied().unwrap_or(0)
    }

    pub fn paint_tints_map(&self) -> &BTreeMap<[i32; 3], [u8; 3]> {
        &self.paint_tints
    }

    pub fn has_paint_tints(&self) -> bool {
        !self.paint_tints.is_empty()
    }

    /// Drains tiles needing visual-only cosmetic paint remesh.
    pub fn take_paint_dirty_tiles(&mut self) -> Vec<([i32; 3], u8)> {
        std::mem::take(&mut self.paint_dirty_tiles)
            .into_iter()
            .collect()
    }

    /// Applies or clears a non-destructive cosmetic tint on an existing solid
    /// cube cell without touching geometry, colliders, ticks or navmesh.
    pub fn set_paint_tint(
        &mut self,
        cell: [i32; 3],
        color: Option<[u8; 3]>,
        expected_version: Option<u64>,
    ) -> Result<u64, String> {
        if !self.contains(cell) {
            return Err("Cell is outside the world bounds: paint inside the terrain".into());
        }
        if self.get(cell) == 0 {
            return Err("Cannot paint empty air: target an occupied solid voxel".into());
        }
        if self.contents.contains_key(&cell) {
            return Err("Cannot cosmetically paint a carved cell: target plain solid cubes".into());
        }
        if self.shape_at(cell) != Shape::Cube {
            return Err("Cannot cosmetically paint a shaped cell: target plain solid cubes".into());
        }
        let current_ver = self.paint_version(cell);
        if let Some(expected) = expected_version
            && current_ver != expected
        {
            return Err(format!(
                "Stale paint version at {cell:?} (expected {expected}, got {current_ver}): re-preview before applying"
            ));
        }
        let next_ver = current_ver + 1;
        match color {
            Some(rgb) => {
                self.paint_tints.insert(cell, rgb);
            }
            None => {
                self.paint_tints.remove(&cell);
            }
        }
        self.paint_versions.insert(cell, next_ver);
        if let Some(observed) = self.watched_edits.get_mut(&cell) {
            *observed = observed.wrapping_add(1);
        }
        let chunk = cell.map(|c| c.div_euclid(SECTION));
        let tile = cell.map(|c| c.rem_euclid(SECTION) / TILE);
        let bit = 1u8 << ((tile[2] * 2 + tile[1]) * 2 + tile[0]);
        *self.paint_dirty_tiles.entry(chunk).or_default() |= bit;
        // Mark LAN sync section and LOD cache without touching collision/nav/ticks.
        self.edited.insert(chunk);
        let at = [0, 1, 2].map(|a| cell[a] - self.min[a]);
        self.lod.invalidate(at);
        Ok(next_ver)
    }

    /// A carved cell's host subcells and parts.
    pub fn contents(&self, cell: [i32; 3]) -> Option<&Contents> {
        self.contents.get(&cell)
    }

    /// Every carved cell's contents, in cell order.
    pub fn contents_iter(&self) -> impl Iterator<Item = ([i32; 3], &Contents)> {
        self.contents
            .iter()
            .map(|(&cell, contents)| (cell, contents))
    }

    /// The next fresh part id this grid will hand out.
    pub fn next_part_id(&self) -> PartId {
        self.next_part
    }

    /// Whether any carved cell in this grid holds a part with `id`.
    pub fn contains_part(&self, id: PartId) -> bool {
        self.contents
            .values()
            .any(|contents| contents.parts.iter().any(|part| part.id == id))
    }

    /// Whether any cell is carved.
    pub fn has_contents(&self) -> bool {
        !self.contents.is_empty()
    }

    /// Parts whose host was replaced or removed since the last call.
    pub fn take_dropped(&mut self) -> Vec<([i32; 3], Part)> {
        std::mem::take(&mut self.dropped)
    }

    /// Water lost when a carved cell holding it was written over, each
    /// listed once.
    pub fn take_spilled(&mut self) -> Vec<([i32; 3], Pool)> {
        std::mem::take(&mut self.spilled)
    }

    /// How much of the cell is solid, host and parts, 0 to 1.
    pub fn filled_fraction(&self, cell: [i32; 3]) -> f32 {
        let block = self.get(cell);
        if block == 0 {
            return 0.0;
        }
        self.solid_fraction(cell, block)
    }

    pub(crate) fn solid_fraction(&self, cell: [i32; 3], block: Block) -> f32 {
        let shape = self.shape_of(cell, block);
        if let Shape::Defined(_) = shape {
            return self.geometry(block, shape).expect("resolved model").volume;
        }
        shape.volume().unwrap_or_else(|| {
            self.contents
                .get(&cell)
                .map_or(0.0, |contents| contents.filled().fraction())
        })
    }

    /// The subcells of a solid cell its block fills, carving included.
    fn host_mask(&self, cell: [i32; 3]) -> Result<Mask, String> {
        if self.get(cell) == 0 {
            return Err("there's no block there to carve".into());
        }
        if let Some(contents) = self.contents.get(&cell) {
            return Ok(contents.host);
        }
        let shape = self.shape_at(cell);
        if matches!(shape, Shape::Defined(_)) {
            return self
                .geometry(self.get(cell), shape)
                .and_then(|g| g.mask)
                .ok_or_else(|| {
                    "This analytic shape has no exact eighth-cell mask: choose a box shape before carving".into()
                });
        }
        Mask::of_shape(shape)
            .ok_or_else(|| "a ramp's slope can't be carved; reshape it first".into())
    }

    fn check(&self, cell: [i32; 3], expected: Option<u64>) -> Result<(), String> {
        let now = self
            .contents
            .get(&cell)
            .map_or(0, |contents| contents.revision);
        match expected {
            Some(expected) if expected != now => {
                Err("that cell changed since it was picked; pick it again".into())
            }
            _ => Ok(()),
        }
    }

    /// Writes a carved cell's contents, or turns it back into a plain cell
    /// when nothing is carved and nothing sits in it.
    fn store_contents(&mut self, cell: [i32; 3], contents: Contents) {
        self.store_contents_at(cell, contents, true);
    }

    /// Lays water into a carved cell as it moves between cells. The
    /// cell's revision stays, so a pick made before still holds: its host
    /// and parts didn't change.
    pub fn set_water(&mut self, cell: [i32; 3], water: Option<Pool>) {
        let Some(mut contents) = self.contents.get(&cell).cloned() else {
            return;
        };
        debug_assert!(water.is_none_or(|pool| !pool.wet.overlaps(&contents.filled())));
        if contents.water == water {
            return;
        }
        contents.water = water;
        self.store_contents_at(cell, contents, false);
    }

    /// How many cells are carved.
    pub fn carved_cells(&self) -> usize {
        self.contents.len()
    }

    fn store_contents_at(&mut self, cell: [i32; 3], mut contents: Contents, bump: bool) {
        self.invalidate_paint_cell(cell);
        self.dirty_sample(cell);
        let block = self.get(cell);
        if contents.parts.is_empty()
            && contents.water.is_none()
            && let Some(model) = self.solids.get(&block)
            && model.solid.geometry(model.facing).mask == Some(contents.host)
        {
            self.contents.remove(&cell);
            self.write_shape(cell, None);
            return;
        }
        if contents.parts.is_empty()
            && contents.water.is_none()
            && (!contents.refill_cube || contents.host.is_full())
            && let Some(shape) = [Shape::Cube, Shape::Slab, Shape::TopSlab, Shape::Post]
                .into_iter()
                .chain(crate::shape::Facing::all().map(Shape::Stair))
                .find(|&shape| Mask::of_shape(shape) == Some(contents.host))
        {
            self.contents.remove(&cell);
            // Back to what the block draws as by itself, or the shape it
            // matches.
            let own = self
                .block_shapes
                .get(&self.get(cell))
                .copied()
                .unwrap_or_default();
            self.write_shape(cell, (shape != own).then_some(shape));
            return;
        }
        if bump {
            contents.revision = self.revision;
        }
        self.contents.insert(cell, contents);
        self.write_shape(cell, Some(Shape::Carved));
    }

    /// Lifts a carved cell's contents out without dropping its parts, for
    /// a cell that leaves whole, into a fragment.
    pub fn take_contents(&mut self, cell: [i32; 3]) -> Option<Contents> {
        self.contents.remove(&cell)
    }

    /// Sets carved contents taken from another grid into a solid `cell`,
    /// keeping the parts' ids; later parts here get ids past them.
    pub fn put_contents(&mut self, cell: [i32; 3], contents: Contents) {
        if self.get(cell) == 0 {
            return;
        }
        if let Some(last) = contents.parts.iter().map(|part| part.id).max() {
            self.next_part = self.next_part.max(last + 1);
        }
        self.store_contents(cell, contents);
    }

    fn contents_for(&self, cell: [i32; 3]) -> Result<Contents, String> {
        Ok(match self.contents.get(&cell) {
            Some(contents) => contents.clone(),
            None => Contents {
                host: self.host_mask(cell)?,
                refill_cube: self.shape_at(cell) == Shape::Cube,
                parts: Vec::new(),
                water: None,
                revision: 0,
            },
        })
    }

    /// A saved or synced carved cell, checked against this grid: the cell
    /// is solid, masks are disjoint and the parts' blocks exist.
    fn check_saved(&self, saved: &SavedContents, palette_len: Block) -> Result<Contents, String> {
        if !self.contains(saved.cell) || self.get(saved.cell) == 0 {
            return Err("its cell isn't solid".into());
        }
        Self::decode_contents(saved, palette_len)
    }

    fn decode_contents(saved: &SavedContents, palette_len: Block) -> Result<Contents, String> {
        if saved.parts.len() > MAX_PARTS {
            return Err(format!("more than {MAX_PARTS} parts"));
        }
        let contents = Contents {
            host: Mask(saved.host),
            refill_cube: saved.refill_cube,
            parts: saved
                .parts
                .iter()
                .map(|&(id, block, mask)| Part {
                    id,
                    block,
                    mask: Mask(mask),
                })
                .collect(),
            water: saved.water.map(|(family, wet)| Pool {
                family,
                wet: Mask(wet),
            }),
            revision: 0,
        };
        let mut taken = contents.host;
        let mut ids = BTreeSet::new();
        for part in &contents.parts {
            if part.id == 0
                || !ids.insert(part.id)
                || part.block == 0
                || part.block > palette_len
                || part.mask.is_empty()
                || part.mask.overlaps(&taken)
            {
                return Err("a part is invalid".into());
            }
            taken = taken.or(part.mask);
        }
        if contents.host.is_empty() || (contents.host.is_full() && contents.parts.is_empty()) {
            return Err("nothing is carved".into());
        }
        if let Some(pool) = contents.water {
            let mut settled = contents.clone();
            settled.settle(contents.free())?;
            if pool.family == 0
                || pool.family > palette_len
                || pool.wet.is_empty()
                || pool.wet.overlaps(&taken)
                || settled.water != contents.water
            {
                return Err("its water is invalid".into());
            }
        }
        Ok(contents)
    }

    /// Cuts `region` out of a solid cell's block. The block keeps its id and
    /// whatever sits in the cell stays; cutting away all of it empties the
    /// cell. Refused where a part sits, or when parts would be left with
    /// nothing holding them.
    pub fn carve(
        &mut self,
        cell: [i32; 3],
        region: Mask,
        expected: Option<u64>,
    ) -> Result<bool, String> {
        self.check(cell, expected)?;
        let mut contents = self.contents_for(cell)?;
        if contents
            .parts
            .iter()
            .any(|part| part.mask.overlaps(&region))
        {
            return Err("a part sits there; take it out first".into());
        }
        let host = contents.host.without(region);
        if host == contents.host {
            return Ok(false);
        }
        if host.is_empty() {
            if !contents.parts.is_empty() {
                return Err("leave some of the block to hold what's set in it".into());
            }
            if contents.water.is_some() {
                return Err("the water in it would spill; drain it first".into());
            }
            return Ok(self.set(cell, 0));
        }
        let before = contents.free();
        contents.host = host;
        contents.settle(before)?;
        self.store_contents(cell, contents);
        Ok(true)
    }

    /// Gives `region` back to a carved cell's block, as undoing a carve
    /// does. Refused where a part sits.
    pub fn fill(
        &mut self,
        cell: [i32; 3],
        region: Mask,
        expected: Option<u64>,
    ) -> Result<bool, String> {
        self.check(cell, expected)?;
        let Some(mut contents) = self.contents.get(&cell).cloned() else {
            return Ok(false);
        };
        if contents
            .parts
            .iter()
            .any(|part| part.mask.overlaps(&region))
        {
            return Err("a part sits there; take it out first".into());
        }
        let host = contents.host.or(region);
        if host == contents.host {
            return Ok(false);
        }
        let before = contents.free();
        contents.host = host;
        contents.settle(before)?;
        self.store_contents(cell, contents);
        Ok(true)
    }

    /// Sets a part of `block` into the free subcells `region` of a solid
    /// cell. Whether that block may sit in this host is the registry's
    /// rule, checked before this; this checks the fit. The new part's id is
    /// one the world hasn't used before.
    pub fn place_part(
        &mut self,
        cell: [i32; 3],
        block: Block,
        region: Mask,
        expected: Option<u64>,
    ) -> Result<PartId, String> {
        self.check(cell, expected)?;
        if block == 0 || block == KEEP {
            return Err("a part needs a block".into());
        }
        if region.is_empty() {
            return Err("a part needs room to fill".into());
        }
        let mut contents = self.contents_for(cell)?;
        if contents.parts.len() >= MAX_PARTS {
            return Err(format!("a cell holds at most {MAX_PARTS} parts"));
        }
        if region.overlaps(&contents.filled()) {
            return Err("it doesn't fit: carve room for it first".into());
        }
        let before = contents.free();
        contents.parts.push(Part {
            id: self.next_part,
            block,
            mask: region,
        });
        contents.settle(before)?;
        let id = self.next_part;
        if id >= 9_007_199_254_740_991 {
            return Err("No part IDs left: use a new world".into());
        }
        self.next_part += 1;
        self.store_contents(cell, contents);
        Ok(id)
    }

    /// Takes one part out, leaving the host and any other part as they are.
    pub fn remove_part(
        &mut self,
        cell: [i32; 3],
        id: PartId,
        expected: Option<u64>,
    ) -> Result<Part, String> {
        self.check(cell, expected)?;
        let mut contents = self
            .contents
            .get(&cell)
            .cloned()
            .ok_or("nothing is set in that cell")?;
        let at = contents
            .parts
            .iter()
            .position(|part| part.id == id)
            .ok_or("that part isn't there any more; pick it again")?;
        let before = contents.free();
        let part = contents.parts.remove(at);
        contents.settle(before)?;
        self.store_contents(cell, contents);
        Ok(part)
    }

    /// Breaks one part out of its cell: it goes the way a part whose host
    /// went does, into the dropped list.
    pub fn break_part(
        &mut self,
        cell: [i32; 3],
        id: PartId,
        expected: Option<u64>,
    ) -> Result<(), String> {
        let part = self.remove_part(cell, id, expected)?;
        self.dropped.push((cell, part));
        Ok(())
    }

    /// Pours `amount` subcells of a fluid into the pocket of free room at
    /// `sub`, where it settles to the bottom. Refused if the pocket can't
    /// hold it all or holds another fluid. Answers the cell's whole volume.
    pub fn pour(
        &mut self,
        cell: [i32; 3],
        sub: [u8; 3],
        family: Block,
        amount: u32,
        expected: Option<u64>,
    ) -> Result<u32, String> {
        self.check(cell, expected)?;
        if family == 0 || family == KEEP || amount == 0 {
            return Err("pour some fluid".into());
        }
        let mut contents = self
            .contents
            .get(&cell)
            .cloned()
            .ok_or("carve room for it first")?;
        let pocket = pocket_at(&contents, sub)?;
        let wet = contents.water.map_or(Mask::EMPTY, |pool| pool.wet);
        if contents.water.is_some_and(|pool| pool.family != family) {
            return Err("another fluid is in it".into());
        }
        let held = wet.and(pocket).count();
        if held + amount > pocket.count() {
            return Err(format!("that pocket holds {} more", pocket.count() - held));
        }
        contents.water = Some(Pool {
            family,
            wet: wet.without(pocket).or(pocket.lowest(held + amount)),
        });
        let volume = contents.volume();
        self.store_contents(cell, contents);
        Ok(volume)
    }

    /// Takes all the water out of the pocket at `sub`: its fluid and how
    /// many subcells it filled.
    pub fn drain(
        &mut self,
        cell: [i32; 3],
        sub: [u8; 3],
        expected: Option<u64>,
    ) -> Result<(Block, u32), String> {
        self.check(cell, expected)?;
        let mut contents = self
            .contents
            .get(&cell)
            .cloned()
            .ok_or("there's no water in that cell")?;
        let pocket = pocket_at(&contents, sub)?;
        let pool = contents.water.ok_or("there's no water in that cell")?;
        let taken = pool.wet.and(pocket).count();
        if taken == 0 {
            return Err("that pocket is dry".into());
        }
        let wet = pool.wet.without(pocket);
        contents.water = (!wet.is_empty()).then_some(Pool { wet, ..pool });
        self.store_contents(cell, contents);
        Ok((pool.family, taken))
    }

    /// The first carved cell from `lo` to `hi` (inclusive) that holds water.
    pub fn wet_in(&self, lo: [i32; 3], hi: [i32; 3]) -> Option<[i32; 3]> {
        let inside = |cell: &[i32; 3]| (0..3).all(|a| (lo[a]..=hi[a]).contains(&cell[a]));
        let (&first, contents) = self.contents.first_key_value()?;
        if contents.water.is_some() && inside(&first) {
            return Some(first);
        }
        if lo == hi {
            return self.contents.get(&lo)?.water.map(|_| lo);
        }
        if (0..3).any(|a| lo[a] > hi[a]) {
            return None;
        }
        // Lexicographic bounds skip distant keys but still include other y and z rows.
        self.contents
            .range(lo..=hi)
            .find(|(cell, contents)| contents.water.is_some() && inside(cell))
            .map(|(&cell, _)| cell)
    }

    /// Changes one part's block or state (a lamp switched on), keeping its
    /// id and room.
    pub fn set_part_block(
        &mut self,
        cell: [i32; 3],
        id: PartId,
        block: Block,
        expected: Option<u64>,
    ) -> Result<bool, String> {
        self.check(cell, expected)?;
        if block == 0 || block == KEEP {
            return Err("a part needs a block".into());
        }
        let mut contents = self
            .contents
            .get(&cell)
            .cloned()
            .ok_or("nothing is set in that cell")?;
        let part = contents
            .parts
            .iter_mut()
            .find(|part| part.id == id)
            .ok_or("that part isn't there any more; pick it again")?;
        if part.block == block {
            return Ok(false);
        }
        part.block = block;
        self.store_contents(cell, contents);
        Ok(true)
    }

    /// Frees a section that has gone back to air.
    pub fn prune(&mut self, chunk: [i32; 3]) {
        if self
            .sections
            .get(&chunk)
            .is_some_and(|cells| cells.is_uniform(0))
        {
            self.sections.remove(&chunk);
        }
    }

    /// The graph's cubic page for a section: section `[x, y, z]` is page
    /// `[x, y, z]`, below zero as much as above.
    fn graph_page(&self, chunk: SectionAddress) -> Option<std::sync::Arc<Vec<Block>>> {
        self.cached_graph_page(chunk)
            .or_else(|| self.generate_graph_page(chunk))
    }

    fn cached_graph_page(&self, chunk: SectionAddress) -> Option<std::sync::Arc<Vec<Block>>> {
        self.graph_pages.lock().unwrap().get(&chunk).cloned()
    }

    fn generate_graph_page(&self, chunk: SectionAddress) -> Option<std::sync::Arc<Vec<Block>>> {
        let graph = self.graph.as_ref()?;
        let (_, seed) = self.generator.as_ref()?;
        // A graph that cannot make pages was refused when it was loaded.
        let blocks = graph
            .page(crate::worldgen::seed32(*seed), chunk)
            .map_or_else(|_| Vec::new(), |p| p.blocks);
        let air = blocks.iter().all(|b| *b == 0);
        let page = std::sync::Arc::new(if air { Vec::new() } else { blocks });
        let mut pages = self.graph_pages.lock().unwrap();
        if pages.len() >= GRAPH_PAGES {
            // Evict away from the active face halo, even on the negative frontier.
            let victim = *pages
                .keys()
                .find(|p| (0..3).any(|a| p[a].abs_diff(chunk[a]) > 2))
                .unwrap();
            pages.remove(&victim);
        }
        pages.insert(chunk, page.clone());
        Some(page)
    }

    /// An infinite world's generated column at x and z, from the cache when
    /// it holds one.
    pub(crate) fn infinite_column(&self, x: i32, z: i32) -> Option<crate::worldgen::Column> {
        let (_, seed) = self.generator.as_ref()?;
        let wg = self.worldgen.as_ref()?;
        let address = [x, z];
        if let Some(column) = self.columns.lock().unwrap().get(&address) {
            return Some(*column);
        }
        let seed = crate::worldgen::seed32(*seed);
        let column = crate::worldgen::column(
            wg,
            seed,
            x,
            z,
            &|name| {
                self.block_ids
                    .get(name)
                    .copied()
                    .unwrap_or_else(|| crate::worldgen::builtin_id(name))
            },
            &|x, z| wg.column_height(seed, x, z),
        );
        let mut columns = self.columns.lock().unwrap();
        if columns.len() >= crate::worldgen::COLUMN_CACHE {
            columns.pop_first();
        }
        columns.insert(address, column);
        Some(column)
    }

    /// The lowest cell the attached graph generates: all of a graph world,
    /// or what is above Highlands land.
    fn graph_from(&self) -> Option<i32> {
        self.graph.as_ref()?;
        match self.generator.as_ref()?.0.as_str() {
            "graph" => Some(i32::MIN),
            "infinite" if self.worldgen.as_ref()?.highlands() => Some(crate::worldgen::LAND),
            _ => None,
        }
    }

    /// Whether the graph generates the sections at this height.
    fn graph_makes(&self, section_y: i32) -> bool {
        self.graph_from()
            .is_some_and(|from| section_y >= from.div_euclid(SECTION))
    }

    fn base(&self, cell: [i32; 3]) -> Block {
        self.generator.as_ref().map_or(0, |(preset, seed)| {
            if self.graph_makes(cell[1].div_euclid(SECTION)) {
                return self
                    .graph_page(cell.map(|c| c.div_euclid(SECTION)))
                    .and_then(|page| page.get(local(cell)).copied())
                    .unwrap_or(0);
            }
            if preset == "infinite" {
                return self
                    .infinite_column(cell[0], cell[2])
                    .map_or(0, |column| column.sample(cell[1]));
            }
            crate::terrain::sample(self.size, preset, *seed, cell)
        })
    }

    /// Attach the infinite config after `stream("infinite", seed)`.
    pub fn set_worldgen(&mut self, wg: crate::worldgen::Worldgen) {
        self.worldgen = Some(wg);
        self.columns.get_mut().unwrap().clear();
    }

    pub(crate) fn active_preset(&self) -> Option<&str> {
        self.generator.as_ref().map(|(preset, _)| preset.as_str())
    }

    /// The seed a streamed world generates with.
    pub fn seed(&self) -> Option<i64> {
        self.generator.as_ref().map(|(_, seed)| *seed)
    }

    /// The graph that generates here, grown from this grid's seed.
    pub fn graph(&self) -> Option<&std::sync::Arc<crate::graphgen::Graph>> {
        self.graph.as_ref()
    }

    pub fn set_graph(&mut self, graph: std::sync::Arc<crate::graphgen::Graph>) {
        self.graph = Some(graph);
        self.graph_pages.get_mut().unwrap().clear();
        self.graph_occupied.get_mut().unwrap().clear();
        self.graph_tops.get_mut().unwrap().clear();
    }

    /// Registry names for infinite sampling; built-ins fill the gaps.
    pub fn set_block_ids(&mut self, ids: BTreeMap<String, Block>) {
        self.block_ids = ids;
        self.columns.get_mut().unwrap().clear();
    }

    pub fn stream(&mut self, preset: &str, seed: i64) {
        self.clear();
        self.generator = Some((preset.to_string(), seed));
    }

    /// A query may read finite data or a fully loaded page, never its generator.
    pub fn resident_at(&self, cell: [i32; 3]) -> bool {
        self.generator.is_none() || self.resident.contains(&cell.map(|c| c.div_euclid(SECTION)))
    }

    pub(crate) fn loaded_pages(&self) -> impl Iterator<Item = SectionAddress> + '_ {
        self.resident.iter().copied()
    }

    pub fn resident_pages(&self) -> usize {
        self.resident
            .union(&self.sections.keys().copied().collect())
            .count()
    }

    pub fn load_page(&mut self, chunk: [i32; 3]) {
        if self.slot(chunk).is_none() || self.resident.contains(&chunk) {
            return;
        }
        let mut cells = vec![0 as Block; SECTION_CELLS];
        let cubic = self
            .graph_makes(chunk[1])
            .then(|| self.graph_page(chunk))
            .flatten();
        if let Some(page) = cubic {
            if !page.is_empty() {
                cells.copy_from_slice(&page);
            }
            self.graph_pages.get_mut().unwrap().remove(&chunk);
            self.lay_edits(chunk, &mut cells);
        } else if let (Some((preset, seed)), Some(wg)) = (&self.generator, &self.worldgen)
            && preset == "infinite"
        {
            // One bulk fill beats 32k canonical samples; sparse edits land
            // on top, exactly as `get` would answer them.
            let seed = *seed;
            let wg = wg.clone();
            let ids = self.block_ids.clone();
            crate::worldgen::fill_infinite_page_cached(
                &wg,
                &|name| {
                    ids.get(name)
                        .copied()
                        .unwrap_or_else(|| crate::worldgen::builtin_id(name))
                },
                seed,
                chunk,
                (&mut cells[..]).try_into().unwrap(),
                &mut self.columns.lock().unwrap(),
            );
            self.lay_edits(chunk, &mut cells);
        } else {
            for z in 0..SECTION {
                for y in 0..SECTION {
                    for x in 0..SECTION {
                        let cell = [
                            chunk[0] * SECTION + x,
                            chunk[1] * SECTION + y,
                            chunk[2] * SECTION + z,
                        ];
                        cells[local(cell)] = self.get(cell);
                    }
                }
            }
        }
        self.resident.insert(chunk);
        if self.walk_edits.is_some() {
            self.walk_pages.insert(chunk);
            if self.walk_pages.len() > 512 {
                self.walk_edits = None;
                self.walk_pages.clear();
            }
        }
        if cells.iter().any(|m| *m != 0) {
            self.sections
                .insert(chunk, Box::new(Cells::from_cells(&cells)));
        }
    }

    /// Sparse edits over a freshly generated page, exactly as `get` answers them.
    fn lay_edits(&self, chunk: SectionAddress, cells: &mut [Block]) {
        let lo = chunk.map(|c| c * SECTION);
        let hi = lo.map(|c| c + SECTION);
        for (cell, material) in self.edits.range(lo..[hi[0], hi[1], hi[2]]) {
            if (0..3).all(|a| (lo[a]..hi[a]).contains(&cell[a])) {
                cells[local(*cell)] = *material;
            }
        }
    }

    pub fn retain_pages(&mut self, pages: &BTreeSet<[i32; 3]>) {
        // Nonprocedural sections are authoritative, so residency cannot evict them.
        if self.generator.is_none() {
            return;
        }
        self.sections.retain(|c, _| pages.contains(c));
        if self.walk_edits.is_some() {
            self.walk_pages.extend(self.resident.difference(pages));
        }
        self.resident.retain(|c| pages.contains(c));
        // Evict by location before the ordered map fills and churns its west edge.
        let columns = self.columns.get_mut().unwrap();
        if columns.len() > 3 * crate::worldgen::COLUMN_CACHE / 4 {
            let keep: BTreeSet<_> = pages.iter().map(|p| [p[0], p[2]]).collect();
            columns.retain(|p, _| keep.contains(&p.map(|v| v.div_euclid(SECTION))));
        }
    }

    pub fn solid_cells(&self) -> Vec<([i32; 3], Block)> {
        let mut out = Vec::new();
        for (&chunk, data) in &self.sections {
            for (i, material) in data.unpack().into_iter().enumerate() {
                if material != 0 {
                    out.push((decoded_cell(chunk, i, SECTION), material));
                }
            }
        }
        out
    }

    pub fn snapshot(&self) -> Snapshot {
        let pages = if self.generator.is_some() {
            save_runs::streamed(self)
        } else {
            self.sections
                .iter()
                .map(|(&chunk, data)| Page {
                    chunk,
                    runs: save_runs::dense(&data.unpack()),
                })
                .collect()
        };
        Snapshot {
            page_size: SECTION,
            min: self.min,
            size: self.size,
            generator: self.generator.clone(),
            pages,
            shapes: self
                .shapes
                .iter()
                .filter(|(_, s)| **s != Shape::Carved)
                .map(|(&c, s)| (c, override_name(*s)))
                .collect(),
            densities: self.densities.iter().map(|(&c, &d)| (c, d)).collect(),
            carved: self
                .contents
                .iter()
                .map(|(&cell, contents)| SavedContents::of(cell, contents))
                .collect(),
            next_part: self.next_part,
            sources: self.sources.iter().map(|(&c, &id)| (c, id)).collect(),
            next_source: self.next_source,
            paint_tints: self
                .paint_tints
                .iter()
                .map(|(&cell, &rgb)| (cell, rgb))
                .collect(),
            paint_versions: self
                .paint_versions
                .iter()
                .map(|(&cell, &ver)| (cell, ver))
                .collect(),
        }
    }

    pub fn restore(snapshot: Snapshot, palette_len: Block) -> Result<Self, String> {
        Self::restore_inner(snapshot, palette_len, None, None)
    }

    pub(crate) fn restore_for(snapshot: Snapshot, world: &crate::World) -> Result<Self, String> {
        Self::restore_generated(snapshot, world, None)
    }

    pub(crate) fn restore_generated(
        snapshot: Snapshot,
        world: &crate::World,
        graph: Option<std::sync::Arc<crate::graphgen::Graph>>,
    ) -> Result<Self, String> {
        let grid = Self::restore_inner(snapshot, world.palette.len(), Some(&world.grid), graph)?;
        grid.check_source_bindings(&crate::water::Levels::new(&world.registry))?;
        Ok(grid)
    }

    fn restore_inner(
        snapshot: Snapshot,
        palette_len: Block,
        source: Option<&Grid>,
        graph: Option<std::sync::Arc<crate::graphgen::Graph>>,
    ) -> Result<Self, String> {
        if snapshot.page_size != SECTION {
            return Err("unsupported voxel checkpoint page size".into());
        }
        let page_cells = SECTION_CELLS;
        if snapshot.size.iter().any(|s| *s <= 0 || *s > 1048576)
            || snapshot
                .min
                .iter()
                .any(|m| m.rem_euclid(SECTION) != 0 || m.unsigned_abs() > MAX_MIN as u32)
            || snapshot.pages.len() > 262144
            || snapshot.densities.len() > 4194304
        {
            return Err("invalid voxel checkpoint bounds".into());
        }
        let mut grid = Grid::with_bounds(snapshot.min, snapshot.size);
        if let Some((preset, seed)) = snapshot.generator {
            if !crate::terrain::PRESETS.contains(&preset.as_str()) {
                return Err("unknown checkpoint generator".into());
            }
            grid.stream(&preset, seed);
        }
        if let Some(source) = source {
            grid.block_shapes = source.block_shapes.clone();
            grid.solids = source.solids.clone();
            grid.passable = source.passable.clone();
            grid.graph = graph.or_else(|| source.graph.clone());
            grid.worldgen = source.worldgen.clone();
            grid.block_ids = source.block_ids.clone();
        }
        let keep = KEEP;
        let mut written = 0usize;
        let mut seen = BTreeSet::new();
        for page in snapshot.pages {
            if grid.slot(page.chunk).is_none()
                || !seen.insert(page.chunk)
                || page.runs.len() > page_cells
            {
                return Err("invalid checkpoint page".into());
            }
            let mut offset = 0usize;
            for (count, material) in page.runs {
                let count = count as usize;
                if count == 0
                    || offset + count > page_cells
                    || (material != keep && material > palette_len)
                    || (material == keep && grid.generator.is_none())
                {
                    return Err("invalid checkpoint page run".into());
                }
                if material != keep {
                    for i in offset..offset + count {
                        let cell = decoded_cell(page.chunk, i, SECTION);
                        if !grid.contains(cell) {
                            if material != 0 {
                                return Err("non-air checkpoint padding".into());
                            }
                            continue;
                        }
                        written += 1;
                        if written > 4194304 {
                            return Err("voxel checkpoint edit budget exceeded".into());
                        }
                        if grid.generator.is_some() {
                            // The generator is attached after restore, so
                            // `set` can't tell a dug cell from the air it
                            // would compare against: keep the edit as saved.
                            grid.edits.insert(cell, material);
                            grid.override_count(cell, false, true);
                        } else {
                            grid.set(cell, material);
                        }
                    }
                }
                offset += count;
            }
            if offset != page_cells {
                return Err("incomplete checkpoint page".into());
            }
        }
        seen.clear();
        for (cell, shape) in snapshot.shapes {
            let shape = parse_override(&shape)?;
            if !seen.insert(cell) || !grid.contains(cell) || grid.get(cell) == 0 {
                return Err("invalid checkpoint shape".into());
            }
            // Material overrides were restored from the page runs, including values equal to base.
            grid.write_shape(cell, shape);
            grid.dirty_sample(cell);
        }
        for (cell, density) in snapshot.densities {
            if !seen.insert(cell)
                || !grid.contains(cell)
                || density == 0
                || density.unsigned_abs() > 256
                || grid.shape_at(cell) != Shape::Cube
            {
                return Err("invalid checkpoint density".into());
            }
            if (density < 0) != (grid.get(cell) != 0) {
                return Err("checkpoint density/material disagree".into());
            }
            grid.set_density(cell, density, grid.get(cell));
        }
        if snapshot.carved.len() > 1_048_576 {
            return Err("too many carved cells in the checkpoint".into());
        }
        let mut ids = BTreeSet::new();
        for saved in &snapshot.carved {
            if !seen.insert(saved.cell) {
                return Err("Conflicting checkpoint shapes: restore a valid checkpoint".into());
            }
            let contents = grid
                .check_saved(saved, palette_len)
                .map_err(|why| format!("invalid checkpoint carving: {why}"))?;
            for part in &contents.parts {
                if part.id >= snapshot.next_part || !ids.insert(part.id) {
                    return Err("invalid checkpoint part ids".into());
                }
            }
            grid.store_contents(saved.cell, contents);
        }
        if !(1..=9_007_199_254_740_991).contains(&snapshot.next_part) {
            return Err("Invalid part counter: restore a valid checkpoint".into());
        }
        grid.next_part = snapshot.next_part;
        grid.next_source = snapshot.next_source;
        if !(1..=9_007_199_254_740_991).contains(&grid.next_source) {
            return Err("Invalid source counter: restore a valid checkpoint".into());
        }
        let mut source_ids = BTreeSet::new();
        for (cell, id) in snapshot.sources {
            if !grid.contains(cell)
                || id == 0
                || id >= grid.next_source
                || !source_ids.insert(id)
                || (grid.generator.is_some() && !grid.edits.contains_key(&cell))
                || grid.sources.insert(cell, id).is_some()
            {
                return Err("Invalid source ID or cell: restore a valid checkpoint".into());
            }
        }
        seen.clear();
        for (cell, rgb) in snapshot.paint_tints {
            if !seen.insert(cell)
                || !grid.contains(cell)
                || grid.get(cell) == 0
                || grid.shape_at(cell) != Shape::Cube
            {
                return Err("Invalid checkpoint tint: paint an occupied plain cube once".into());
            }
            grid.paint_tints.insert(cell, rgb);
            grid.paint_versions.entry(cell).or_insert(1);
        }
        seen.clear();
        for (cell, ver) in snapshot.paint_versions {
            if !seen.insert(cell)
                || !grid.contains(cell)
                || !(1..=9_007_199_254_740_991).contains(&ver)
            {
                return Err(
                    "Invalid checkpoint paint version: restore a valid cell revision".into(),
                );
            }
            let entry = grid.paint_versions.entry(cell).or_insert(0);
            *entry = (*entry).max(ver);
        }
        if grid.generator.is_none() {
            grid.mark_all_dirty();
        }
        Ok(grid)
    }

    /// What differs from `base`, the same world freshly generated: the
    /// regions a `.blockworld` keeps.
    pub fn edit_regions(&self, base: &Grid) -> crate::blockworld::Regions {
        use crate::blockworld::{Regions, runs};
        let chunk_of = |c: &[i32; 3]| c.map(|v| v.div_euclid(SECTION));
        let mut chunks: BTreeSet<SectionAddress> = self
            .sections
            .keys()
            .chain(base.sections.keys())
            .copied()
            .collect();
        chunks.extend(self.edits.keys().chain(base.edits.keys()).map(chunk_of));
        let mut regions = Regions::default();
        for chunk in chunks {
            let mut cells = vec![KEEP; SECTION_CELLS];
            let mut changed = false;
            for (i, slot) in cells.iter_mut().enumerate() {
                let cell = decoded_cell(chunk, i, SECTION);
                if !self.contains(cell) {
                    continue;
                }
                let now = self.get(cell);
                if now != base.get(cell)
                    || (self.edits.contains_key(&cell) && !base.edits.contains_key(&cell))
                {
                    *slot = now;
                    changed = true;
                }
            }
            if changed {
                regions.pages.push(Page {
                    chunk,
                    runs: runs(&cells),
                });
            }
        }
        let shaped: BTreeSet<[i32; 3]> = self
            .shapes
            .keys()
            .chain(base.shapes.keys())
            .copied()
            .collect();
        for cell in shaped {
            let now = self.shapes.get(&cell).copied();
            if now.as_ref() != base.shapes.get(&cell) && self.get(cell) != 0 {
                regions
                    .shapes
                    .push((cell, now.map_or_else(|| "cube".into(), override_name)));
            }
        }
        for (&cell, &density) in &self.densities {
            if base.densities.get(&cell) != Some(&density) {
                regions.densities.push((cell, density));
            }
        }
        regions
    }

    /// Lays a `.blockworld`'s regions over this (generated) world, answering
    /// how many cells they wrote.
    pub fn apply_regions(
        &mut self,
        regions: &crate::blockworld::Regions,
        palette_len: Block,
    ) -> Result<usize, String> {
        // Check the final host of each shape and density before any mutation.
        let mut hosts = BTreeMap::new();
        let mut shapes = Vec::with_capacity(regions.shapes.len());
        for (cell, name) in &regions.shapes {
            if !self.contains(*cell) || hosts.insert(*cell, None).is_some() {
                return Err(
                    "Invalid or duplicate shape cell: check the world bounds and records".into(),
                );
            }
            shapes.push((*cell, parse_override(name)?));
        }
        for &(cell, density) in &regions.densities {
            if !self.contains(cell)
                || density == 0
                || density.unsigned_abs() > 256
                || hosts.insert(cell, None).is_some()
            {
                return Err(
                    "Invalid or conflicting density: check the world bounds and records".into(),
                );
            }
        }
        let mut seen = BTreeSet::new();
        for page in &regions.pages {
            if self.slot(page.chunk).is_none() || !seen.insert(page.chunk) {
                return Err(
                    "Invalid or duplicate section: check the world bounds and records".into(),
                );
            }
            let mut offset = 0;
            for &(count, material) in &page.runs {
                let end = offset + usize::from(count);
                if count == 0 || end > SECTION_CELLS {
                    return Err("Invalid section run: rebuild the .blockworld".into());
                }
                if material != KEEP {
                    if material > palette_len {
                        return Err(format!(
                            "material {material} is not in the palette: load the matching block set"
                        ));
                    }
                    for i in offset..end {
                        let cell = decoded_cell(page.chunk, i, SECTION);
                        if !self.contains(cell) {
                            return Err(
                                "Edit outside the world: restore the matching bounds".into()
                            );
                        }
                        if let Some(host) = hosts.get_mut(&cell) {
                            *host = Some(material);
                        }
                    }
                }
                offset = end;
            }
            if offset != SECTION_CELLS {
                return Err("Incomplete section: rebuild the .blockworld".into());
            }
        }
        let material = |c| hosts[&c].unwrap_or_else(|| self.get(c));
        if shapes.iter().any(|&(c, _)| material(c) == 0)
            || regions
                .densities
                .iter()
                .any(|&(c, d)| (material(c) != 0) != (d < 0))
        {
            return Err("Shape or density disagrees with its host: rebuild the .blockworld".into());
        }
        let mut written = 0usize;
        for page in &regions.pages {
            let mut offset = 0usize;
            for &(count, material) in &page.runs {
                let count = usize::from(count);
                if material != KEEP {
                    for i in offset..offset + count {
                        let cell = decoded_cell(page.chunk, i, SECTION);
                        self.set_authored(cell, material, None);
                        written += 1;
                    }
                }
                offset += count;
            }
        }
        for (cell, shape) in shapes {
            self.write_cell(cell, self.get(cell), shape);
        }
        for &(cell, density) in &regions.densities {
            self.set_density(cell, density, self.get(cell));
        }
        Ok(written)
    }

    pub fn take_dirty(&mut self) -> Vec<[i32; 3]> {
        self.dirty_tiles.clear();
        self.dirty_bounds = None;
        self.dirty_sites = Some(Vec::new());
        std::mem::take(&mut self.dirty).into_iter().collect()
    }

    pub(crate) fn take_dirty_sites(&mut self) -> Option<Vec<[i32; 3]>> {
        self.dirty_sites.take()
    }

    pub(crate) fn dirty_bounds(&self) -> Option<([i32; 3], [i32; 3])> {
        self.dirty_bounds
    }

    /// The dirty sections, each with the mesh tiles that need redrawing.
    pub fn take_dirty_tiles(&mut self) -> Vec<([i32; 3], u8)> {
        self.dirty_bounds = None;
        self.dirty_sites = Some(Vec::new());
        let mut tiles = std::mem::take(&mut self.dirty_tiles);
        std::mem::take(&mut self.dirty)
            .into_iter()
            .map(|c| (c, tiles.remove(&c).unwrap_or(ALL_TILES)))
            .collect()
    }

    pub fn mark_all_dirty(&mut self) {
        self.dirty_sites = None;
        self.dirty_bounds = Some((self.min, self.max().map(|c| c - 1)));
        let all: Vec<_> = self.section_addresses().collect();
        for chunk in &all {
            self.dirty_tiles.insert(*chunk, ALL_TILES);
        }
        self.dirty.extend(all);
    }

    pub fn clear(&mut self) {
        self.lod = crate::lod::Cache::default();
        self.revision = self.revision.wrapping_add(1);
        self.lod_changes = Some(([0; 3], self.size.map(|s| s - 1)));
        self.sections.clear();
        self.resident.clear();
        self.edits.clear();
        self.authored.clear();
        self.generator = None;
        self.worldgen = None;
        self.graph = None;
        self.graph_pages.get_mut().unwrap().clear();
        self.graph_occupied.get_mut().unwrap().clear();
        self.graph_tops.get_mut().unwrap().clear();
        self.block_ids.clear();
        self.columns.get_mut().unwrap().clear();
        self.shapes.clear();
        self.contents.clear();
        self.dropped.clear();
        self.spilled.clear();
        self.sources.clear();
        self.watched_edits.clear();
        self.densities.clear();
        self.dirty.clear();
        self.dirty_tiles.clear();
        self.dirty_bounds = None;
        self.dirty_sites = Some(Vec::new());
        self.paint_tints.clear();
        self.paint_versions.clear();
        self.paint_watched.clear();
        self.paint_dirty_tiles.clear();
        self.edited.clear();
        self.walk_edits = None;
        self.walk_pages.clear();
    }

    pub(crate) fn take_walk_pages(&mut self) -> BTreeSet<SectionAddress> {
        std::mem::take(&mut self.walk_pages)
    }

    /// The walk clusters written to since the last call, or `None` when
    /// every walk graph must start over. Notes edits from then on.
    pub fn take_walk_edits(&mut self) -> Option<BTreeSet<[i32; 3]>> {
        let taken = self.walk_edits.take();
        self.walk_edits = Some(BTreeSet::new());
        taken
    }

    /// The sections written to since the last call.
    pub fn take_edited(&mut self) -> Vec<SectionAddress> {
        std::mem::take(&mut self.edited).into_iter().collect()
    }

    /// One section as multiplayer sync sends it: every cell's block (`KEEP`
    /// where a streamed world's cell is still generated), shapes and densities.
    pub fn section_record(&self, chunk: SectionAddress) -> SectionRecord {
        let streamed = self.generator.is_some();
        let mut runs = Vec::<(u16, Block)>::new();
        for i in 0..SECTION_CELLS {
            let cell = decoded_cell(chunk, i, SECTION);
            let m = if streamed {
                self.edits.get(&cell).copied().unwrap_or(KEEP)
            } else {
                self.get(cell)
            };
            match runs.last_mut() {
                Some((count, value)) if *value == m => *count += 1,
                _ => runs.push((1, m)),
            }
        }
        let lo = chunk.map(|c| c * SECTION);
        let inside = |c: &[i32; 3]| (0..3).all(|a| c[a] >= lo[a] && c[a] < lo[a] + SECTION);
        let span = lo..[lo[0] + SECTION, 0, 0];
        SectionRecord {
            chunk,
            runs,
            shapes: self
                .shapes
                .range(span.clone())
                .filter(|(c, s)| inside(c) && **s != Shape::Carved)
                .map(|(&c, s)| (c, override_name(*s)))
                .collect(),
            densities: self
                .densities
                .range(span.clone())
                .filter(|(c, _)| inside(c))
                .map(|(&c, &d)| (c, d))
                .collect(),
            carved: self
                .contents
                .range(span.clone())
                .filter(|(c, _)| inside(c))
                .map(|(&c, contents)| SavedContents::of(c, contents))
                .collect(),
            content_versions: self
                .contents
                .range(span.clone())
                .filter(|(c, _)| inside(c))
                .map(|(_, contents)| contents.revision)
                .collect(),
            sources: self
                .sources
                .range(span.clone())
                .filter(|(c, _)| inside(c))
                .map(|(&c, &id)| (c, id))
                .collect(),
            paint_versions: self
                .paint_versions
                .range(span.clone())
                .filter(|(c, _)| inside(c))
                .map(|(&c, &version)| (c, version))
                .collect(),
            paint_tints: self
                .paint_tints
                .range(span)
                .filter(|(c, _)| inside(c))
                .map(|(&c, &rgb)| (c, rgb))
                .collect(),
        }
    }

    pub fn solid_count(&self) -> u64 {
        self.sections
            .values()
            .map(|cells| cells.unpack().iter().filter(|&&m| m != 0).count() as u64)
            .sum()
    }

    /// The highest solid cell in a column, if there is one.
    pub fn height_at(&self, x: i32, z: i32) -> Option<i32> {
        let (lo, hi) = self.play_bounds();
        if x < lo[0] || z < lo[2] || x >= hi[0] || z >= hi[2] {
            return None;
        }
        let top = if let Some((preset, seed)) = &self.generator {
            if preset == "graph" && self.graph.is_some() {
                return self.graph_height_at(x, z);
            }
            let base = if preset == "infinite" {
                // The cached column knows its exact top, without the noise
                // a bound would sample again.
                self.graph_top(x, z).unwrap_or_else(|| {
                    self.infinite_column(x, z)
                        .map_or(-1, |column| column.highest())
                })
            } else {
                crate::terrain::height_bound(self.size, preset, *seed, x, z)
            };
            self.edits
                .range([x, i32::MIN, i32::MIN]..=[x, i32::MAX, i32::MAX])
                .filter(|(c, m)| c[2] == z && **m != 0)
                .map(|(c, _)| c[1])
                .max()
                .unwrap_or(lo[1] - 1)
                .max(base)
                .min(hi[1] - 1)
        } else {
            hi[1] - 1
        };
        (lo[1]..=top).rev().find(|&y| self.get([x, y, z]) != 0)
    }
}

impl Grid {
    /// Where a graph generates, the first height from `from` up to the
    /// world's top where it or an edit might put a block into columns
    /// `lo..=hi` (x and z), or one past the top when nothing can. `None`
    /// where something else generates.
    pub fn graph_air_until(&self, lo: [i32; 2], hi: [i32; 2], from: i32) -> Option<i32> {
        let graph = self.graph.as_ref()?;
        if self.graph_from().is_none_or(|lowest| from < lowest) {
            return None;
        }
        let top = self.max()[1] - 1;
        let generated = graph.air_until(lo, hi, i64::from(from), i64::from(top));
        let edited = self
            .edits
            .range([lo[0], i32::MIN, i32::MIN]..=[hi[0], i32::MAX, i32::MAX])
            .filter(|(c, m)| **m != 0 && (lo[1]..=hi[1]).contains(&c[2]) && c[1] >= from)
            .map(|(c, _)| i64::from(c[1]))
            .min()
            .unwrap_or(i64::MAX);
        Some(generated.min(edited).min(i64::from(top) + 1) as i32)
    }

    /// Check a small footprint without generating all 1024 columns of its page.
    fn graph_tile_is_air(&self, a: [i32; 3], b: [i32; 3]) -> bool {
        let origin = |[x, y, z]: [i32; 3]| {
            [
                x - x.rem_euclid(AIR_WIDTH),
                y - y.rem_euclid(SECTION),
                z - z.rem_euclid(AIR_WIDTH),
            ]
        };
        let tile @ [_, y, _] = origin(a);
        if tile != origin(b) || tile.iter().any(|v| !(-PLAY_LIMIT..PLAY_LIMIT).contains(v)) {
            return false;
        }
        let clear = |mask: u32| (a[1]..=b[1]).all(|h| mask & (1 << (h - y)) == 0);
        if let Some(&mask) = self.graph_occupied.lock().unwrap().get(&tile) {
            return clear(mask);
        }
        let (Some(graph), Some(seed)) = (&self.graph, self.seed()) else {
            return false;
        };
        let mask = graph.occupied_heights(crate::worldgen::seed32(seed), tile, AIR_WIDTH);
        let mut tiles = self.graph_occupied.lock().unwrap();
        if tiles.len() >= AIR_TILES {
            let cold = *tiles
                .keys()
                .find(|key| (0..3).any(|i| key[i].abs_diff(tile[i]) > 2 * SECTION as u32))
                .unwrap();
            tiles.remove(&cold);
        }
        tiles.insert(tile, mask);
        clear(mask)
    }

    /// Whether an infinite world generates nothing but air in `lo..=hi`, for
    /// skipping work in the open sky. Edits are not looked at.
    pub fn generates_air(&self, lo: [i32; 3], hi: [i32; 3]) -> bool {
        let Some((preset, _)) = &self.generator else {
            return false;
        };
        match (self.graph_from(), preset.as_str()) {
            (Some(from), _) if lo[1] >= from => {}
            (None, "infinite") => return lo[1] >= crate::worldgen::LAND,
            _ => return false,
        }
        let [low, high] = [lo, hi].map(|c| c.map(|c| c.div_euclid(SECTION)));
        (low[0]..=high[0]).all(|x| {
            (low[1]..=high[1]).all(|y| {
                (low[2]..=high[2]).all(|z| {
                    let chunk = [x, y, z];
                    let base = chunk.map(|c| c * SECTION);
                    let a = [0, 1, 2].map(|k| lo[k].max(base[k]));
                    let b = [0, 1, 2].map(|k| hi[k].min(base[k] + (SECTION - 1)));
                    // A collision box can be clear even when its page contains terrain.
                    let page = self.cached_graph_page(chunk).or_else(|| {
                        if self.graph_tile_is_air(a, b) {
                            return None;
                        }
                        self.generate_graph_page(chunk)
                    });
                    let Some(page) = page.filter(|p| !p.is_empty()) else {
                        return true;
                    };
                    (a[2]..=b[2]).all(|z| {
                        (a[1]..=b[1]).all(|y| (a[0]..=b[0]).all(|x| page[local([x, y, z])] == 0))
                    })
                })
            })
        })
    }

    /// Whether reading `chunk` costs no generating: it is resident, outside
    /// the bounds, not a graph page, already made, or proven to be air.
    pub fn page_ready(&self, chunk: SectionAddress) -> bool {
        if self.slot(chunk).is_none()
            || self.resident.contains(&chunk)
            || self.sections.contains_key(&chunk)
            || !self.graph_makes(chunk[1])
            || self.graph_pages.lock().unwrap().contains_key(&chunk)
        {
            return true;
        }
        let lo = chunk.map(|c| c * SECTION);
        let hi = lo.map(|c| c + SECTION - 1);
        self.graph_air_until([lo[0], lo[2]], [hi[0], hi[2]], lo[1])
            .is_some_and(|air| air > hi[1])
    }

    /// Generates a graph page now, so a later read finds it made.
    pub fn prefetch(&self, chunk: SectionAddress) {
        if !self.page_ready(chunk) {
            self.graph_page(chunk);
        }
    }

    /// The graph over Highlands land, with the seed and heights it fills.
    fn graph_above(&self) -> Option<(&crate::graphgen::Graph, u32, [i32; 2])> {
        let from = self.graph_from().filter(|from| *from != i32::MIN)?;
        let (_, seed) = self.generator.as_ref()?;
        Some((
            self.graph.as_ref()?,
            crate::worldgen::seed32(*seed),
            [from, self.max()[1] - 1],
        ))
    }

    /// The highest block the graph over Highlands land puts in a column.
    fn graph_top(&self, x: i32, z: i32) -> Option<i32> {
        let (graph, seed, span) = self.graph_above()?;
        let tile = [x, z].map(|c| c.div_euclid(SECTION));
        let at = (z.rem_euclid(SECTION) * SECTION + x.rem_euclid(SECTION)) as usize;
        if let Some(tops) = self.graph_tops.lock().unwrap().get(&tile) {
            return tops[at];
        }
        // Lighting and ships ask for whole tiles, one column at a time.
        let made: Vec<_> = graph
            .columns(seed, tile.map(|t| t * SECTION), SECTION, 1, span)
            .iter()
            .map(|c| c.top())
            .collect();
        let top = made[at];
        let mut tops = self.graph_tops.lock().unwrap();
        if tops.len() >= GRAPH_PAGES {
            tops.pop_first();
        }
        tops.insert(tile, std::sync::Arc::new(made));
        top
    }

    /// The biome of the highest ground the graph over Highlands land puts in
    /// a column.
    pub fn graph_biome_above(&self, x: i32, z: i32) -> Option<&str> {
        let (graph, _, span) = self.graph_above()?;
        graph.biome_over([x, z], span)
    }

    /// The points of a positions tree the world's graph exports, for columns
    /// `lo..=hi`. `None` when the graph has no such tree, or nothing in it
    /// imports it.
    pub fn graph_positions(&self, name: &str, lo: [i32; 2], hi: [i32; 2]) -> Option<Vec<[i32; 3]>> {
        self.graph.as_ref()?.positions_named(name, lo, hi)
    }

    /// Graph pages made and kept so far, for tests that count them.
    #[cfg(test)]
    pub(crate) fn cached_graph_pages(&self) -> Vec<SectionAddress> {
        self.graph_pages.lock().unwrap().keys().copied().collect()
    }

    /// `height_at` for a graph world: a page at a time down from the top,
    /// looking no further than `GROUND_SEARCH` cells under it.
    fn graph_height_at(&self, x: i32, z: i32) -> Option<i32> {
        let top = self.max()[1] - 1;
        let lowest = (top + 1 - GROUND_SEARCH).max(self.min[1]);
        let mut y = top;
        while y >= lowest {
            let page_low = (y.div_euclid(SECTION) * SECTION).max(lowest);
            if let Some(found) = (page_low..=y).rev().find(|&y| self.get([x, y, z]) != 0) {
                return Some(found);
            }
            y = page_low - 1;
        }
        // Below the search, only an edit is cheap enough to find.
        self.edits
            .iter()
            .filter(|(c, m)| c[0] == x && c[2] == z && c[1] < lowest && **m != 0)
            .map(|(c, _)| c[1])
            .max()
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Snapshot {
    pub page_size: i32,
    /// The lowest cell on each axis.
    pub min: [i32; 3],
    pub size: [i32; 3],
    pub generator: Option<(String, i64)>,
    /// Page runs, where `KEEP` keeps the generated cell.
    pub pages: Vec<Page>,
    pub shapes: Vec<([i32; 3], String)>,
    pub densities: Vec<([i32; 3], i16)>,
    /// Carved cells: the host's subcells and each part with its id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub carved: Vec<SavedContents>,
    /// The next part id, so ids stay unique across a reload.
    #[serde(default = "first_part")]
    pub next_part: PartId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<([i32; 3], u64)>,
    #[serde(default = "first_part", skip_serializing_if = "first_source")]
    pub next_source: u64,
    /// Non-destructive cosmetic tint overrides per cell.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paint_tints: Vec<([i32; 3], [u8; 3])>,
    /// Monotonic per-cell paint versions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paint_versions: Vec<([i32; 3], u64)>,
}

fn first_source(v: &u64) -> bool {
    *v == 1
}

fn first_part() -> PartId {
    1
}

/// One carved cell as a checkpoint keeps it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SavedContents {
    pub cell: [i32; 3],
    pub host: [u64; 8],
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    refill_cube: bool,
    /// `(id, block, mask)` per part.
    pub parts: Vec<(PartId, Block, [u64; 8])>,
    /// `(fluid, wet subcells)` for water held in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub water: Option<(Block, [u64; 8])>,
}

impl SavedContents {
    fn of(cell: [i32; 3], contents: &Contents) -> Self {
        SavedContents {
            cell,
            host: contents.host.0,
            refill_cube: contents.refill_cube,
            parts: contents
                .parts
                .iter()
                .map(|part| (part.id, part.block, part.mask.0))
                .collect(),
            water: contents.water.map(|pool| (pool.family, pool.wet.0)),
        }
    }
}

/// One section's whole state, as multiplayer sync carries it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SectionRecord {
    pub chunk: SectionAddress,
    pub runs: Vec<(u16, Block)>,
    #[serde(default)]
    pub shapes: Vec<([i32; 3], String)>,
    #[serde(default)]
    pub densities: Vec<([i32; 3], i16)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub carved: Vec<SavedContents>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paint_tints: Vec<([i32; 3], [u8; 3])>,
    /// The host revision for each entry of `carved`, in the same order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub content_versions: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<([i32; 3], u64)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paint_versions: Vec<([i32; 3], u64)>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Page {
    pub chunk: [i32; 3],
    pub runs: Vec<(u16, u16)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_ids_past_255_store_and_restore() {
        let mut grid = Grid::new([40, 8, 8]);
        grid.set([1, 1, 1], 300);
        grid.set([33, 2, 2], 65_000);
        assert_eq!(grid.get([1, 1, 1]), 300);
        let restored = Grid::restore(grid.snapshot(), 65_000).unwrap();
        assert_eq!(restored.solid_cells(), grid.solid_cells());
    }

    #[test]
    fn cells_below_zero_read_write_and_save() {
        let mut grid = Grid::with_bounds([-32, -64, 0], [64, 96, 32]);
        assert_eq!(grid.min(), [-32, -64, 0]);
        assert_eq!(grid.max(), [32, 32, 32]);
        assert_eq!(grid.section_bounds(), ([-1, -2, 0], [1, 1, 1]));
        assert_eq!(grid.section_addresses().count(), 6);
        assert!(grid.set([-20, -50, 3], 4));
        assert!(!grid.set([-33, 0, 0], 4), "west of the box");
        assert!(!grid.set([0, -65, 0], 4), "under the box");
        assert_eq!(grid.get([-20, -50, 3]), 4);
        assert_eq!(grid.take_dirty(), [[-1, -2, 0]]);
        assert_eq!(grid.height_at(-20, 3), Some(-50));
        assert_eq!(grid.height_at(-33, 3), None);
        // LOD cells count from the lowest corner.
        assert_eq!(grid.lod_sample(0, [12, 14, 3]).unwrap().material, 4);
        assert_eq!(grid.take_lod_changes(), Some(([12, 14, 3], [12, 14, 3])));
        let restored = Grid::restore(grid.snapshot(), 4).unwrap();
        assert_eq!(restored.min(), [-32, -64, 0]);
        assert_eq!(restored.solid_cells(), [([-20, -50, 3], 4)]);
        let mut bad = grid.snapshot();
        bad.min = [-16, 0, 0];
        assert!(
            Grid::restore(bad, 4).is_err(),
            "a corner off the section grid"
        );
    }

    #[test]
    fn gather_reads_what_get_and_shape_at_read() {
        let mut grid = Grid::with_bounds([-32, 0, -32], [80, 64, 96]);
        grid.stream("infinite", 7);
        grid.set_worldgen(crate::worldgen::Worldgen::default());
        // Resident pages, one of them likely all air; the rest stay generated.
        for chunk in [[-1, 0, -1], [0, 0, 0], [0, 1, 0], [1, 0, 1]] {
            grid.load_page(chunk);
        }
        let solid = (0..64)
            .map(|y| [3, y, 3])
            .find(|&c| grid.get(c) != 0)
            .expect("solid ground");
        let stair = grid.get(solid);
        assert!(grid.set([5, 10, 5], 9), "an edit in a resident page");
        assert!(grid.set([40, 20, 40], 9), "an edit in a generated page");
        assert!(grid.set_shaped([6, 10, 5], 9, Shape::Slab));
        grid.set_block_shapes(std::sync::Arc::new(BTreeMap::from([(stair, Shape::Slab)])));
        let lo = [-40, -2, -36];
        let size = [130, 70, 99];
        let blocks = grid.gather(lo, size);
        let cubes = grid.gather_cubes(lo, size);
        let mut i = 0;
        for z in lo[2]..lo[2] + size[2] {
            for y in lo[1]..lo[1] + size[1] {
                for x in lo[0]..lo[0] + size[0] {
                    let cell = [x, y, z];
                    let block = grid.get(cell);
                    assert_eq!(blocks[i], block, "block at {cell:?}");
                    let cube = if block != 0 && grid.shape_at(cell) == Shape::Cube {
                        block
                    } else {
                        0
                    };
                    assert_eq!(cubes[i], cube, "cube at {cell:?}");
                    i += 1;
                }
            }
        }
    }

    #[test]
    fn authored_air_and_shaped_base_material_survive_world_regions_and_eviction() {
        for (preset, cell, id, shape) in [
            ("empty", [3, 1, 2], 0, None),
            ("flat", [2, 4, 3], 3, Some(Shape::Slab)),
        ] {
            let make = || {
                let mut grid = Grid::new([32, 16, 32]);
                grid.stream(preset, 7);
                grid
            };
            let base = make();
            assert_eq!(base.get(cell), id);
            let mut edited = make();
            assert!(edited.set_authored(cell, id, shape));
            assert!(!edited.set_authored(cell, id, shape));
            assert_eq!(edited.edits.get(&cell), Some(&id));
            if id != 0 {
                assert!(edited.reshape_named(cell, "post").unwrap());
                assert!(edited.reshape(cell, shape.unwrap()));
                assert_eq!(edited.edits.get(&cell), Some(&id));
            }
            let regions = edited.edit_regions(&base);
            assert_eq!(regions.pages.len(), 1);
            let mut imported = make();
            assert_eq!(imported.apply_regions(&regions, 8).unwrap(), 1);
            assert_eq!(imported.edits, edited.edits);
            assert_eq!(imported.shapes, edited.shapes);
            assert_eq!(imported.authored, edited.authored);
            for _ in 0..2 {
                imported.load_page([0; 3]);
                assert_eq!(imported.get(cell), id);
                assert!(imported.capture(cell).authored);
                assert_eq!(imported.capture(cell).shape, shape);
                imported.retain_pages(&BTreeSet::new());
            }
            let restored = Grid::restore(imported.snapshot(), 8).unwrap();
            assert_eq!(restored.edits, edited.edits);
            assert_eq!(restored.authored, edited.authored);
            assert_eq!(restored.shapes, edited.shapes);
            let mut ordinary = make();
            assert!(ordinary.set(cell, if id == 0 { 1 } else { 0 }));
            assert!(ordinary.set(cell, id));
            assert!(!ordinary.authored([0; 3]));
        }
    }

    #[test]
    fn a_mesh_halo_reads_face_neighbours_and_skips_diagonal_pages() {
        let mut grid = Grid::with_bounds([-64, 0, -64], [128, 64, 128]);
        grid.stream("infinite", 7);
        grid.set_worldgen(crate::worldgen::Worldgen::default());
        grid.load_page([0, 0, 0]);
        for (base, extent) in [
            ([0, 0, 0], [16; 3]),
            ([16, 16, 16], [16; 3]),
            ([0, 8, 0], [32; 3]),
        ] {
            let halo = grid.halo_cubes(base, extent);
            let lo = base.map(|c| c - 1);
            let size = extent.map(|n| n + 2);
            let full = grid.gather_cubes(lo, size);
            let mut i = 0;
            for z in 0..size[2] {
                for y in 0..size[1] {
                    for x in 0..size[0] {
                        let outside = [x, y, z]
                            .iter()
                            .zip(size)
                            .filter(|(c, n)| **c == 0 || **c == n - 1)
                            .count();
                        if outside <= 1 {
                            assert_eq!(halo[i], full[i], "cell {:?}", [x, y, z]);
                        }
                        i += 1;
                    }
                }
            }
        }
        // The tile at the page's corner reads three neighbour pages across its
        // faces; the four on its diagonals stay ungenerated.
        let before = grid.columns.lock().unwrap().len();
        grid.columns.lock().unwrap().clear();
        let _ = grid.halo_cubes([0, 0, 0], [16; 3]);
        let columns = grid.columns.lock().unwrap();
        assert!(
            columns.keys().all(|[x, z]| *x >= 0 || *z >= 0),
            "no column at -x -z"
        );
        // One 17-cell row per face page: the face and its far edge.
        assert_eq!(columns.len(), 2 * 17, "of {before} columns before");
    }

    #[test]
    fn air_queries_skip_clear_parts_of_mixed_pages_but_find_structures_and_ground() {
        const LAND: &str = r#"{
          "version": 2, "transition": 0, "climate": {"temperature": 0, "moisture": 0},
          "biomes": [{"name": "flat", "terrain": {"type": "less", "inputs": [{"type": "y"}, -8]},
            "materials": {"type": "solidity", "solid": "stone"}}],
          "structures": [{"name": "marker", "points": [[-1, 0]], "y": [-2, -2],
            "pieces": [{"type": "box", "from": [0, 0, 0], "to": [0, 0, 0], "material": "stone"}]}]
        }"#;
        let graph = crate::graphgen::parse(LAND, 5, &|_| Ok(1)).unwrap();
        let mut grid = Grid::with_bounds([-64; 3], [128; 3]);
        grid.stream("graph", 5);
        grid.set_graph(std::sync::Arc::new(graph));
        // Four pages below zero all contain ground below the query.
        assert!(grid.generates_air([-4, -8, -4], [3, -3, 3]));
        assert!(grid.cached_graph_pages().is_empty());
        assert_eq!(grid.graph_occupied.lock().unwrap().len(), 4);
        // The marker shares a height with this empty cell but lies outside the box.
        assert!(grid.generates_air([-2, -2, 0], [-2, -2, 0]));
        for (a, b, air) in [
            ([-4, -8, -4], [-1, -2, 0], false),
            ([-1, -2, 0], [0, 0, 0], false),
            ([-4, -8, -4], [3, -3, 3], true),
            ([-4, -9, -4], [3, -3, 3], false),
            ([0, -8, 0], [3, 3, 3], true),
        ] {
            assert_eq!(grid.generates_air(a, b), air, "{a:?} to {b:?}");
            let generated = (a[2]..=b[2])
                .all(|z| (a[1]..=b[1]).all(|y| (a[0]..=b[0]).all(|x| grid.get([x, y, z]) == 0)));
            assert_eq!(air, generated);
        }
        // Callers account for edits separately.
        assert!(grid.set([-1, -2, 0], 0));
        assert!(grid.set([0, -1, 0], 1));
        assert!(!grid.generates_air([-1, -2, 0], [-1, -2, 0]));
        assert!(grid.generates_air([0, -1, 0], [0, -1, 0]));
    }

    #[test]
    fn air_tiles_follow_the_graph_and_stream() {
        let graph = |density| {
            let text = format!(
                r#"{{"biomes":[{{"name":"all","terrain":{density},"materials":{{"type":"solidity","solid":"stone"}}}}]}}"#
            );
            std::sync::Arc::new(crate::graphgen::parse(&text, 7, &|_| Ok(1)).unwrap())
        };
        let mut grid = Grid::new([64; 3]);
        grid.stream("graph", 7);
        grid.set_graph(graph(0));
        assert!(grid.generates_air([0; 3], [7, 31, 7]));
        assert!(grid.generates_air([0, 31, 0], [7, 39, 7]));
        assert_eq!(grid.graph_occupied.lock().unwrap().len(), 2);
        grid.set_graph(graph(1));
        assert!(!grid.generates_air([0, 31, 0], [7, 31, 7]));
        grid.stream("graph", 8);
        assert!(grid.graph_occupied.lock().unwrap().is_empty());
        assert!(!grid.generates_air([0; 3], [7; 3]));
    }

    #[test]
    fn a_mesh_halo_never_generates_a_graph_page_proven_to_be_air() {
        const LAND: &str = r#"{"version": 2, "domains": [{"name": "ground",
          "priority": 0, "transition": 0, "climate": {"temperature": 0, "moisture": 0},
          "biomes": [{"name": "flat",
            "terrain": {"type": "less", "inputs": [{"type": "y"}, 56]},
            "materials": {"type": "solidity", "solid": "stone"}}]}]}"#;
        let graph = crate::graphgen::parse(LAND, 5, &|_| Ok(1)).expect("the graph parses");
        let mut grid = Grid::with_bounds([-256, 0, -256], [512, 256, 512]);
        grid.stream("graph", 5);
        grid.set_graph(std::sync::Arc::new(graph));
        grid.load_page([0, 1, 0]);
        // The tile's top face looks into the page above, which is all sky.
        let (base, extent) = ([0, 48, 0], [16; 3]);
        let halo = grid.halo_cubes(base, extent);
        let pages = grid.cached_graph_pages();
        assert!(
            !pages.contains(&[0, 2, 0]),
            "the sky page is never made: {pages:?}"
        );
        assert!(
            pages.contains(&[-1, 1, 0]),
            "the ground beside it is: {pages:?}"
        );
        let full = grid.gather_cubes(base.map(|c| c - 1), extent.map(|n| n + 2));
        let w = 18;
        for z in 1..17 {
            for x in 1..17 {
                let top = (z * w + 17) * w + x;
                assert_eq!(halo[top], full[top]);
            }
        }
        for y in 1..17 {
            for z in 1..17 {
                let side = (z * w + y) * w;
                assert_eq!(halo[side], full[side]);
            }
        }
    }

    #[test]
    fn lod_box_reduces_exactly_as_lod_sample() {
        let mut streamed = Grid::with_bounds([-32, 0, -32], [100, 70, 90]);
        streamed.stream("infinite", 7);
        streamed.set_worldgen(crate::worldgen::Worldgen::default());
        streamed.load_page([0, 0, 0]);
        let mut small = Grid::new([37, 20, 29]);
        for x in 0..37 {
            for z in 0..29 {
                for y in 0..(x + z) % 9 {
                    small.set([x, y, z], 1 + (x % 3) as Block);
                }
            }
        }
        for grid in [&mut streamed, &mut small] {
            let block = grid.get([3, 2, 3]).max(1);
            grid.set([3, 40, 3], block);
            grid.set([5, 1, 6], 0);
            grid.set_shaped([6, 7, 5], block, Shape::Slab);
            grid.set_shaped([2, 3, 2], block, Shape::Post);
            grid.set_density([4, 2, 4], -100, block);
            grid.set_density([12, 4, 2], 90, block);
            grid.set([1, 2, 1], block);
            grid.carve([1, 2, 1], Mask::block([0, 0, 0], [4, 8, 8]), None)
                .unwrap();
            grid.set_block_shapes(std::sync::Arc::new(BTreeMap::from([(3, Shape::Slab)])));
            for level in 0..=crate::lod::MAX_LEVEL {
                let (lo, hi) = ([-2, -1, -2], [7, 5, 6]);
                let bulk = grid.lod_box(level, lo, hi);
                let mut i = 0;
                for z in lo[2]..hi[2] {
                    for y in lo[1]..hi[1] {
                        for x in lo[0]..hi[0] {
                            let one = grid.lod_sample(level, [x, y, z]).unwrap();
                            assert_eq!(bulk[i], one, "level {level} at {:?}", [x, y, z]);
                            i += 1;
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn generated_cells_keep_through_a_save() {
        let mut generated = Grid::new([32, 8, 32]);
        generated.stream("flat", 1);
        let flat = generated.get([0, 0, 0]);
        let mut saved = generated.snapshot();
        let runs = vec![(1u16, 5u16), (SECTION_CELLS as u16 - 1, KEEP)];
        saved.pages = vec![Page {
            chunk: [0, 0, 0],
            runs,
        }];
        let saved = Grid::restore(saved, 7).unwrap();
        assert_eq!(saved.get([0, 0, 0]), 5);
        assert_eq!(saved.get([0, 0, 1]), generated.get([0, 0, 1]));
        assert_ne!(flat, 5);
    }

    #[test]
    fn partial_sections_keep_padding_air_and_round_trip() {
        for height in [1, 31, 33, 100] {
            let mut grid = Grid::new([33, height, 31]);
            assert_eq!(grid.column_counts(), [2, 1]);
            assert_eq!(grid.section_bounds(), ([0; 3], [2, (height + 31) / 32, 1]));
            assert!(grid.set([32, height - 1, 30], 1));
            assert!(!grid.set([32, height, 30], 1));
            assert!(!grid.set([33, height - 1, 30], 1));
            assert_eq!(grid.solid_cells(), [([32, height - 1, 30], 1)]);
            let restored = Grid::restore(grid.snapshot(), 1).unwrap();
            assert_eq!(restored.size(), [33, height, 31]);
            assert_eq!(restored.solid_cells(), grid.solid_cells());
        }
    }

    #[test]
    fn checkpoint_padding_and_unknown_page_sizes_are_rejected() {
        let mut grid = Grid::new([1; 3]);
        grid.set([0; 3], 1);
        let mut snapshot = grid.snapshot();
        snapshot.pages[0].runs = vec![(2, 1), (32766, 0)];
        assert!(Grid::restore(snapshot, 1).is_err());
        let mut snapshot = grid.snapshot();
        snapshot.page_size = i32::MAX;
        assert!(Grid::restore(snapshot, 1).is_err());
    }

    #[test]
    fn sizes_keep_exact_bounds() {
        let grid = Grid::new([17, 1, 32]);
        assert_eq!(grid.size(), [17, 1, 32]);
        assert_eq!(grid.section_bounds(), ([0; 3], [1, 1, 1]));
    }

    #[test]
    fn cells_read_back_and_outside_is_air() {
        let mut grid = Grid::new([32, 16, 16]);
        assert!(grid.set([20, 3, 4], 5));
        assert!(!grid.set([20, 3, 4], 5));
        assert_eq!(grid.get([20, 3, 4]), 5);
        assert_eq!(grid.get([-1, 0, 0]), 0);
        assert!(!grid.set([32, 0, 0], 1));
        assert_eq!(grid.solid_count(), 1);
        assert_eq!(grid.height_at(20, 4), Some(3));
        assert_eq!(grid.height_at(0, 0), None);
    }

    #[test]
    fn a_boundary_cell_dirties_the_neighbour_too() {
        let mut grid = Grid::new([64, 16, 16]);
        grid.set([31, 5, 5], 1);
        assert_eq!(grid.take_dirty(), [[0, 0, 0], [1, 0, 0]]);
        grid.set([5, 5, 5], 1);
        assert_eq!(grid.take_dirty(), [[0, 0, 0]]);
        assert!(grid.take_dirty().is_empty());
    }

    #[test]
    fn shapes_are_kept_per_cell_and_dropped_with_the_cell() {
        let mut grid = Grid::new([64, 16, 16]);
        assert!(!grid.reshape([1, 1, 1], Shape::Slab), "air has no shape");
        grid.set([1, 1, 1], 1);
        assert!(grid.is_full([1, 1, 1]));
        assert!(grid.reshape([1, 1, 1], Shape::Slab));
        assert!(!grid.reshape([1, 1, 1], Shape::Slab));
        assert_eq!(grid.shape_at([1, 1, 1]), Shape::Slab);
        assert!(!grid.is_full([1, 1, 1]));
        assert_eq!(grid.get([1, 1, 1]), 1);
        grid.set_shaped([33, 2, 2], 3, Shape::Post);
        assert_eq!(grid.shaped_in([0, 0, 0]).len(), 1);
        assert_eq!(grid.shaped_in([1, 0, 0]), [([33, 2, 2], Shape::Post)]);
        // Writing a cube, or air, takes the shape away.
        grid.set([1, 1, 1], 1);
        assert_eq!(grid.shape_at([1, 1, 1]), Shape::Cube);
        grid.set([33, 2, 2], 0);
        assert!(grid.shaped_in([1, 0, 0]).is_empty());
        assert!(Shape::from_name("Top slab").is_ok());
        assert!(Shape::from_name("dome").is_err());
        assert_eq!(Shape::from_name(&Shape::TopSlab.name()), Ok(Shape::TopSlab));
    }

    #[test]
    fn an_emptied_chunk_can_be_freed() {
        let mut grid = Grid::new([16, 16, 16]);
        grid.set([1, 1, 1], 1);
        grid.set([1, 1, 1], 0);
        assert!(grid.section([0, 0, 0]).is_some());
        grid.prune([0, 0, 0]);
        assert!(grid.section([0, 0, 0]).is_none());
    }
}

#[cfg(test)]
mod carving_tests {
    use super::*;

    const STONE: Block = 1;
    const COPPER: Block = 2;
    const LAMP_OFF: Block = 3;
    const LAMP_ON: Block = 4;

    /// The 2x2x2 hole in the middle of the top face, in eighths.
    fn hole() -> Mask {
        Mask::block([3, 6, 3], [5, 8, 5])
    }

    fn wall() -> Grid {
        let mut grid = Grid::new([4, 4, 4]);
        grid.set([1, 1, 1], STONE);
        grid
    }

    #[test]
    fn carving_a_hole_and_fitting_a_lamp_keeps_both() {
        let mut grid = wall();
        assert!(grid.carve([1, 1, 1], hole(), None).unwrap());
        assert_eq!(grid.shape_at([1, 1, 1]), Shape::Carved);
        assert_eq!(grid.get([1, 1, 1]), STONE);
        let revision = grid.contents([1, 1, 1]).unwrap().revision;
        let lamp = grid
            .place_part([1, 1, 1], LAMP_OFF, hole(), Some(revision))
            .unwrap();
        let contents = grid.contents([1, 1, 1]).unwrap();
        assert_eq!(contents.parts.len(), 1);
        assert!(contents.filled().is_full());
        assert_eq!(grid.filled_fraction([1, 1, 1]), 1.0);
        // Switching it on keeps the part and its room.
        let revision = contents.revision;
        assert!(
            grid.set_part_block([1, 1, 1], lamp, LAMP_ON, Some(revision))
                .unwrap()
        );
        assert_eq!(
            grid.contents([1, 1, 1]).unwrap().part(lamp).unwrap().block,
            LAMP_ON
        );
    }

    #[test]
    fn a_part_has_to_fit_and_cannot_be_carved_through() {
        let mut grid = wall();
        assert_eq!(
            grid.place_part([1, 1, 1], COPPER, hole(), None),
            Err("it doesn't fit: carve room for it first".into())
        );
        grid.carve([1, 1, 1], hole(), None).unwrap();
        grid.place_part([1, 1, 1], COPPER, hole(), None).unwrap();
        assert!(grid.carve([1, 1, 1], hole(), None).is_err());
        // Air can't hold a part, and neither can a ramp until reshaped.
        assert!(grid.place_part([0, 0, 0], COPPER, hole(), None).is_err());
        grid.set_shaped([2, 2, 2], STONE, Shape::Ramp(crate::shape::Facing::North));
        assert!(grid.carve([2, 2, 2], hole(), None).is_err());
    }

    #[test]
    fn a_stale_pick_is_refused() {
        let mut grid = wall();
        grid.carve([1, 1, 1], hole(), None).unwrap();
        let picked = grid.contents([1, 1, 1]).unwrap().revision;
        grid.place_part([1, 1, 1], COPPER, hole(), Some(picked))
            .unwrap();
        assert_eq!(
            grid.carve([1, 1, 1], Mask::block([0; 3], [1; 3]), Some(picked)),
            Err("that cell changed since it was picked; pick it again".into())
        );
    }

    #[test]
    fn ids_are_never_reused() {
        let mut grid = wall();
        grid.carve([1, 1, 1], hole(), None).unwrap();
        let first = grid.place_part([1, 1, 1], COPPER, hole(), None).unwrap();
        let removed = grid.remove_part([1, 1, 1], first, None).unwrap();
        assert_eq!(removed.block, COPPER);
        let second = grid.place_part([1, 1, 1], COPPER, hole(), None).unwrap();
        assert!(second > first);
        assert_eq!(
            grid.remove_part([1, 1, 1], first, None).unwrap_err(),
            "that part isn't there any more; pick it again"
        );
    }

    #[test]
    fn filling_the_hole_again_gives_back_a_plain_cube() {
        let mut grid = wall();
        grid.carve([1, 1, 1], hole(), None).unwrap();
        assert!(grid.fill([1, 1, 1], hole(), None).unwrap());
        assert!(grid.contents([1, 1, 1]).is_none());
        assert_eq!(grid.shape_at([1, 1, 1]), Shape::Cube);
        // The partial cut remains available to the chisel.
        grid.carve([1, 1, 1], Mask::block([0, 4, 0], [8; 3]), None)
            .unwrap();
        assert!(grid.contents([1, 1, 1]).is_some());
        assert_eq!(grid.shape_at([1, 1, 1]), Shape::Carved);
        // And carving all of it leaves air.
        grid.carve([1, 1, 1], Mask::FULL, None).unwrap();
        assert_eq!(grid.get([1, 1, 1]), 0);
    }

    #[test]
    fn a_cut_cube_can_be_refilled_after_save_and_sync_without_filling_an_authored_shape() {
        for shape in [Shape::Slab, Shape::TopSlab, Shape::Post]
            .into_iter()
            .chain(crate::shape::Facing::all().map(Shape::Stair))
        {
            let cell = [1, 1, 1];
            let authored = [2, 1, 1];
            let mut grid = wall();
            grid.set_shaped(authored, STONE, shape);
            let left = Mask::of_shape(shape).unwrap();
            let cut = Mask::FULL.without(left);
            grid.carve(cell, cut, None).unwrap();
            let mut synced = Grid::new(grid.size());
            synced
                .apply_section(&grid.section_record([0; 3]), LAMP_ON)
                .unwrap();
            let bytes = serde_json::to_vec(&grid.snapshot()).unwrap();
            let saved = Grid::restore(serde_json::from_slice(&bytes).unwrap(), LAMP_ON).unwrap();
            for mut copy in [grid, saved, synced] {
                let contents = copy.contents(cell).unwrap();
                assert_eq!(contents.host, left);
                let revision = contents.revision;
                assert_ne!(revision, 0);
                assert!(copy.fill(cell, cut, Some(0)).is_err());
                assert!(copy.fill(cell, cut, Some(revision)).unwrap());
                assert_eq!(copy.shape_at(cell), Shape::Cube);
                assert!(!copy.fill(cell, cut, None).unwrap());
                assert!(!copy.fill(authored, cut, None).unwrap());
                assert_eq!(copy.shape_at(authored), shape);
            }
        }
    }

    #[test]
    fn breaking_the_host_drops_what_was_set_in_it_once() {
        let mut grid = wall();
        grid.carve([1, 1, 1], hole(), None).unwrap();
        let lamp = grid.place_part([1, 1, 1], LAMP_OFF, hole(), None).unwrap();
        assert!(
            grid.carve([1, 1, 1], Mask::FULL.without(hole()), None)
                .is_err()
        );
        grid.set([1, 1, 1], 0);
        let dropped = grid.take_dropped();
        assert_eq!(dropped.len(), 1);
        assert_eq!(dropped[0].0, [1, 1, 1]);
        assert_eq!(dropped[0].1.id, lamp);
        assert!(grid.take_dropped().is_empty());
        assert!(grid.contents([1, 1, 1]).is_none());
        assert_eq!(grid.shape_at([1, 1, 1]), Shape::Cube);
    }

    #[test]
    fn turned_contents_keep_their_masks_part_and_settled_water() {
        let mut grid = Grid::new([4, 4, 4]);
        grid.set([1, 1, 1], STONE);
        let room = Mask::block([0, 4, 0], [8, 8, 8]);
        grid.carve([1, 1, 1], room, None).unwrap();
        let id = grid
            .place_part([1, 1, 1], LAMP_OFF, Mask::block([0, 4, 0], [2, 6, 2]), None)
            .unwrap();
        grid.pour([1, 1, 1], [7, 7, 7], COPPER, 9, None).unwrap();
        let original = grid.contents([1, 1, 1]).unwrap().clone();

        for quarters in 1..=4 {
            let turned = original.yawed(quarters);
            assert_eq!(turned.host, original.host.yawed(quarters));
            assert_eq!(turned.parts.len(), 1);
            assert_eq!(turned.parts[0].id, id);
            assert_eq!(turned.parts[0].block, LAMP_OFF);
            assert_eq!(turned.parts[0].mask, original.parts[0].mask.yawed(quarters));
            assert_eq!(turned.volume(), original.volume());
            let pocket_volumes = |contents: &Contents| {
                contents
                    .free()
                    .pieces()
                    .iter()
                    .map(|pocket| {
                        (
                            pocket.count(),
                            contents
                                .water
                                .map_or(0, |pool| pool.wet.and(*pocket).count()),
                        )
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(pocket_volumes(&turned), pocket_volumes(&original));

            let mut other = Grid::new([4, 4, 4]);
            other.set([0, 0, 0], STONE);
            other.put_contents([0, 0, 0], turned);
            let restored = Grid::restore(other.snapshot(), LAMP_OFF).unwrap();
            assert_eq!(
                restored.contents([0, 0, 0]).unwrap().water,
                other.contents([0, 0, 0]).unwrap().water
            );
        }
    }

    #[test]
    fn carved_cells_and_the_next_id_survive_a_checkpoint() {
        let mut grid = wall();
        grid.carve([1, 1, 1], hole(), None).unwrap();
        let lamp = grid.place_part([1, 1, 1], LAMP_ON, hole(), None).unwrap();
        let restored = Grid::restore(grid.snapshot(), LAMP_ON).unwrap();
        let contents = restored.contents([1, 1, 1]).unwrap();
        assert_eq!(contents.host, Mask::FULL.without(hole()));
        assert_eq!(contents.part(lamp).unwrap().block, LAMP_ON);
        assert_eq!(restored.shape_at([1, 1, 1]), Shape::Carved);
        let mut restored = restored;
        let next = restored
            .place_part([1, 1, 1], COPPER, Mask::block([0; 3], [1; 3]), None)
            .unwrap_err();
        assert_eq!(next, "it doesn't fit: carve room for it first");
        restored
            .carve([1, 1, 1], Mask::block([0; 3], [1; 3]), None)
            .unwrap();
        let next = restored
            .place_part([1, 1, 1], COPPER, Mask::block([0; 3], [1; 3]), None)
            .unwrap();
        assert!(next > lamp);
        // A block past the palette is refused.
        assert!(Grid::restore(grid.snapshot(), LAMP_OFF).is_err());
    }

    #[test]
    fn carved_cells_outlive_their_pages_in_a_streamed_world() {
        let mut grid = Grid::new([64, 64, 64]);
        grid.stream("flat", 1);
        // A generated cell nobody has set: the floor's top layer.
        let cell = (0..64)
            .rev()
            .map(|y| [20, y, 20])
            .find(|&c| grid.get(c) != 0)
            .unwrap();
        let block = grid.get(cell);
        let page = cell.map(|c| c.div_euclid(SECTION));
        grid.load_page(page);
        grid.carve(cell, hole(), None).unwrap();
        let lamp = grid.place_part(cell, LAMP_OFF, hole(), None).unwrap();
        let before = grid.contents(cell).unwrap().clone();

        // Walking away drops the page; the carving and the lamp stay.
        grid.retain_pages(&BTreeSet::new());
        assert_eq!(grid.resident_pages(), 0);
        assert_eq!(grid.contents(cell), Some(&before));
        assert_eq!(grid.get(cell), block);
        assert_eq!(grid.shape_at(cell), Shape::Carved);

        // Coming back loads the same block under them.
        grid.load_page(page);
        assert_eq!(grid.get(cell), block);
        assert_eq!(grid.contents(cell), Some(&before));
        let revision = before.revision;
        assert!(
            grid.set_part_block(cell, lamp, LAMP_ON, Some(revision))
                .unwrap()
        );

        // A streamed checkpoint keeps it though the cell was never set.
        grid.retain_pages(&BTreeSet::new());
        let restored = Grid::restore(grid.snapshot(), LAMP_ON).unwrap();
        assert_eq!(restored.get(cell), block);
        let contents = restored.contents(cell).unwrap();
        assert_eq!(contents.host, before.host);
        assert_eq!(contents.part(lamp).unwrap().block, LAMP_ON);
    }

    #[test]
    fn a_restored_grid_turns_away_picks_from_before_it() {
        let mut grid = wall();
        grid.carve([1, 1, 1], hole(), None).unwrap();
        let mut picks = vec![grid.contents([1, 1, 1]).unwrap().revision];
        let lamp = grid.place_part([1, 1, 1], LAMP_OFF, hole(), None).unwrap();
        let saved = grid.snapshot();
        picks.push(grid.contents([1, 1, 1]).unwrap().revision);
        for _ in 0..4 {
            let revision = grid.contents([1, 1, 1]).unwrap().revision;
            let block = if grid.contents([1, 1, 1]).unwrap().part(lamp).unwrap().block == LAMP_ON {
                LAMP_OFF
            } else {
                LAMP_ON
            };
            grid.set_part_block([1, 1, 1], lamp, block, Some(revision))
                .unwrap();
            picks.push(grid.contents([1, 1, 1]).unwrap().revision);
        }

        // Undo to the checkpoint: no pick made before it still lands.
        let mut restored = Grid::restore(saved, LAMP_ON).unwrap();
        restored.resume_after(grid.revision());
        let now = restored.contents([1, 1, 1]).unwrap().revision;
        assert!(picks.iter().all(|&pick| pick != now));
        for pick in picks {
            assert!(
                restored
                    .set_part_block([1, 1, 1], lamp, LAMP_ON, Some(pick))
                    .is_err()
            );
        }
        assert!(
            restored
                .set_part_block([1, 1, 1], lamp, LAMP_ON, Some(now))
                .unwrap()
        );
    }
}

#[cfg(test)]
mod pocket_tests {
    use super::*;

    const STONE: Block = 1;
    const LAMP: Block = 2;
    const WATER: Block = 20;

    /// A channel cut inside a stone cell: 6 eighths long, 4 deep, 2 wide.
    fn channel() -> Mask {
        Mask::block([1, 1, 3], [7, 5, 5])
    }

    /// A wall across the middle of the channel.
    fn dam() -> Mask {
        Mask::block([3, 1, 3], [5, 5, 5])
    }

    fn cut() -> Grid {
        let mut grid = Grid::new([4, 4, 4]);
        grid.set([1, 1, 1], STONE);
        grid.carve([1, 1, 1], channel(), None).unwrap();
        grid
    }

    fn water(grid: &Grid) -> Mask {
        grid.contents([1, 1, 1])
            .and_then(|c| c.water)
            .map_or(Mask::EMPTY, |pool| pool.wet)
    }

    fn pockets(grid: &Grid) -> Vec<(u32, u32)> {
        let contents = grid.contents([1, 1, 1]).unwrap();
        contents
            .free()
            .pieces()
            .iter()
            .map(|p| (p.count(), water(grid).and(*p).count()))
            .collect()
    }

    #[test]
    fn poured_water_rests_on_the_floor_of_its_pocket() {
        let mut grid = cut();
        assert_eq!(grid.pour([1, 1, 1], [4, 4, 3], WATER, 24, None), Ok(24));
        // Two full layers along the bottom of the channel.
        assert_eq!(water(&grid), Mask::block([1, 1, 3], [7, 3, 5]));
        assert_eq!(
            grid.pour([1, 1, 1], [1, 1, 3], WATER, 25, None),
            Err("that pocket holds 24 more".into())
        );
        assert!(
            grid.pour([1, 1, 1], [0, 0, 0], WATER, 1, None).is_err(),
            "solid"
        );
        assert!(
            grid.pour([1, 1, 1], [2, 2, 3], 21, 1, None).is_err(),
            "another fluid"
        );
        assert_eq!(grid.drain([1, 1, 1], [5, 1, 4], None), Ok((WATER, 24)));
        assert!(grid.contents([1, 1, 1]).unwrap().water.is_none());
    }

    #[test]
    fn a_dam_splits_the_water_and_opening_it_joins_it_again_with_none_lost() {
        let mut grid = cut();
        grid.pour([1, 1, 1], [1, 1, 3], WATER, 24, None).unwrap();
        let level = water(&grid);
        // The dam fills over 8 subcells of water; they move to the room
        // left in the pocket they were in, and every subcell is kept.
        grid.fill([1, 1, 1], dam(), None).unwrap();
        assert_eq!(pockets(&grid), [(16, 16), (16, 8)]);
        assert_eq!(water(&grid).count(), 24);
        // The pockets are separate now: draining one leaves the other.
        assert_eq!(grid.drain([1, 1, 1], [6, 1, 3], None), Ok((WATER, 8)));
        assert_eq!(pockets(&grid), [(16, 16), (16, 0)]);
        grid.pour([1, 1, 1], [6, 1, 3], WATER, 8, None).unwrap();
        // Opening the dam pools both and the water settles back level.
        grid.carve([1, 1, 1], dam(), None).unwrap();
        assert_eq!(pockets(&grid), [(48, 24)]);
        assert_eq!(water(&grid), level);
    }

    #[test]
    fn a_part_pushes_water_up_or_is_refused_when_it_has_nowhere_to_go() {
        let mut grid = cut();
        grid.pour([1, 1, 1], [1, 1, 3], WATER, 24, None).unwrap();
        let level = water(&grid);
        // A block on the channel floor lifts the water above it.
        let floor = Mask::block([1, 1, 3], [7, 2, 5]);
        let id = grid.place_part([1, 1, 1], LAMP, floor, None).unwrap();
        assert_eq!(water(&grid), Mask::block([1, 2, 3], [7, 4, 5]));
        // Taking it out lets the water fall back.
        grid.remove_part([1, 1, 1], id, None).unwrap();
        assert_eq!(water(&grid), level);
        // A part that leaves less room than the water needs is refused and
        // nothing changes.
        let revision = grid.contents([1, 1, 1]).unwrap().revision;
        let big = Mask::block([1, 1, 3], [7, 4, 5]);
        assert_eq!(
            grid.place_part([1, 1, 1], LAMP, big, None),
            Err("there's no room for the water there".into())
        );
        assert_eq!(grid.contents([1, 1, 1]).unwrap().revision, revision);
        assert_eq!(water(&grid), level);
        assert!(grid.fill([1, 1, 1], big, None).is_err());
        // Nor may the whole block be cut away from under it.
        assert_eq!(
            grid.carve([1, 1, 1], Mask::FULL, None),
            Err("the water in it would spill; drain it first".into())
        );
    }

    #[test]
    fn pocket_water_survives_a_checkpoint_and_writing_over_it_reports_the_spill() {
        let mut grid = cut();
        grid.pour([1, 1, 1], [1, 1, 3], WATER, 24, None).unwrap();
        let restored = Grid::restore(grid.snapshot(), WATER).unwrap();
        assert_eq!(water(&restored), water(&grid));
        // Saved water that isn't resting on the floor is refused.
        let mut snapshot = grid.snapshot();
        snapshot.carved[0].water = Some((WATER, Mask::block([1, 3, 3], [7, 5, 5]).0));
        assert!(Grid::restore(snapshot, WATER).is_err());
        assert_eq!(grid.wet_in([0; 3], [3; 3]), Some([1, 1, 1]));
        grid.set([1, 1, 1], 0);
        let spilled = grid.take_spilled();
        assert_eq!(spilled.len(), 1);
        assert_eq!(spilled[0].1.wet.count(), 24);
        assert!(grid.take_spilled().is_empty());
        assert_eq!(grid.wet_in([0; 3], [3; 3]), None);
    }
}

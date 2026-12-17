//! Authoritative cells in sparse 32-cell sections, grouped into full-height columns.
//!
//! A section that holds only air is not allocated. Cell coordinates are signed
//! and start at zero in one corner; anything outside the box reads as air and
//! ignores writes.

pub use crate::shape::Shape;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

pub const SECTION: i32 = 32;
const LEGACY_PAGE: i32 = 16;
pub type ColumnAddress = [i32; 2];
pub type SectionAddress = [i32; 3];
pub const SECTION_CELLS: usize = (SECTION * SECTION * SECTION) as usize;

/// A block id: 0 is air. Ids up to `MAX_BLOCK`; `KEEP` marks an unchanged cell.
pub type Block = u16;
pub const MAX_BLOCK: Block = u16::MAX - 1;
pub const KEEP: Block = u16::MAX;
/// What a checkpoint written before 16-bit ids used for `KEEP`.
const LEGACY_KEEP: u16 = 256;

pub type Cells = crate::section::Packed;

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

    #[cfg(test)]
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
    /// Exact logical bounds in cells; section padding is air.
    size: [i32; 3],
    sections: BTreeMap<SectionAddress, Box<Cells>>,
    resident: BTreeSet<SectionAddress>,
    generator: Option<(String, i64)>,
    generator_size: Option<[i32; 3]>,
    /// Infinite config for the `infinite` preset (noise, biomes, features).
    worldgen: Option<crate::worldgen::Worldgen>,
    /// The `.blockgen` a `graph` preset samples.
    graph: Option<std::sync::Arc<crate::graphgen::Graph>>,
    /// Registry block names to ids for infinite sampling.
    block_ids: BTreeMap<String, Block>,
    columns: Mutex<BTreeMap<ColumnAddress, crate::worldgen::Column>>,
    edits: BTreeMap<[i32; 3], Block>,
    /// The cells that are not whole cubes.
    shapes: BTreeMap<[i32; 3], Shape>,
    /// Carved cells' host subcells and parts (their shape is `Carved`).
    contents: BTreeMap<[i32; 3], Contents>,
    next_part: PartId,
    /// Parts whose host went away, each listed once, for the world to drop.
    dropped: Vec<([i32; 3], Part)>,
    /// Water whose carved cell was written over, for the world to report.
    spilled: Vec<([i32; 3], Pool)>,
    /// The shape a block's model gives every cell of it (a stair state).
    block_shapes: std::sync::Arc<BTreeMap<Block, Shape>>,
    /// Blocks rays pass through (fluids and other non-colliding blocks).
    passable: std::sync::Arc<std::collections::BTreeSet<Block>>,
    /// Signed density at cell centres, quantized to 1/256 cell.
    densities: BTreeMap<[i32; 3], i16>,
    /// Sections whose meshes are out of date: those written to, and the
    /// neighbours that see one of their cells across a boundary.
    dirty: BTreeSet<[i32; 3]>,
    /// Sections whose own cells changed since multiplayer sync last asked.
    edited: BTreeSet<SectionAddress>,
    lod: crate::lod::Cache,
    revision: u64,
    lod_changes: Option<([i32; 3], [i32; 3])>,
}

fn decoded_cell(section: SectionAddress, index: usize, width: i32) -> [i32; 3] {
    let n = width as usize;
    [
        section[0] * width + (index % n) as i32,
        section[1] * width + ((index / n) % n) as i32,
        section[2] * width + (index / (n * n)) as i32,
    ]
}

fn local(cell: [i32; 3]) -> usize {
    let [x, y, z] = cell.map(|c| c.rem_euclid(SECTION) as usize);
    (z * SECTION as usize + y) * SECTION as usize + x
}

impl Grid {
    pub fn new(size: [i32; 3]) -> Grid {
        let size = size.map(|s| s.max(1));
        Grid {
            size,
            sections: BTreeMap::new(),
            resident: BTreeSet::new(),
            generator: None,
            generator_size: None,
            worldgen: None,
            graph: None,
            block_ids: BTreeMap::new(),
            columns: Mutex::new(BTreeMap::new()),
            edits: BTreeMap::new(),
            shapes: BTreeMap::new(),
            contents: BTreeMap::new(),
            next_part: 1,
            dropped: Vec::new(),
            spilled: Vec::new(),
            block_shapes: Default::default(),
            passable: Default::default(),
            densities: BTreeMap::new(),
            dirty: BTreeSet::new(),
            edited: BTreeSet::new(),
            lod: crate::lod::Cache::default(),
            revision: 0,
            lod_changes: None,
        }
    }

    pub fn size(&self) -> [i32; 3] {
        self.size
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

    /// Build only requested samples; full-detail section residency is independent.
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

    /// How many sections intersect the logical bounds on each axis.
    pub fn section_counts(&self) -> [i32; 3] {
        self.size.map(|s| (s + SECTION - 1) / SECTION)
    }

    pub fn column_counts(&self) -> ColumnAddress {
        let n = self.section_counts();
        [n[0], n[2]]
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
        (0..3).all(|a| (0..self.size[a]).contains(&cell[a]))
    }

    fn slot(&self, chunk: [i32; 3]) -> Option<()> {
        let n = self.section_counts();
        (0..3).all(|a| (0..n[a]).contains(&chunk[a])).then_some(())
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

    /// Which blocks draw as a shape by their model.
    pub fn set_block_shapes(&mut self, shapes: std::sync::Arc<BTreeMap<Block, Shape>>) {
        self.block_shapes = shapes;
        self.mark_all_dirty();
    }

    pub fn set_passable(&mut self, passable: std::sync::Arc<std::collections::BTreeSet<Block>>) {
        self.passable = passable;
    }

    /// Whether a ray stops at this cell's block.
    pub fn stops(&self, cell: [i32; 3]) -> bool {
        let block = self.get(cell);
        block != 0 && !self.passable.contains(&block)
    }

    /// A solid cell that fills its whole cell, so it hides what it touches.
    pub fn is_full(&self, cell: [i32; 3]) -> bool {
        self.get(cell) != 0 && self.shape_at(cell) == Shape::Cube
    }

    /// The shaped cells inside one section.
    pub fn shaped_in(&self, chunk: [i32; 3]) -> Vec<([i32; 3], Shape)> {
        let lo = chunk.map(|c| c * SECTION);
        let hi = lo.map(|c| c + SECTION);
        let mut out: BTreeMap<[i32; 3], Shape> = self
            .shapes
            .range(lo..hi)
            .filter(|(cell, _)| (0..3).all(|a| (lo[a]..hi[a]).contains(&cell[a])))
            .map(|(&cell, &shape)| (cell, shape))
            .collect();
        if !self.block_shapes.is_empty() {
            for i in 0..SECTION_CELLS {
                let cell = decoded_cell(chunk, i, SECTION);
                if !out.contains_key(&cell)
                    && let Some(&shape) = self.block_shapes.get(&self.get(cell))
                {
                    out.insert(cell, shape);
                }
            }
        }
        out.into_iter().collect()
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
            self.dirty_sample(cell);
        }
        changed || old != density
    }

    /// Include the density-gradient halo and diagonal neighbours.
    fn dirty_sample(&mut self, cell: [i32; 3]) {
        self.revision = self.revision.wrapping_add(1);
        self.edited.insert(cell.map(|v| v.div_euclid(SECTION)));
        self.lod.invalidate(cell);
        let (lo, hi) = self.lod_changes.get_or_insert((cell, cell));
        for a in 0..3 {
            lo[a] = lo[a].min(cell[a]);
            hi[a] = hi[a].max(cell[a]);
        }
        let lo = cell.map(|v| (v - 2).max(0).div_euclid(SECTION));
        let hi = cell.map(|v| (v + 1).div_euclid(SECTION));
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    let chunk = [x, y, z];
                    if self.slot(chunk).is_some() {
                        self.dirty.insert(chunk);
                    }
                }
            }
        }
    }

    /// Writes a whole cube; true when that changed the cell.
    pub fn set(&mut self, cell: [i32; 3], material: Block) -> bool {
        self.set_shaped(cell, material, Shape::Cube)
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
        if !self.contains(cell) {
            return false;
        }
        let shape = if material == 0 { Shape::Cube } else { shape };
        let chunk = cell.map(|c| c.div_euclid(SECTION));
        let before = self.get(cell);
        let density_changed = self.densities.remove(&cell).is_some();
        if density_changed {
            self.dirty_sample(cell);
        }
        if material == 0 && before == 0 && !self.shapes.contains_key(&cell) {
            return density_changed;
        }
        if before == material && self.shapes.get(&cell).copied().unwrap_or_default() == shape {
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
        let shape = if shape == Shape::Carved {
            Shape::Cube
        } else {
            shape
        };
        if self.generator.is_some() {
            if self.base(cell) == material {
                self.edits.remove(&cell);
            } else {
                self.edits.insert(cell, material);
            }
        } else {
            self.sections
                .entry(chunk)
                .or_insert_with(|| Box::new(Cells::filled(0)))
                .set(local(cell), material);
        }
        if material != 0 && self.resident.contains(&chunk) && !self.sections.contains_key(&chunk) {
            self.resident.remove(&chunk);
            self.load_page(chunk);
        }
        if let Some(cells) = self.sections.get_mut(&chunk) {
            cells.set(local(cell), material);
        }
        if shape == Shape::Cube {
            self.shapes.remove(&cell);
        } else {
            self.shapes.insert(cell, shape);
        }
        self.dirty_sample(cell);
        true
    }

    /// A carved cell's host subcells and parts.
    pub fn contents(&self, cell: [i32; 3]) -> Option<&Contents> {
        self.contents.get(&cell)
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
        match self.contents.get(&cell) {
            Some(contents) => contents.filled().fraction(),
            None if self.get(cell) == 0 => 0.0,
            None => Mask::of_shape(self.shape_at(cell)).map_or(0.5, |mask| mask.fraction()),
        }
    }

    /// The subcells of a solid cell its block fills, carving included.
    fn host_mask(&self, cell: [i32; 3]) -> Result<Mask, String> {
        if self.get(cell) == 0 {
            return Err("there's no block there to carve".into());
        }
        if let Some(contents) = self.contents.get(&cell) {
            return Ok(contents.host);
        }
        Mask::of_shape(self.shape_at(cell))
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
        self.dirty_sample(cell);
        if contents.parts.is_empty()
            && contents.water.is_none()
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
            if shape == own {
                self.shapes.remove(&cell);
            } else {
                self.shapes.insert(cell, shape);
            }
            return;
        }
        if bump {
            contents.revision = self.revision;
        }
        self.contents.insert(cell, contents);
        self.shapes.insert(cell, Shape::Carved);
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
        if saved.parts.len() > MAX_PARTS {
            return Err(format!("more than {MAX_PARTS} parts"));
        }
        let contents = Contents {
            host: Mask(saved.host),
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
        self.contents
            .iter()
            .find(|(cell, contents)| {
                contents.water.is_some() && (0..3).all(|a| (lo[a]..=hi[a]).contains(&cell[a]))
            })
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

    fn base(&self, cell: [i32; 3]) -> Block {
        self.generator.as_ref().map_or(0, |(preset, seed)| {
            if preset == "graph" {
                let height = self.generator_size.unwrap_or(self.size)[1];
                return self.graph.as_ref().map_or(0, |g| {
                    g.column(crate::worldgen::seed32(*seed), cell[0], cell[2], height)
                        .get(cell[1] as usize)
                        .copied()
                        .unwrap_or(0)
                });
            }
            if preset == "infinite" {
                if let Some(wg) = &self.worldgen {
                    let address = [cell[0], cell[2]];
                    if let Some(column) = self.columns.lock().unwrap().get(&address) {
                        return column.sample(cell[1]);
                    }
                    let seed = crate::worldgen::seed32(*seed);
                    let column = crate::worldgen::column(
                        wg,
                        seed,
                        cell[0],
                        cell[2],
                        &|name| {
                            self.block_ids
                                .get(name)
                                .copied()
                                .unwrap_or_else(|| crate::worldgen::builtin_id(name))
                        },
                        &|x, z| wg.column_height(seed, x, z),
                    );
                    let mut columns = self.columns.lock().unwrap();
                    if columns.len() == 4096 {
                        columns.pop_first();
                    }
                    columns.insert(address, column);
                    return column.sample(cell[1]);
                }
                return 0;
            }
            crate::terrain::sample(
                self.generator_size.unwrap_or(self.size),
                preset,
                *seed,
                cell,
            )
        })
    }

    /// Attach the infinite config after `stream("infinite", seed)`.
    pub fn set_worldgen(&mut self, wg: crate::worldgen::Worldgen) {
        self.worldgen = Some(wg);
        self.columns.get_mut().unwrap().clear();
    }

    pub fn set_graph(&mut self, graph: std::sync::Arc<crate::graphgen::Graph>) {
        self.graph = Some(graph);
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
        if let (Some((preset, seed)), Some(wg)) = (&self.generator, &self.worldgen)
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
            let lo = chunk.map(|c| c * SECTION);
            let hi = lo.map(|c| c + SECTION);
            for (cell, material) in &self.edits {
                if (0..3).all(|a| (lo[a]..hi[a]).contains(&cell[a])) {
                    cells[local(*cell)] = *material;
                }
            }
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
        if cells.iter().any(|m| *m != 0) {
            self.sections
                .insert(chunk, Box::new(Cells::from_cells(&cells)));
        }
    }

    pub fn retain_pages(&mut self, pages: &BTreeSet<[i32; 3]>) {
        // Nonprocedural sections are authoritative, so residency cannot evict them.
        if self.generator.is_none() {
            return;
        }
        self.sections.retain(|c, _| pages.contains(c));
        self.resident.retain(|c| pages.contains(c));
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
        let mut pages = BTreeMap::<[i32; 3], Box<[u16; SECTION_CELLS]>>::new();
        if self.generator.is_some() {
            for (&cell, &material) in &self.edits {
                pages
                    .entry(cell.map(|c| c.div_euclid(SECTION)))
                    .or_insert_with(|| Box::new([KEEP; SECTION_CELLS]))[local(cell)] = material;
            }
        } else {
            for (&chunk, data) in &self.sections {
                pages.insert(chunk, data.unpack().into_boxed_slice().try_into().unwrap());
            }
        }
        Snapshot {
            page_size: SECTION,
            size: self.size,
            keep: KEEP,
            generator: self.generator.clone(),
            generator_size: self.generator_size,
            cells: Vec::new(),
            pages: pages
                .into_iter()
                .map(|(chunk, data)| {
                    let mut runs = Vec::<(u16, u16)>::new();
                    for &m in data.iter() {
                        if let Some((count, value)) = runs.last_mut()
                            && *value == m
                        {
                            *count += 1;
                        } else {
                            runs.push((1, m));
                        }
                    }
                    Page { chunk, runs }
                })
                .collect(),
            shapes: self
                .shapes
                .iter()
                .filter(|(_, s)| **s != Shape::Carved)
                .map(|(&c, s)| (c, s.name()))
                .collect(),
            densities: self.densities.iter().map(|(&c, &d)| (c, d)).collect(),
            carved: self
                .contents
                .iter()
                .map(|(&cell, contents)| SavedContents::of(cell, contents))
                .collect(),
            next_part: self.next_part,
        }
    }

    pub fn restore(snapshot: Snapshot, palette_len: Block) -> Result<Self, String> {
        let width = snapshot.page_size;
        if ![LEGACY_PAGE, SECTION].contains(&width) {
            return Err("unsupported voxel checkpoint page size".into());
        }
        let page_cells = (width * width * width) as usize;
        if snapshot.size.iter().any(|s| *s <= 0 || *s > 1048576)
            || snapshot.cells.len() > 4194304
            || snapshot.pages.len() > 262144
            || (!snapshot.pages.is_empty() && !snapshot.cells.is_empty())
            || snapshot.densities.len() > 4194304
        {
            return Err("invalid voxel checkpoint bounds".into());
        }
        let mut grid = Grid::new(snapshot.size);
        if let Some((preset, seed)) = snapshot.generator {
            if !crate::terrain::PRESETS.contains(&preset.as_str()) {
                return Err("unknown checkpoint generator".into());
            }
            grid.stream(&preset, seed);
        }
        if let Some(size) = snapshot.generator_size {
            if grid.generator.is_none() || size.iter().any(|s| *s <= 0 || *s > 1048576) {
                return Err("invalid checkpoint generator bounds".into());
            }
            grid.generator_size = Some(size);
        }
        let keep = snapshot.keep;
        if ![LEGACY_KEEP, KEEP].contains(&keep) {
            return Err("unsupported voxel checkpoint keep marker".into());
        }
        let mut written = 0usize;
        let mut seen = BTreeSet::new();
        for page in snapshot.pages {
            if !(0..3)
                .all(|a| page.chunk[a] >= 0 && page.chunk[a] < (grid.size[a] + width - 1) / width)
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
                        let cell = decoded_cell(page.chunk, i, width);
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
                        grid.set(cell, material);
                    }
                }
                offset += count;
            }
            if offset != page_cells {
                return Err("incomplete checkpoint page".into());
            }
        }
        for (cell, m) in snapshot.cells {
            if !grid.contains(cell) || Block::from(m) > palette_len {
                return Err("invalid checkpoint cell".into());
            }
            grid.set(cell, Block::from(m));
        }
        for (cell, shape) in snapshot.shapes {
            let shape = Shape::from_name(&shape)?;
            if !grid.contains(cell) || grid.get(cell) == 0 {
                return Err("invalid checkpoint shape".into());
            }
            grid.reshape(cell, shape);
        }
        for (cell, density) in snapshot.densities {
            if !grid.contains(cell)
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
        grid.next_part = snapshot.next_part.max(1);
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
                if now != base.get(cell) {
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
            let now = self.shapes.get(&cell).copied().unwrap_or_default();
            if Some(&now) != base.shapes.get(&cell) && self.get(cell) != 0 {
                regions.shapes.push((cell, now.name()));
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
        let mut written = 0usize;
        for page in &regions.pages {
            let mut offset = 0usize;
            for &(count, material) in &page.runs {
                let count = usize::from(count);
                if material != KEEP {
                    if material > palette_len {
                        return Err(format!("material {material} is not in the palette"));
                    }
                    for i in offset..offset + count {
                        let cell = decoded_cell(page.chunk, i, SECTION);
                        if self.contains(cell) {
                            self.set(cell, material);
                            written += 1;
                        }
                    }
                }
                offset += count;
            }
        }
        for (cell, name) in &regions.shapes {
            if self.contains(*cell) && self.get(*cell) != 0 {
                self.reshape(*cell, Shape::from_name(name)?);
            }
        }
        for &(cell, density) in &regions.densities {
            if self.contains(cell) && density != 0 && density.unsigned_abs() <= 256 {
                self.set_density(cell, density, self.get(cell));
            }
        }
        Ok(written)
    }

    pub fn clip_legacy(&mut self, size: [i32; 3]) {
        self.lod = crate::lod::Cache::default();
        self.revision = self.revision.wrapping_add(1);
        self.lod_changes = Some(([0; 3], self.size.map(|s| s - 1)));
        if self.generator.is_some() {
            self.generator_size = Some(self.size);
        }
        self.size = size;
        self.edits
            .retain(|cell, _| (0..3).all(|a| cell[a] < size[a]));
        self.shapes
            .retain(|cell, _| (0..3).all(|a| cell[a] < size[a]));
        self.densities
            .retain(|cell, _| (0..3).all(|a| cell[a] < size[a]));
        self.sections.retain(|section, data| {
            for i in 0..SECTION_CELLS {
                let cell = decoded_cell(*section, i, SECTION);
                if (0..3).any(|a| cell[a] >= size[a]) {
                    data.set(i, 0);
                }
            }
            data.compact();
            !data.is_uniform(0)
        });
        self.dirty.clear();
        if self.generator.is_none() {
            self.mark_all_dirty();
        }
    }

    pub fn take_dirty(&mut self) -> Vec<[i32; 3]> {
        std::mem::take(&mut self.dirty).into_iter().collect()
    }

    pub fn mark_all_dirty(&mut self) {
        let n = self.section_counts();
        for z in 0..n[2] {
            for y in 0..n[1] {
                for x in 0..n[0] {
                    self.dirty.insert([x, y, z]);
                }
            }
        }
    }

    pub fn clear(&mut self) {
        self.lod = crate::lod::Cache::default();
        self.revision = self.revision.wrapping_add(1);
        self.lod_changes = Some(([0; 3], self.size.map(|s| s - 1)));
        self.sections.clear();
        self.resident.clear();
        self.edits.clear();
        self.generator = None;
        self.generator_size = None;
        self.worldgen = None;
        self.graph = None;
        self.block_ids.clear();
        self.columns.get_mut().unwrap().clear();
        self.shapes.clear();
        self.contents.clear();
        self.dropped.clear();
        self.densities.clear();
        self.dirty.clear();
        self.edited.clear();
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
                .map(|(&c, s)| (c, s.name()))
                .collect(),
            densities: self
                .densities
                .range(span.clone())
                .filter(|(c, _)| inside(c))
                .map(|(&c, &d)| (c, d))
                .collect(),
            carved: self
                .contents
                .range(span)
                .filter(|(c, _)| inside(c))
                .map(|(&c, contents)| SavedContents::of(c, contents))
                .collect(),
        }
    }

    /// Lays a [`Grid::section_record`] over this grid; the section ends up
    /// exactly as the record says.
    pub fn apply_section(
        &mut self,
        record: &SectionRecord,
        palette_len: Block,
    ) -> Result<(), String> {
        let chunk = record.chunk;
        if !(0..3).all(|a| chunk[a] >= 0 && chunk[a] < (self.size[a] + SECTION - 1) / SECTION) {
            return Err("a synced section is outside the world".into());
        }
        let streamed = self.generator.is_some();
        // The record says what is carved here; nothing already carved in
        // this copy drops, since the host dropped it already if it went.
        let lo = chunk.map(|c| c * SECTION);
        let mine: Vec<_> = self
            .contents
            .range(lo..[lo[0] + SECTION, 0, 0])
            .map(|(&c, _)| c)
            .filter(|c| c.map(|v| v.div_euclid(SECTION)) == chunk)
            .collect();
        for cell in mine {
            self.contents.remove(&cell);
        }
        let mut shapes = BTreeMap::new();
        for (cell, name) in &record.shapes {
            if cell.map(|v| v.div_euclid(SECTION)) != chunk {
                return Err("a synced shape is outside its section".into());
            }
            shapes.insert(*cell, Shape::from_name(name)?);
        }
        let mut offset = 0usize;
        for &(count, material) in &record.runs {
            let count = count as usize;
            if count == 0
                || offset + count > SECTION_CELLS
                || (material != KEEP && material > palette_len)
                || (material == KEEP && !streamed)
            {
                return Err("invalid synced section run".into());
            }
            for i in offset..offset + count {
                let cell = decoded_cell(chunk, i, SECTION);
                if !self.contains(cell) {
                    continue;
                }
                let m = if material == KEEP {
                    self.base(cell)
                } else {
                    material
                };
                let shape = shapes.get(&cell).copied().unwrap_or(Shape::Cube);
                self.set_shaped(cell, m, shape);
            }
            offset += count;
        }
        if offset != SECTION_CELLS {
            return Err("incomplete synced section".into());
        }
        for &(cell, density) in &record.densities {
            if cell.map(|v| v.div_euclid(SECTION)) != chunk
                || density == 0
                || density.unsigned_abs() > 256
            {
                return Err("invalid synced density".into());
            }
            self.set_density(cell, density, self.get(cell));
        }
        if record.carved.len() > SECTION_CELLS {
            return Err("invalid synced carving".into());
        }
        for saved in &record.carved {
            if saved.cell.map(|v| v.div_euclid(SECTION)) != chunk {
                return Err("a synced carved cell is outside its section".into());
            }
            let contents = self
                .check_saved(saved, palette_len)
                .map_err(|why| format!("invalid synced carving: {why}"))?;
            if let Some(last) = contents.parts.iter().map(|p| p.id).max() {
                self.next_part = self.next_part.max(last + 1);
            }
            self.store_contents(saved.cell, contents);
        }
        Ok(())
    }

    pub fn solid_count(&self) -> u64 {
        self.sections
            .values()
            .map(|cells| cells.unpack().iter().filter(|&&m| m != 0).count() as u64)
            .sum()
    }

    /// The highest solid cell in a column, if there is one.
    pub fn height_at(&self, x: i32, z: i32) -> Option<i32> {
        if x < 0 || z < 0 || x >= self.size[0] || z >= self.size[2] {
            return None;
        }
        let top = if let Some((preset, seed)) = &self.generator {
            let base = if preset == "graph" {
                // Props may stand above the terrain; a tree is never taller than this.
                let height = self.generator_size.unwrap_or(self.size)[1];
                self.graph.as_ref().map_or(-1, |g| {
                    (g.surface(crate::worldgen::seed32(*seed), x, z, height) + 24).min(height - 1)
                })
            } else if preset == "infinite" {
                self.worldgen.as_ref().map_or(-1, |wg| {
                    crate::worldgen::height_bound_infinite(wg, *seed, x, z)
                })
            } else {
                crate::terrain::height_bound(
                    self.generator_size.unwrap_or(self.size),
                    preset,
                    *seed,
                    x,
                    z,
                )
            };
            self.edits
                .iter()
                .filter(|(c, m)| c[0] == x && c[2] == z && **m != 0)
                .map(|(c, _)| c[1])
                .max()
                .unwrap_or(-1)
                .max(base)
        } else {
            self.size[1] - 1
        };
        (0..=top).rev().find(|&y| self.get([x, y, z]) != 0)
    }
}

fn legacy_page_size() -> i32 {
    LEGACY_PAGE
}

fn legacy_keep() -> u16 {
    LEGACY_KEEP
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Snapshot {
    #[serde(default = "legacy_page_size")]
    pub page_size: i32,
    pub size: [i32; 3],
    /// What a page run says for "keep the generated cell".
    #[serde(default = "legacy_keep")]
    pub keep: u16,
    pub generator: Option<(String, i64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator_size: Option<[i32; 3]>,
    #[serde(default)]
    pub cells: Vec<([i32; 3], u8)>,
    #[serde(default)]
    pub pages: Vec<Page>,
    pub shapes: Vec<([i32; 3], String)>,
    pub densities: Vec<([i32; 3], i16)>,
    /// Carved cells: the host's subcells and each part with its id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub carved: Vec<SavedContents>,
    /// The next part id, so ids stay unique across a reload.
    #[serde(default = "first_part")]
    pub next_part: PartId,
}

fn first_part() -> PartId {
    1
}

/// One carved cell as a checkpoint keeps it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SavedContents {
    pub cell: [i32; 3],
    pub host: [u64; 8],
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
    fn block_ids_past_255_store_and_restore_and_old_checkpoints_still_read() {
        let mut grid = Grid::new([40, 8, 8]);
        grid.set([1, 1, 1], 300);
        grid.set([33, 2, 2], 65_000);
        assert_eq!(grid.get([1, 1, 1]), 300);
        let restored = Grid::restore(grid.snapshot(), 65_000).unwrap();
        assert_eq!(restored.solid_cells(), grid.solid_cells());
        // Runs written before 16-bit ids said 256 for "keep".
        let mut generated = Grid::new([32, 8, 32]);
        generated.stream("flat", 1);
        let flat = generated.get([0, 0, 0]);
        let mut old = Snapshot {
            keep: 256,
            ..generated.snapshot()
        };
        let runs = vec![(1u16, 5u16), (SECTION_CELLS as u16 - 1, 256)];
        old.pages = vec![Page {
            chunk: [0, 0, 0],
            runs,
        }];
        let old = Grid::restore(old, 7).unwrap();
        assert_eq!(old.get([0, 0, 0]), 5);
        assert_eq!(old.get([0, 0, 1]), generated.get([0, 0, 1]));
        assert_ne!(flat, 5);
    }

    #[test]
    fn partial_sections_keep_padding_air_and_round_trip() {
        for height in [1, 31, 33, 100] {
            let mut grid = Grid::new([33, height, 31]);
            assert_eq!(grid.column_counts(), [2, 1]);
            assert_eq!(grid.section_counts(), [2, (height + 31) / 32, 1]);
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
    fn legacy_procedural_bounds_survive_clipping_and_resaving() {
        let mut grid = Grid::new([48, 112, 48]);
        grid.stream("island", 42);
        let before = grid.get([20, 30, 20]);
        grid.clip_legacy([33, 100, 33]);
        assert_eq!(grid.get([20, 30, 20]), before);
        let restored = Grid::restore(grid.snapshot(), 7).unwrap();
        assert_eq!(restored.get([20, 30, 20]), before);
        assert_eq!(restored.get([33, 30, 20]), 0);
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
        assert_eq!(grid.section_counts(), [1, 1, 1]);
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
        // Carving the top half away leaves an ordinary slab.
        grid.carve([1, 1, 1], Mask::block([0, 4, 0], [8; 3]), None)
            .unwrap();
        assert!(grid.contents([1, 1, 1]).is_none());
        assert_eq!(grid.shape_at([1, 1, 1]), Shape::Slab);
        // And carving all of it leaves air.
        grid.carve([1, 1, 1], Mask::FULL, None).unwrap();
        assert_eq!(grid.get([1, 1, 1]), 0);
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

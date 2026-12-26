//! Exact resident-cell transfers for bounded edits and their inverse.

use super::{Block, Cells, Contents, Grid, SECTION, SavedContents, Shape, local};
use std::collections::BTreeSet;

type Cell = [i32; 3];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Payload {
    pub block: Block,
    pub shape: Option<Shape>,
    pub contents: Option<Contents>,
    pub color: Option<[u8; 3]>,
    pub density: Option<i16>,
    pub source: Option<u64>,
    pub authored: bool,
}

impl Payload {
    pub fn saved_contents(&self, cell: Cell) -> Option<SavedContents> {
        self.contents.as_ref().map(|c| SavedContents::of(cell, c))
    }

    pub fn protected(&self) -> bool {
        self.contents
            .as_ref()
            .is_some_and(|c| c.water.is_some() || !c.parts.is_empty())
    }

    pub fn whole(block: Block) -> Self {
        Self {
            block,
            shape: None,
            contents: None,
            color: None,
            density: None,
            source: None,
            authored: false,
        }
    }
}

impl Grid {
    pub(crate) fn capture(&self, cell: Cell) -> Payload {
        debug_assert!(self.contains(cell) && self.resident_at(cell));
        self.sample_payload(cell)
    }

    // A bounded fracture can also address the backing store of an evicted page.
    pub(super) fn sample_payload(&self, cell: Cell) -> Payload {
        let mut contents = self.contents.get(&cell).cloned();
        if let Some(c) = &mut contents {
            c.revision = 0;
        }
        Payload {
            block: self.get(cell),
            shape: self.shapes.get(&cell).copied(),
            contents,
            color: self.paint_tint_rgb8(cell),
            density: self.densities.get(&cell).copied(),
            source: self.source_id(cell),
            authored: self.edits.contains_key(&cell),
        }
    }

    /// Reuse the carving, fitting and pocket rules without touching live queues.
    pub(crate) fn preview_cell(
        &self,
        data: &Payload,
        next_part: &mut u64,
        edit: impl FnOnce(&mut Grid) -> Result<(), String>,
    ) -> Result<Payload, String> {
        let mut work = Self::new([1; 3]);
        work.block_shapes = self.block_shapes.clone();
        work.solids = self.solids.clone();
        work.passable = self.passable.clone();
        work.next_part = *next_part;
        work.sections
            .insert([0; 3], Box::new(Cells::filled(data.block)));
        work.write_shape([0; 3], data.shape);
        if let Some(contents) = &data.contents {
            work.contents.insert([0; 3], contents.clone());
        }
        if let Some(rgb) = data.color {
            work.paint_tints.insert([0; 3], rgb);
        }
        edit(&mut work)?;
        *next_part = work.next_part;
        Ok(work.capture([0; 3]))
    }

    pub(crate) fn override_len(&self) -> usize {
        self.edits.len()
    }

    pub(crate) fn source_id(&self, cell: Cell) -> Option<u64> {
        self.sources.get(&cell).copied()
    }

    pub(crate) fn next_source_id(&self) -> u64 {
        self.next_source
    }

    pub(crate) fn reserved_ids(&mut self, parts: u64, sources: u64) {
        self.next_part = self.next_part.max(parts);
        self.next_source = self.next_source.max(sources);
    }

    pub(crate) fn tracked_change(&self, cell: Cell) -> u64 {
        self.watched_edits.get(&cell).copied().unwrap_or(0)
    }

    pub(crate) fn retain_watches(&mut self, cells: &BTreeSet<Cell>) {
        self.watched_edits.retain(|c, _| cells.contains(c));
    }

    /// Apply admitted data only. Recording an explicit override avoids regenerating a base page.
    pub(crate) fn install(&mut self, cell: Cell, data: &Payload) {
        let watched = self.tracked_change(cell);
        self.replace_payload(cell, data);
        self.watched_edits.insert(cell, watched);
    }

    pub(crate) fn replace_payload(&mut self, cell: Cell, data: &Payload) {
        debug_assert!(self.resident_at(cell));
        self.write_payload(cell, data);
    }

    pub(super) fn write_payload(&mut self, cell: Cell, data: &Payload) {
        debug_assert!(self.contains(cell));
        let chunk = cell.map(|c| c.div_euclid(SECTION));
        if self.generator.is_some() {
            let prior = if data.authored {
                self.edits.insert(cell, data.block)
            } else {
                self.edits.remove(&cell)
            };
            self.override_count(cell, prior.is_some(), data.authored);
        }
        if (data.block != 0 && self.resident_at(cell)) || self.sections.contains_key(&chunk) {
            self.sections
                .entry(chunk)
                .or_insert_with(|| Box::new(Cells::filled(0)))
                .set(local(cell), data.block);
        }
        self.invalidate_paint_cell(cell);
        self.dirty_sample(cell);
        self.write_shape(cell, data.shape);
        self.contents.remove(&cell);
        if let Some(mut c) = data.contents.clone() {
            c.revision = self.revision;
            self.contents.insert(cell, c);
        }
        self.densities.remove(&cell);
        if let Some(d) = data.density {
            self.densities.insert(cell, d);
        }
        if let Some(rgb) = data.color {
            self.paint_tints.insert(cell, rgb);
            self.paint_versions.entry(cell).or_insert(1);
        }
        self.sources.remove(&cell);
        if let Some(id) = data.source {
            self.sources.insert(cell, id);
        }
    }

    pub(crate) fn local_grid(&self, size: Cell) -> Self {
        let mut grid = Self::new(size);
        grid.block_shapes = self.block_shapes.clone();
        grid.solids = self.solids.clone();
        grid.passable = self.passable.clone();
        grid
    }

    pub(crate) fn copy_local(&mut self, to: Cell, grid: &Grid, from: Cell) {
        let data = grid.sample_payload(from);
        if let Some(contents) = &data.contents {
            for part in &contents.parts {
                self.next_part = self.next_part.max(part.id + 1);
            }
        }
        self.replace_payload(to, &data);
        if let Some(&version) = grid.paint_versions.get(&from) {
            self.paint_versions.insert(to, version);
        }
    }

    /// Reclaim a page created just for an edit if it is still empty after undo.
    pub(crate) fn trim_empty(&mut self, page: Cell) {
        if let Some(cells) = self.sections.get(&page)
            && (0..super::SECTION_CELLS).all(|i| cells.get(i) == 0)
        {
            self.sections.remove(&page);
        }
    }

    pub(crate) fn check_source_bindings(
        &self,
        levels: &crate::water::Levels,
    ) -> Result<(), String> {
        for (&cell, content) in &self.contents {
            if let Some(pool) = content.water
                && levels.family(pool.family) != Some(pool.family)
            {
                return Err(format!(
                    "Unknown pocket fluid at {cell:?}: restore its fluid definition"
                ));
            }
        }
        for &cell in self.sources.keys() {
            if !levels.source(self.get(cell))
                || self.contents.contains_key(&cell)
                || self.shapes.contains_key(&cell)
            {
                return Err(
                    "Invalid source binding: restore a checkpoint with matching fluids".into(),
                );
            }
        }
        Ok(())
    }
}

//! Check whole section replacements before writing any cell, including evicted edits.
use super::{
    Block, Grid, KEEP, SECTION, SECTION_CELLS, SectionAddress, SectionRecord, Shape, decoded_cell,
    local, parse_override, patch::Payload,
};
use crate::water::Levels;
use std::collections::{BTreeMap, BTreeSet};

type Cell = [i32; 3];
const LIMIT: u64 = (1 << 53) - 1;

fn section(cell: Cell) -> SectionAddress {
    cell.map(|c| c.div_euclid(SECTION))
}

struct Prepared<'a> {
    record: &'a SectionRecord,
    extra: BTreeMap<Cell, Payload>,
}

#[derive(Default)]
struct Ids {
    parts: BTreeSet<u64>,
    sources: BTreeSet<u64>,
}

impl Grid {
    /// A restored host may have no resident buffers or edit notifications.
    pub(crate) fn mark_saved_sections(&mut self) {
        if self.generator.is_none() {
            self.edited.extend(self.sections.keys().copied());
        }
        self.edited.extend(
            self.edits
                .keys()
                .chain(self.shapes.keys())
                .chain(self.densities.keys())
                .chain(self.paint_versions.keys())
                .chain(self.sources.keys())
                .copied()
                .map(section),
        );
    }

    fn prepare_section<'a>(
        &self,
        record: &'a SectionRecord,
        palette: Block,
        levels: Option<&Levels>,
        ids: &mut Ids,
    ) -> Result<Prepared<'a>, String> {
        let chunk = record.chunk;
        let streamed = self.generator.is_some();
        let fail = |reason: &str| {
            format!("Invalid section {chunk:?} ({reason}): request a fresh host snapshot")
        };
        if self.slot(chunk).is_none() {
            return Err(fail("outside this world"));
        }
        if [
            record.runs.len(),
            record.shapes.len(),
            record.densities.len(),
            record.carved.len(),
            record.paint_versions.len(),
            record.paint_tints.len(),
            record.sources.len(),
        ]
        .into_iter()
        .any(|len| len > SECTION_CELLS)
            || !record.content_versions.is_empty()
                && record.content_versions.len() != record.carved.len()
        {
            return Err(fail("invalid field counts"));
        }
        // One scratch page per validation pass. Only sparse metadata survives to commit.
        let mut page = Vec::with_capacity(SECTION_CELLS);
        for &(n, material) in &record.runs {
            let end = page.len() + n as usize;
            if n == 0
                || end > SECTION_CELLS
                || (material == KEEP && !streamed)
                || (material != KEEP && material > palette)
            {
                return Err(fail("invalid material run"));
            }
            if material != if streamed { KEEP } else { 0 }
                && (page.len()..end).any(|i| !self.contains(decoded_cell(chunk, i, SECTION)))
            {
                return Err(fail("nonempty padding"));
            }
            page.resize(end, material);
        }
        if page.len() != SECTION_CELLS {
            return Err(fail("incomplete material runs"));
        }
        let mut extra = BTreeMap::new();
        for cell in record
            .shapes
            .iter()
            .map(|p| p.0)
            .chain(record.densities.iter().map(|p| p.0))
            .chain(record.carved.iter().map(|p| p.cell))
            .chain(record.paint_tints.iter().map(|p| p.0))
            .chain(record.paint_versions.iter().map(|p| p.0))
            .chain(record.sources.iter().map(|p| p.0))
        {
            if section(cell) != chunk || !self.contains(cell) {
                return Err(fail("misplaced cell"));
            }
            extra.entry(cell).or_insert_with(|| {
                let m = page[local(cell)];
                let mut data = Payload::whole(if m == KEEP { self.base(cell) } else { m });
                data.authored = streamed && m != KEEP;
                data
            });
        }
        let mut occupied = BTreeSet::new();
        for (cell, name) in &record.shapes {
            let data = extra.get_mut(cell).unwrap();
            if data.block == 0 || !occupied.insert(*cell) {
                return Err(fail("conflicting shape"));
            }
            data.shape = parse_override(name).map_err(|_| fail("unknown shape"))?;
        }
        let cube = |data: &Payload| {
            data.shape
                .or_else(|| self.block_shapes.get(&data.block).copied())
                .unwrap_or_default()
                == Shape::Cube
        };
        for &(cell, density) in &record.densities {
            let data = extra.get_mut(&cell).unwrap();
            if !occupied.insert(cell)
                || !cube(data)
                || density == 0
                || density.unsigned_abs() > 256
                || (density < 0) != (data.block != 0)
            {
                return Err(fail("invalid density"));
            }
            data.density = Some(density);
        }
        for (i, saved) in record.carved.iter().enumerate() {
            let data = extra.get_mut(&saved.cell).unwrap();
            if data.block == 0 || !occupied.insert(saved.cell) {
                return Err(fail("conflicting carving"));
            }
            let mut content = Self::decode_contents(saved, palette).map_err(|why| fail(&why))?;
            if let Some(&v) = record.content_versions.get(i) {
                if !(1..=LIMIT).contains(&v) {
                    return Err(fail("invalid contents revision"));
                }
                content.revision = v;
            }
            for p in &content.parts {
                if p.id >= LIMIT || !ids.parts.insert(p.id) {
                    return Err(fail("invalid part identity"));
                }
            }
            if let (Some(levels), Some(pool)) = (levels, content.water)
                && levels.family(pool.family) != Some(pool.family)
            {
                return Err(fail("invalid pocket fluid"));
            }
            data.shape = Some(Shape::Carved);
            data.contents = Some(content);
        }
        for &(cell, id) in &record.sources {
            let data = extra.get_mut(&cell).unwrap();
            if data.block == 0
                || (streamed && !data.authored)
                || !occupied.insert(cell)
                || !(1..LIMIT).contains(&id)
                || !ids.sources.insert(id)
                || levels.is_some_and(|l| !l.source(data.block))
            {
                return Err(fail("invalid source identity"));
            }
            data.source = Some(id);
        }
        for &(cell, rgb) in &record.paint_tints {
            let data = extra.get_mut(&cell).unwrap();
            if data.block == 0 || !cube(data) || data.color.replace(rgb).is_some() {
                return Err(fail("invalid paint tint"));
            }
        }
        let mut versions = BTreeSet::new();
        for &(cell, version) in &record.paint_versions {
            if !(1..=LIMIT).contains(&version) || !versions.insert(cell) {
                return Err(fail("invalid paint revision"));
            }
        }
        Ok(Prepared { record, extra })
    }

    fn commit_section(&mut self, mut section_data: Prepared) {
        let record = section_data.record;
        let chunk = record.chunk;
        let streamed = self.generator.is_some();
        let lo = chunk.map(|n| n * SECTION);
        let span = lo..[lo[0] + SECTION, i32::MIN, i32::MIN];
        // KEEP also clears a previous override. Do not sample entire procedural pages.
        let mut revisit = BTreeSet::new();
        if streamed {
            for &cell in self
                .edits
                .range(span.clone())
                .map(|p| p.0)
                .chain(self.shapes.range(span.clone()).map(|p| p.0))
                .chain(self.densities.range(span.clone()).map(|p| p.0))
                .chain(self.paint_tints.range(span.clone()).map(|p| p.0))
                .chain(section_data.extra.keys())
            {
                if section(cell) == chunk {
                    revisit.insert(local(cell));
                }
            }
        }
        let mut offset = 0;
        for &(n, m) in &record.runs {
            let end = offset + n as usize;
            let mut write = |i| {
                let cell = decoded_cell(chunk, i, SECTION);
                if !self.contains(cell) {
                    return;
                }
                let data = section_data.extra.remove(&cell).unwrap_or_else(|| {
                    let mut data = Payload::whole(if m == KEEP { self.base(cell) } else { m });
                    data.authored = streamed && m != KEEP;
                    data
                });
                let version = data.contents.as_ref().map_or(0, |c| c.revision);
                let mut data = data;
                if let Some(c) = &mut data.contents {
                    c.revision = 0;
                }
                if self.sample_payload(cell) != data {
                    self.write_payload(cell, &data);
                }
                if version != 0
                    && let Some(contents) = self.contents.get_mut(&cell)
                {
                    contents.revision = version;
                }
            };
            if m == KEEP {
                for &i in revisit.range(offset..end) {
                    write(i);
                }
            } else {
                for i in offset..end {
                    write(i);
                }
            }
            offset = end;
        }
        let stale: Vec<_> = self
            .paint_versions
            .range(span)
            .filter(|(c, _)| section(**c) == chunk)
            .map(|(&c, _)| c)
            .collect();
        for c in stale {
            self.paint_versions.remove(&c);
        }
        for &(cell, _) in &record.paint_tints {
            self.paint_versions.insert(cell, 1);
        }
        self.paint_versions
            .extend(record.paint_versions.iter().copied());
        self.trim_empty(chunk);
    }

    pub(crate) fn apply_sections(
        &mut self,
        records: &[SectionRecord],
        palette: Block,
        levels: Option<&Levels>,
        clock: Option<GridClock>,
    ) -> Result<(), String> {
        let mut chunks = BTreeSet::new();
        let mut ids = Ids::default();
        let mut ready = Vec::with_capacity(records.len());
        for record in records {
            if !chunks.insert(record.chunk) {
                return Err("Repeated section: send one complete record per address".into());
            }
            ready.push(self.prepare_section(record, palette, levels, &mut ids)?);
        }
        if (!ids.parts.is_empty()
            && self.contents.iter().any(|(&c, v)| {
                !chunks.contains(&section(c)) && v.parts.iter().any(|p| ids.parts.contains(&p.id))
            }))
            || (!ids.sources.is_empty()
                && self
                    .sources
                    .iter()
                    .any(|(&c, id)| !chunks.contains(&section(c)) && ids.sources.contains(id)))
        {
            return Err("Conflicting cell identities: request a fresh host snapshot".into());
        }
        if let Some(c) = clock
            && (c.revision > LIMIT
                || !(self.next_part..=LIMIT).contains(&c.next_part)
                || !(self.next_source..=LIMIT).contains(&c.next_source)
                || ids.parts.last().is_some_and(|&id| id >= c.next_part)
                || ids.sources.last().is_some_and(|&id| id >= c.next_source)
                || records
                    .iter()
                    .flat_map(|page| &page.content_versions)
                    .any(|&v| v > c.revision))
        {
            return Err(
                "Invalid host revision or ID counter: request a fresh host snapshot".into(),
            );
        }
        if let Some(&id) = ids.parts.last() {
            self.next_part = self.next_part.max(id + 1);
        }
        if let Some(&id) = ids.sources.last() {
            self.next_source = self.next_source.max(id + 1);
        }
        for section in ready {
            self.commit_section(section);
        }
        if let Some(c) = clock {
            self.revision = c.revision;
            self.next_part = c.next_part;
            self.next_source = c.next_source;
        }
        Ok(())
    }

    /// Atomically replace this section, including removed hosts, sources and paint.
    pub fn apply_section(
        &mut self,
        record: &SectionRecord,
        palette_len: Block,
    ) -> Result<(), String> {
        self.apply_sections(std::slice::from_ref(record), palette_len, None, None)
    }
}

#[derive(serde::Deserialize, serde::Serialize, Clone, Copy)]
pub(crate) struct GridClock {
    revision: u64,
    next_part: u64,
    next_source: u64,
}

impl Grid {
    pub(crate) fn sync_clock(&self) -> GridClock {
        GridClock {
            revision: self.revision,
            next_part: self.next_part,
            next_source: self.next_source,
        }
    }
}

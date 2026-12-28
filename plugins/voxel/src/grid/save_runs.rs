//! Encode streamed material overrides directly into the existing checkpoint runs.
use super::{Block, Grid, KEEP, Page, SECTION, SECTION_CELLS, SectionAddress, local};

use std::collections::BTreeMap;

type Run = (u16, Block);

// The count includes shape overrides, so it only guides allocation.
const SPARSE_LIMIT: usize = 2048;

enum Changes {
    Sparse(Vec<(u16, Block)>),
    Dense(Vec<Block>),
}

impl Changes {
    fn for_count(count: usize) -> Self {
        if count > SPARSE_LIMIT {
            Self::Dense(vec![KEEP; SECTION_CELLS])
        } else {
            Self::Sparse(Vec::with_capacity(count))
        }
    }

    fn put(&mut self, index: usize, material: Block) {
        match self {
            Self::Sparse(items) => items.push((index as u16, material)),
            Self::Dense(page) => page[index] = material,
        }
    }

    fn runs(self) -> Vec<Run> {
        let mut items = match self {
            Self::Sparse(items) => items,
            Self::Dense(page) => return dense(&page),
        };
        items.sort_unstable_by_key(|&(at, _)| at);
        let mut runs = Vec::with_capacity(items.len() * 2 + 1);
        let mut next = 0u16;
        for (at, block) in items {
            debug_assert!(at >= next);
            if at > next {
                append(&mut runs, at - next, KEEP);
            }
            append(&mut runs, 1, block);
            next = at + 1;
        }
        if usize::from(next) < SECTION_CELLS {
            append(&mut runs, SECTION_CELLS as u16 - next, KEEP);
        }
        debug_assert_eq!(
            runs.iter().map(|r| usize::from(r.0)).sum::<usize>(),
            SECTION_CELLS
        );
        runs
    }
}

fn append(runs: &mut Vec<Run>, len: u16, material: Block) {
    match runs.last_mut() {
        Some((count, prev)) if *prev == material => *count += len,
        _ => runs.push((len, material)),
    }
}

pub(super) fn dense(cells: &[Block]) -> Vec<Run> {
    let mut runs = Vec::new();
    for &material in cells {
        append(&mut runs, 1, material);
    }
    runs
}

pub(super) fn streamed(grid: &Grid) -> Vec<Page> {
    let mut pages = BTreeMap::<SectionAddress, Changes>::new();
    let mut cells = grid.edits.iter().peekable();
    while let Some((&cell, &material)) = cells.next() {
        let chunk = cell.map(|c| c.div_euclid(SECTION));
        let page = pages.entry(chunk).or_insert_with(|| {
            let [x, y, z] = chunk;
            Changes::for_count(grid.authored.get(&([x, z], y)).copied().unwrap_or(0))
        });
        page.put(local(cell), material);
        // Reuse the lookup while consecutive world coordinates share a section.
        while let Some((&next, &block)) =
            cells.next_if(|(at, _)| at.map(|v| v.div_euclid(SECTION)) == chunk)
        {
            page.put(local(next), block);
        }
    }
    pages
        .into_iter()
        .map(|(chunk, changes)| Page {
            chunk,
            runs: changes.runs(),
        })
        .collect()
}

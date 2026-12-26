//! Plan the exact scheduled work for an edit before installing any cells.

use super::{AROUND, MAX_QUEUED, TickRules, Ticks, add};
use crate::grid::{Block, Grid};
use std::collections::BTreeSet;

type Cell = [i32; 3];

pub(crate) struct Wake {
    pub cell: Cell,
    pub before: Option<u64>,
    pub after: Option<u64>,
}

#[derive(Clone, Copy)]
pub(crate) struct Sample {
    pub block: Block,
    pub carved: bool,
    pub pool: Option<Block>,
}

impl TickRules {
    fn delay(
        &self,
        cell: Cell,
        current: Sample,
        sample: &impl Fn(Cell) -> Option<Sample>,
    ) -> Option<u32> {
        if !current.carved {
            return self.scheduled(current.block);
        }
        if let Some(family) = current.pool {
            return self
                .fluids
                .iter()
                .find(|f| f.base == family)
                .map(|f| f.rate);
        }
        AROUND[1..]
            .iter()
            .filter_map(|&d| {
                let next = sample(add(cell, d))?;
                let &(family, _) = self.fluid_of.get(&next.block)?;
                Some(self.fluids[family].rate)
            })
            .min()
    }
}

impl Ticks {
    pub(crate) fn due_at(&self, cell: Cell) -> Option<u64> {
        self.queue.due.get(&cell).copied()
    }

    pub(crate) fn plan(
        &self,
        rules: &TickRules,
        grid: &Grid,
        changed: &BTreeSet<Cell>,
        sample: impl Fn(Cell) -> Option<Sample>,
    ) -> Vec<Wake> {
        if rules.fluids.is_empty() && rules.falls.is_empty() {
            return Vec::new();
        }
        let mut nearby = BTreeSet::new();
        for &cell in changed {
            nearby.extend(AROUND.map(|d| add(cell, d)));
        }
        nearby
            .into_iter()
            .filter_map(|cell| {
                if !grid.contains(cell) {
                    return None;
                }
                let before = self.due_at(cell);
                let planned = match sample(cell) {
                    None => Some(1),
                    Some(state) => rules.delay(cell, state, &sample).or_else(|| {
                        (state.carved
                            && AROUND[1..]
                                .iter()
                                .any(|&d| super::require(grid, add(cell, d)).is_err()))
                        .then_some(1)
                    }),
                }
                .map(|n| self.now.saturating_add(u64::from(n.max(1))));
                let after = if changed.contains(&cell) {
                    planned
                } else {
                    before.into_iter().chain(planned).min()
                };
                (before != after).then_some(Wake {
                    cell,
                    before,
                    after,
                })
            })
            .collect()
    }

    pub(crate) fn can_install(&self, ticks: &[Wake]) -> bool {
        let removed = ticks.iter().filter(|w| w.before.is_some()).count();
        let added = ticks.iter().filter(|w| w.after.is_some()).count();
        self.len().saturating_sub(removed) + added <= MAX_QUEUED
    }

    pub(crate) fn install(&mut self, ticks: &[Wake]) {
        for w in ticks {
            if let Some(at) = w.after {
                self.queue.insert(w.cell, at);
            } else {
                self.queue.remove(w.cell);
            }
        }
    }
}

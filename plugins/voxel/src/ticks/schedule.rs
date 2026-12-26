//! The save holds one ordered deadline per cell. Waiting pages are runtime indexes.

use super::{Grid, MAX_QUEUED};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use std::collections::{BTreeMap, BTreeSet};

type Cell = [i32; 3];
type Job = (u64, Cell);

#[derive(Default, Clone)]
pub(super) struct Schedule {
    pub(super) due: BTreeMap<Cell, u64>,
    ready: BTreeSet<Job>,
    waiting: BTreeMap<Cell, BTreeSet<Job>>,
    page: BTreeMap<Cell, Cell>,
}

impl Serialize for Schedule {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.page.is_empty() {
            return self.ready.serialize(s);
        }
        let mut jobs: Vec<_> = self.due.iter().map(|(&cell, &at)| (at, cell)).collect();
        jobs.sort_unstable();
        jobs.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Schedule {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let jobs = Vec::<Job>::deserialize(d)?;
        if jobs.len() > MAX_QUEUED {
            return Err(D::Error::custom(
                "Too many block ticks: restore a smaller checkpoint",
            ));
        }
        let mut schedule = Self::default();
        for (at, cell) in jobs {
            if at == 0 || schedule.due.insert(cell, at).is_some() {
                return Err(D::Error::custom(
                    "Invalid block ticks: keep a single positive deadline per cell",
                ));
            }
            schedule.ready.insert((at, cell));
        }
        Ok(schedule)
    }
}

impl Schedule {
    pub(super) fn waiting(&self) -> usize {
        self.page.len()
    }

    pub(super) fn insert(&mut self, cell: Cell, at: u64) {
        self.remove(cell);
        self.ready.insert((at, cell));
        self.due.insert(cell, at);
    }

    pub(super) fn remove(&mut self, cell: Cell) {
        let Some(at) = self.due.remove(&cell) else {
            return;
        };
        if let Some(page) = self.page.remove(&cell) {
            let jobs = self.waiting.get_mut(&page).unwrap();
            jobs.remove(&(at, cell));
            if jobs.is_empty() {
                self.waiting.remove(&page);
            }
        } else {
            self.ready.remove(&(at, cell));
        }
    }

    pub(super) fn park(&mut self, job: Job, page: Cell) {
        self.remove(job.1);
        self.due.insert(job.1, job.0);
        self.page.insert(job.1, page);
        self.waiting.entry(page).or_default().insert(job);
    }

    /// Merge just the head of each loaded page, then admit at most one budget.
    pub(super) fn resume(&mut self, grid: &Grid, budget: usize) {
        if self.waiting.is_empty() {
            return;
        }
        let mut heads: BTreeSet<_> = grid
            .loaded_pages()
            .filter_map(|page| Some((*self.waiting.get(&page)?.first()?, page)))
            .collect();
        for _ in 0..budget {
            let Some((job, page)) = heads.pop_first() else {
                break;
            };
            self.insert(job.1, job.0);
            if let Some(&next) = self.waiting.get(&page).and_then(|jobs| jobs.first()) {
                heads.insert((next, page));
            }
        }
    }

    pub(super) fn pop(&mut self, now: u64) -> Option<Job> {
        let &(at, cell) = self.ready.first()?;
        if at > now {
            return None;
        }
        self.ready.pop_first();
        self.due.remove(&cell);
        Some((at, cell))
    }

    pub(super) fn check(&self, now: u64, grid: &Grid) -> Result<(), String> {
        if now > 9_007_199_254_740_991
            || self
                .due
                .iter()
                .any(|(&cell, &at)| !grid.contains(cell) || at > now + u64::from(u32::MAX))
        {
            return Err(
                "Invalid block tick queue: restore in-bounds cells and a valid clock".into(),
            );
        }
        Ok(())
    }
}

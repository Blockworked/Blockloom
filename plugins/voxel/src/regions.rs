//! Publish bounded terrain changes after the replacement collider is installed.
use crate::{
    Value, World,
    coverage::Bounds,
    grid::{SECTION, TILE},
    json,
};
use std::collections::{BTreeMap, VecDeque};
use std::ops::Bound::{Excluded, Unbounded};

type Cell = [i32; 3];
const CHECKS: usize = 32;
const HISTORY: usize = 16;

pub(super) fn counter(args: &Value, key: &str) -> Result<Option<u64>, crate::Error> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    if let Some(n) = value.as_u64() {
        return Ok(Some(n));
    }
    // A numeric block slot can serialize a whole number as an f64.
    if let Some(n) = value.as_f64()
        && n.fract() == 0.
        && (0.0..=9_007_199_254_740_991.).contains(&n)
    {
        return Ok(Some(n as u64));
    }
    Err(crate::Error::bad_argument(format!(
        "Invalid region {key}: use a nonnegative whole number from the previous result"
    )))
}

#[derive(Default)]
pub(super) struct Changes {
    pub active: bool,
    queued: BTreeMap<Cell, Region>,
    cursor: Option<Cell>,
    serial: u64,
    history: VecDeque<Value>,
}

struct Region {
    lo: Cell,
    hi: Cell,
    revision: u64,
}

fn page(at: Cell) -> Cell {
    at.map(|v| v.div_euclid(SECTION / TILE))
}

impl Changes {
    pub fn reset(&mut self) {
        *self = Self {
            active: self.active,
            ..Default::default()
        };
    }

    pub fn pending(&self) -> usize {
        self.queued.len()
    }

    pub fn evict(&mut self, at: Cell) {
        for index in 0..8 {
            self.queued.remove(&crate::coverage::address(at, index));
        }
    }

    fn mark(&mut self, at: Cell, (lo, hi): Bounds, revision: u64) {
        let r = self.queued.entry(at).or_insert(Region { lo, hi, revision });
        for i in 0..3 {
            r.lo[i] = r.lo[i].min(lo[i]);
            r.hi[i] = r.hi[i].max(hi[i]);
        }
        r.revision = revision;
    }

    fn next(&mut self) -> Vec<Cell> {
        let after = self.cursor.map_or(Unbounded, Excluded);
        let keys: Vec<_> = self
            .queued
            .range((after, Unbounded))
            .chain(self.queued.iter())
            .take(CHECKS.min(self.queued.len()))
            .map(|(&key, _)| key)
            .collect();
        self.cursor = keys.last().copied();
        keys
    }
}

impl World {
    pub(super) fn changed_regions(
        &mut self,
        dirty: &[(Cell, u8)],
        bounds: Option<Bounds>,
        sites: Option<&[Cell]>,
    ) {
        if !self.regions.active || self.sync.replica.is_some() || dirty.is_empty() {
            return;
        }
        let revision = self.grid.revision();
        let loaded = |chunk: &Cell| !self.settings.streamed || self.visible.contains(chunk);
        if let Some(sites) = sites {
            for &cell in sites {
                let at = cell.map(|v| v.div_euclid(TILE));
                if loaded(&page(at)) {
                    self.regions.mark(at, (cell, cell), revision);
                }
            }
            return;
        }
        // A dense edit has an extent and a mask of affected tiles instead of a cell list.
        let (lo, hi) = bounds.unwrap_or_else(|| (self.grid.min(), self.grid.max().map(|v| v - 1)));
        for &(chunk, mask) in dirty {
            if !loaded(&chunk) {
                continue;
            }
            for index in 0..8 {
                if mask & (1 << index) == 0 {
                    continue;
                }
                let at = crate::coverage::address(chunk, index);
                let min = [0, 1, 2].map(|i| lo[i].max(at[i] * TILE));
                let max = [0, 1, 2].map(|i| hi[i].min(at[i] * TILE + TILE - 1));
                if (0..3).all(|i| min[i] <= max[i]) {
                    self.regions.mark(at, (min, max), revision);
                }
            }
        }
    }

    pub(super) fn publish_regions(
        &mut self,
        effects: &mut Vec<Value>,
        mut check: impl FnMut(&Value) -> Option<Value>,
    ) {
        if self.regions.queued.is_empty() {
            return;
        }
        let mut ready = Vec::new();
        for at in self.regions.next() {
            let installed = if self.coverage.epoch != 0 {
                let Some((shape, tick)) = self.coverage.committed(at, &mut check) else {
                    continue;
                };
                Some(json!({"shape_revision":shape,"fixed_tick":tick}))
            } else if !self.pending.contains(&page(at)) {
                None
            } else {
                continue;
            };
            let r = self.regions.queued.remove(&at).unwrap();
            let point = |c: Cell| {
                [0, 1, 2].map(|i| {
                    f64::from(self.origin[i])
                        + f64::from(c[i] - self.shift[i]) * f64::from(self.voxel)
                })
            };
            ready.push(json!({"tile":at,"revision":r.revision,"bounds":[r.lo,r.hi],
                "min":point(r.lo),"max":point(r.hi.map(|v|v+1)),"installed":installed}));
        }
        if ready.is_empty() {
            return;
        }
        self.regions.serial += 1;
        let seq = self.regions.serial;
        let batch = json!({"sequence":seq,"generation":self.lod_generation,
            "epoch":self.coverage.epoch,"regions":ready});
        effects.push(
            json!({"effect":"event","name":"voxel_regions","args":[seq,self.lod_generation,batch]}),
        );
        if self.regions.history.len() == HISTORY {
            self.regions.history.pop_front();
        }
        self.regions.history.push_back(batch);
    }

    pub(super) fn regions_since(&self, after: u64, generation: Option<u64>) -> Value {
        let seq = self.regions.serial;
        let reset = generation.is_some_and(|g| g != self.lod_generation)
            || after > seq
            || after < seq.saturating_sub(HISTORY as u64);
        let batches = self
            .regions
            .history
            .iter()
            .filter(|b| reset || b["sequence"].as_u64().unwrap() > after)
            .collect::<Vec<_>>();
        let mut answer = json!({"generation":self.lod_generation,"sequence":seq,"reset":reset,
            "pending":self.regions.pending(),"batches":batches});
        answer.sort_all_objects();
        answer["value"] = Value::String(answer.to_string());
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stale_reply_or_evicted_tile_never_reports_a_new_floor() {
        let mut w = World::new(&crate::Settings::default()).unwrap();
        w.regions.active = true;
        w.coverage.epoch = 3;
        let page = [-1, 0, 0];
        let tile = [-1, 0, 0];
        let cell = [-1, 0, 4];
        let dirty = [(page, 2)];
        let previous = w.coverage.submit(page, 1, 5);
        w.regions.mark(tile, (cell, cell), 6);
        w.coverage
            .invalidate(&dirty, Some((cell, cell)), Some(&[cell]), 6);
        let mut effects = Vec::new();
        w.publish_regions(&mut effects, |_| panic!("queued"));
        assert!(effects.is_empty());
        let now = w.coverage.submit(page, 1, 6);
        let response = |epoch, revision| {
            Some(json!({"group":"chunk/-1/0/0","ready":true,
            "epoch":epoch,"revision":revision,"tick":18}))
        };
        w.publish_regions(&mut effects, |_| response(3, previous));
        w.publish_regions(&mut effects, |_| response(2, now));
        assert!(effects.is_empty());
        assert_eq!(w.regions.pending(), 1);
        w.publish_regions(&mut effects, |_| response(3, now));
        assert_eq!(effects.len(), 1);
        let region = &effects[0]["args"][2]["regions"][0];
        assert_eq!(region["bounds"], json!([cell, cell]));
        assert_eq!(region["installed"]["fixed_tick"], 18);
        w.regions.mark(tile, (cell, cell), 7);
        w.regions.evict(page);
        w.publish_regions(&mut effects, |_| panic!("evicted"));
        assert_eq!(effects.len(), 1);
        assert_eq!(w.regions.pending(), 0);
        let old = w.lod_generation;
        w.reset_lod_meshes();
        let stale = w.regions_since(0, Some(old));
        assert_eq!(stale["reset"], true);
        assert_eq!(stale["batches"], json!([]));
    }

    #[test]
    fn a_waiting_prefix_cannot_starve_later_tiles_or_grow_the_log() {
        let mut w = World::new(&crate::Settings::default()).unwrap();
        let mut effects = Vec::new();
        for x in 0..CHECKS as i32 {
            let tile = [x, 0, 0];
            w.regions
                .mark(tile, ([x * TILE, 0, 0], [x * TILE, 0, 0]), 1);
            w.pending.insert(page(tile));
        }
        let tile = [CHECKS as i32, 0, 0];
        for i in 0..=HISTORY {
            let c = tile.map(|v| v * TILE);
            w.regions.mark(tile, (c, c), i as u64);
            for _ in 0..2 {
                w.publish_regions(&mut effects, |_| panic!("no fixed host"));
            }
            assert_eq!(effects.len(), i + 1);
            assert_eq!(w.regions.pending(), CHECKS);
        }
        let response = w.regions_since(0, None);
        assert_eq!(response["reset"], true);
        assert_eq!(response["batches"].as_array().unwrap().len(), HISTORY);
        assert_eq!(w.regions_since(1, None)["reset"], false);
        assert_eq!(
            w.regions_since(HISTORY as u64, None)["batches"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(counter(&json!({"after":0.25}), "after").is_err());
        assert!(counter(&json!({"generation":-1}), "generation").is_err());
    }
}

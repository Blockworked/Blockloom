//! Deferred color work for tiles that already have faces.
use crate::coverage::Bounds;
use crate::grid::{SECTION, TILE};
use crate::{Surface, Value, World, json, light};
use std::collections::BTreeMap;

#[cfg(test)]
mod tests;

type Cell = [i32; 3];

#[derive(Clone, Copy, serde::Serialize)]
struct Stamp {
    sequence: u64,
    revision: u64,
}

struct Request {
    stamp: Stamp,
    since: u64,
    distance: i64,
}

#[derive(Default)]
pub(super) struct Queue {
    sequence: u64,
    drawn: BTreeMap<Cell, Stamp>,
    pending: BTreeMap<Cell, Request>,
    armed: bool,
}

fn page(base: Cell) -> Cell {
    base.map(|v| v.div_euclid(SECTION))
}

fn tile(base: Cell, width: i32) -> u64 {
    let [x, y, z] = base.map(|v| v.rem_euclid(SECTION) / width);
    let n = SECTION / width;
    1 << ((z * n + y) * n + x)
}

/// A face samples the next cell. Direct sky can change all the way down a column.
fn distance((lo, hi): Bounds, base: Cell, width: i32, sun: Option<[f32; 3]>) -> Option<i64> {
    let gap = [0, 1, 2].map(|a| {
        let left = i64::from(base[a]) - i64::from(hi[a]);
        let right = i64::from(lo[a]) - i64::from(base[a]) - i64::from(width) + 1;
        left.max(right).max(0)
    });
    let direct = gap[0] + gap[2] + (i64::from(base[1]) - i64::from(hi[1])).max(0);
    if direct > i64::from(light::MAX) {
        // Cast the edit box down-sun against the tile, padded for the face and ray rounding.
        let dir = sun?;
        let (mut start, mut end) = (0.0f32, light::SUN_REACH);
        for a in 0..3 {
            let left = (i64::from(base[a]) - 2 - i64::from(hi[a])) as f32;
            let right = (i64::from(base[a]) + i64::from(width) + 1 - i64::from(lo[a])) as f32;
            if dir[a] == 0.0 {
                if left > 0. || right < 0. {
                    return None;
                }
                continue;
            }
            let (x, y) = (left / dir[a], right / dir[a]);
            start = start.max(x.min(y));
            end = end.min(x.max(y));
            if start > end {
                return None;
            }
        }
    }
    Some(gap.into_iter().sum())
}

impl Queue {
    pub fn evict(&mut self, at: Cell, width: i32) {
        if self.drawn.is_empty() {
            return;
        }
        for z in 0..SECTION / width {
            for y in 0..SECTION / width {
                for x in 0..SECTION / width {
                    let base = [0, 1, 2].map(|a| at[a] * SECTION + [x, y, z][a] * width);
                    self.forget(base);
                }
            }
        }
    }

    pub fn forget(&mut self, base: Cell) {
        self.drawn.remove(&base);
        self.pending.remove(&base);
    }

    pub fn publish(&mut self, base: Cell, revision: u64) {
        self.pending.remove(&base);
        self.drawn.insert(
            base,
            Stamp {
                sequence: self.sequence,
                revision,
            },
        );
    }

    fn request(&mut self, revision: u64, cost: impl Fn(Cell) -> Option<i64>) {
        self.sequence = self.sequence.saturating_add(1);
        let stamp = Stamp {
            sequence: self.sequence,
            revision,
        };
        for &base in self.drawn.keys() {
            if let Some(distance) = cost(base) {
                let entry = self.pending.entry(base).or_insert(Request {
                    stamp,
                    since: self.sequence,
                    distance,
                });
                // Repeated changes replace the source, preserving the oldest wait.
                entry.stamp = stamp;
                entry.distance = distance;
            }
        }
    }
}

impl World {
    pub(super) fn mesh_width(&self) -> i32 {
        if cfg!(target_arch = "wasm32")
            && self.settings.preset == "infinite"
            && self.surface == Surface::Cubes
        {
            TILE / 2
        } else {
            TILE
        }
    }

    pub(super) fn relight_affected(&mut self, bounds: Option<Bounds>, sites: Option<&[Cell]>) {
        if self.surface != Surface::Cubes || self.relight.drawn.is_empty() {
            return;
        }
        let width = self.mesh_width();
        let sun = (self.settings.colored_sun && !self.registry.filters().is_empty())
            .then(|| {
                let d = self.settings.sun_direction.map(|v| v as f32);
                let len = d.iter().map(|c| c * c).sum::<f32>().sqrt();
                d.map(|v| v / len)
            })
            .filter(|d| d[1] < 0. && d.iter().all(|v| v.is_finite()));
        let mut local = BTreeMap::new();
        for &c in sites.unwrap_or_default() {
            let (lo, hi) = local.entry(c.map(|v| v.div_euclid(TILE))).or_insert((c, c));
            for a in 0..3 {
                lo[a] = lo[a].min(c[a]);
                hi[a] = hi[a].max(c[a]);
            }
        }
        self.relight.request(self.grid.revision(), |base| {
            let nearest = match bounds {
                Some(area) => distance(area, base, width, sun)?,
                None => 0,
            };
            if local.len() <= 1 {
                Some(nearest)
            } else {
                local
                    .values()
                    .filter_map(|&area| distance(area, base, width, sun))
                    .min()
            }
        });
    }

    pub(super) fn relight_all(&mut self) {
        if self.settings.streamed {
            self.distant.relight();
        }
        self.relight.request(self.grid.revision(), |_| Some(0));
    }

    pub(super) fn relight_step(&mut self) {
        self.relight.armed = !self.relight.pending.is_empty();
    }

    pub(super) fn relighting(&self) -> usize {
        self.relight.pending.len()
    }

    pub(super) fn light_status(&self, at: Cell) -> Value {
        let width = self.mesh_width();
        let base = at.map(|v| v.div_euclid(width) * width);
        json!({"generation":self.lod_generation, "base":base,"width":width,
            "published":self.relight.drawn.get(&base),
            "queued":self.relight.pending.get(&base).map(|r| r.stamp)})
    }

    /// Paint and relighting share the existing mesh without scheduling a collision change.
    pub(super) fn color_work(&mut self, allow_light: bool) -> BTreeMap<Cell, u64> {
        let mut colors = BTreeMap::new();
        let width = self.mesh_width();
        for (chunk, mask) in self.grid.take_paint_dirty_tiles() {
            self.distant.dirty(chunk);
            if self.surface == Surface::Cubes
                && !self.packed_terrain()
                && self.published.contains_key(&chunk)
            {
                let mask = if self.pending.contains(&chunk) {
                    mask & !self.partial.get(&chunk).copied().unwrap_or(u8::MAX)
                } else {
                    mask
                };
                if mask == 0 {
                    continue;
                }
                let mask = if width == TILE {
                    u64::from(mask)
                } else {
                    u64::MAX
                };
                colors.insert(chunk, mask);
            }
        }
        if allow_light
            && let Some((&base, _)) = self
                .relight
                .pending
                .iter()
                .filter(|(base, _)| !self.pending.contains(&page(**base)))
                .min_by_key(|(base, r)| (r.since, r.distance, **base))
        {
            *colors.entry(page(base)).or_default() |= tile(base, width);
        }
        colors
    }

    pub(super) fn take_light_budget(&mut self, used: usize) -> bool {
        let budget = if self.mesh_width() < TILE {
            1
        } else {
            self.settings.pages_per_tick
        };
        let room = !self.settings.streamed || used < budget;
        std::mem::take(&mut self.relight.armed) && room
    }
}

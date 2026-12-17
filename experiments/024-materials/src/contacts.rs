//! Engine-owned wicking contacts: which bodies are close enough to pass water.

use crate::geometry::{Obb, aabb_distance, distance};

/// Contact rules. An edge forms under `margin` and holds until the gap
/// passes `margin + hysteresis`, so a flapping cloth does not flicker.
#[derive(Debug, Clone, Copy)]
pub struct ContactRules {
    pub margin: f32,
    pub hysteresis: f32,
    /// Use world bounds instead of the turned boxes. Only for showing why
    /// the exact test is needed.
    pub bounds_only: bool,
}

impl Default for ContactRules {
    fn default() -> Self {
        Self {
            margin: 0.2,
            hysteresis: 0.05,
            bounds_only: false,
        }
    }
}

/// An edge between two bodies, by index into the body list, `a < b` by
/// stable id so results do not depend on list order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Contact {
    pub a: u32,
    pub b: u32,
}

/// Keeps the edge set between ticks. Buffers are reused, so a steady scene
/// allocates nothing.
#[derive(Default)]
pub struct Contacts {
    pub edges: Vec<Contact>,
    prev: Vec<(u32, u32)>,
    keys: Vec<(u32, u32)>,
    order: Vec<(f32, u32)>,
    bounds: Vec<(glam::Vec2, glam::Vec2)>,
}

impl Contacts {
    /// Rebuilds edges from body shapes. `ids` are stable per body;
    /// `wicks` false bodies (plain props) never form edges.
    pub fn update(&mut self, shapes: &[Obb], ids: &[u32], wicks: &[bool], rules: ContactRules) {
        let reach = rules.margin + rules.hysteresis;
        self.bounds.clear();
        self.bounds.extend(shapes.iter().map(|s| s.aabb()));
        self.order.clear();
        self.order.extend(
            self.bounds
                .iter()
                .enumerate()
                .filter(|(i, _)| wicks[*i])
                .map(|(i, b)| (b.0.x, i as u32)),
        );
        self.order
            .sort_unstable_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));

        std::mem::swap(&mut self.prev, &mut self.keys);
        self.keys.clear();
        self.edges.clear();
        for (n, &(_, i)) in self.order.iter().enumerate() {
            let (imin, imax) = self.bounds[i as usize];
            for &(jx, j) in &self.order[n + 1..] {
                if jx > imax.x + reach {
                    break;
                }
                let (jmin, jmax) = self.bounds[j as usize];
                if jmin.y > imax.y + reach || imin.y > jmax.y + reach {
                    continue;
                }
                let (a, b) = (&shapes[i as usize], &shapes[j as usize]);
                let gap = if rules.bounds_only {
                    aabb_distance(a, b)
                } else {
                    distance(a, b)
                };
                let (ia, ib) = (ids[i as usize], ids[j as usize]);
                let key = (ia.min(ib), ia.max(ib));
                let keep =
                    gap <= rules.margin || (gap <= reach && self.prev.binary_search(&key).is_ok());
                if keep {
                    self.keys.push(key);
                    let (lo, hi) = if ia < ib { (i, j) } else { (j, i) };
                    self.edges.push(Contact { a: lo, b: hi });
                }
            }
        }
        self.keys.sort_unstable();
        self.edges
            .sort_unstable_by_key(|e| (ids[e.a as usize], ids[e.b as usize]));
    }
}

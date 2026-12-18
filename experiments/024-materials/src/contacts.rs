//! Engine-owned wicking contacts: which bodies are close enough to pass water.

use crate::geometry::{Obb, aabb_distance, distance};
use blockloom_core::material_flow::{ContactRules as EngineRules, EdgeSet};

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

pub use blockloom_core::material_flow::Edge as Contact;

/// Broad phase plus exact box gaps, feeding the engine's edge set. Buffers
/// are reused, so a steady scene allocates nothing.
#[derive(Default)]
pub struct Contacts {
    set: EdgeSet,
    candidates: Vec<(u32, u32, f32)>,
    keys: Vec<u64>,
    order: Vec<(f32, u32)>,
    bounds: Vec<(glam::Vec2, glam::Vec2)>,
}

impl Contacts {
    pub fn edges(&self) -> &[Contact] {
        &self.set.edges
    }

    /// Bytes of per-tick scratch: bounds, sweep order, candidates and keys.
    pub fn scratch_bytes(&self) -> usize {
        self.candidates.capacity() * size_of::<(u32, u32, f32)>()
            + self.keys.capacity() * size_of::<u64>()
            + self.order.capacity() * size_of::<(f32, u32)>()
            + self.bounds.capacity() * size_of::<(glam::Vec2, glam::Vec2)>()
    }

    /// Rebuilds edges from body shapes. `ids` are stable per body;
    /// `wicks` false bodies (plain props) never form edges.
    pub fn update(&mut self, shapes: &[Obb], ids: &[u32], wicks: &[bool], rules: ContactRules) {
        let engine = EngineRules {
            margin: rules.margin,
            hysteresis: rules.hysteresis,
        };
        let reach = engine.reach();
        self.bounds.clear();
        self.bounds.extend(shapes.iter().map(|s| s.aabb()));
        self.keys.clear();
        self.keys.extend(ids.iter().map(|&i| i as u64));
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
        self.candidates.clear();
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
                if gap <= reach {
                    self.candidates.push((i, j, gap));
                }
            }
        }
        self.set
            .rebuild(self.candidates.iter().copied(), &self.keys, engine);
    }
}

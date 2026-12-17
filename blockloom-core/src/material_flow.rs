//! Moisture moving between touching bodies (Research study 024).
//!
//! Each body with a [`MoistureSpec`] holds some water against a capacity.
//! Engine-owned contacts join touching bodies into a sparse graph and one
//! rule moves water along every edge, so cloth, soil and a seed need no
//! per-pair blocks. `experiments/024-materials` holds the probe this rule
//! passed before it landed here.

use crate::scene::Mode;
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Ready-made materials. Anything but `Custom` ignores the number fields,
/// so changing a preset here changes every body that uses it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub enum MoisturePreset {
    /// Wicks water along itself.
    #[default]
    Cloth,
    /// Holds water and passes it on.
    Soil,
    /// Sprouts after staying half wet for two seconds.
    Seed,
    /// Always full: a basin or a spring.
    Basin,
    /// Takes no water: waxed cloth, plastic.
    Hydrophobic,
    /// Uses the fields below.
    Custom,
}

/// How a body holds and passes water.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct MoistureSpec {
    pub preset: MoisturePreset,
    /// Water the body can hold.
    #[schema(min = 0, show_if = "preset = Custom")]
    pub capacity: f32,
    /// How fast water crosses into or out of it, per second. 0 takes none.
    #[schema(unit = "/s", min = 0, show_if = "preset = Custom")]
    pub permeability: f32,
    /// Share of held water lost each second.
    #[schema(unit = "/s", min = 0, max = 1, show_if = "preset = Custom")]
    pub evaporation: f32,
    /// Stays full whatever flows out.
    #[schema(show_if = "preset = Custom")]
    pub reservoir: bool,
    /// How wet (0-1) it must stay to sprout. 0 never sprouts.
    #[schema(min = 0, max = 1, show_if = "preset = Custom")]
    pub sprout_at: f32,
    /// Seconds it must stay that wet.
    #[schema(unit = "s", min = 0, show_if = "preset = Custom")]
    pub sprout_after: f32,
    /// How wet (0-1) it starts.
    #[schema(min = 0, max = 1)]
    pub start: f32,
}

impl Default for MoistureSpec {
    fn default() -> Self {
        Self::preset(MoisturePreset::Cloth)
    }
}

impl MoistureSpec {
    /// The preset's own values, with every field filled in.
    pub fn preset(preset: MoisturePreset) -> Self {
        let base = Self {
            preset,
            capacity: 1.0,
            permeability: 1.0,
            evaporation: 0.0,
            reservoir: false,
            sprout_at: 0.0,
            sprout_after: 0.0,
            start: 0.0,
        };
        match preset {
            MoisturePreset::Cloth | MoisturePreset::Soil | MoisturePreset::Custom => base,
            MoisturePreset::Seed => Self {
                sprout_at: 0.5,
                sprout_after: 2.0,
                ..base
            },
            MoisturePreset::Basin => Self {
                reservoir: true,
                start: 1.0,
                ..base
            },
            MoisturePreset::Hydrophobic => Self {
                permeability: 0.0,
                ..base
            },
        }
    }

    pub fn normalize(&mut self) {
        let fix = |v: f32, d: f32| if v.is_finite() { v } else { d };
        self.capacity = fix(self.capacity, 1.0).clamp(0.0, 1.0e6);
        self.permeability = fix(self.permeability, 1.0).clamp(0.0, 1.0e3);
        self.evaporation = fix(self.evaporation, 0.0).clamp(0.0, 1.0);
        self.sprout_at = fix(self.sprout_at, 0.0).clamp(0.0, 1.0);
        self.sprout_after = fix(self.sprout_after, 0.0).clamp(0.0, 3600.0);
        self.start = fix(self.start, 0.0).clamp(0.0, 1.0);
    }

    /// What the solver runs on: the preset's values unless `Custom`, with
    /// this body's own start. `dt` turns the sprout wait into ticks.
    pub fn material(&self, dt: f64) -> Material {
        let s = match self.preset {
            MoisturePreset::Custom => self.clone(),
            p => Self::preset(p),
        };
        let dwell = if s.sprout_at > 0.0 {
            ((s.sprout_after as f64 / dt).round() as u32).max(1)
        } else {
            0
        };
        Material {
            capacity: s.capacity as f64,
            permeability: s.permeability as f64,
            evaporation: s.evaporation as f64,
            reservoir: s.reservoir,
            threshold: s.sprout_at as f64,
            dwell,
        }
    }

    /// Water held at the start, for a body of this spec.
    pub fn start_moisture(&self, material: &Material) -> f64 {
        if material.reservoir {
            material.capacity
        } else {
            material.capacity * self.start as f64
        }
    }
}

/// The solver's view of a material.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material {
    pub capacity: f64,
    /// Per second; edges use the smaller of their two ends.
    pub permeability: f64,
    pub evaporation: f64,
    pub reservoir: bool,
    /// Head (moisture over capacity) that counts towards sprouting.
    pub threshold: f64,
    /// Ticks at `threshold` before it sprouts. 0 never sprouts.
    pub dwell: u32,
}

impl Material {
    pub const fn new(capacity: f64, permeability: f64) -> Self {
        Self {
            capacity,
            permeability,
            evaporation: 0.0,
            reservoir: false,
            threshold: 1.0,
            dwell: 0,
        }
    }
}

/// When two bodies count as touching for water. An edge forms when the gap
/// is under `margin` and holds until it passes `margin + hysteresis`, so a
/// flapping cloth does not flicker.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactRules {
    pub margin: f32,
    pub hysteresis: f32,
}

impl ContactRules {
    /// Pixels in 2D, metres in 3D.
    pub fn for_mode(mode: Mode) -> Self {
        if mode.is_3d() {
            Self {
                margin: 0.05,
                hysteresis: 0.025,
            }
        } else {
            Self {
                margin: 4.0,
                hysteresis: 2.0,
            }
        }
    }

    /// Gaps past this never matter: what a broad phase should search.
    pub fn reach(&self) -> f32 {
        self.margin + self.hysteresis
    }
}

/// An edge between two nodes by index, `a` first by stable key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    pub a: u32,
    pub b: u32,
}

/// The wicking edges, kept between ticks for hysteresis. Buffers are reused,
/// so a steady scene allocates nothing.
#[derive(Debug, Default)]
pub struct EdgeSet {
    pub edges: Vec<Edge>,
    prev: Vec<(u64, u64)>,
    keys: Vec<(u64, u64)>,
}

impl EdgeSet {
    /// Rebuilds from candidate pairs `(i, j, gap)`. `keys` are stable per
    /// node (an id, not a list position), so results do not depend on the
    /// order bodies were listed in.
    pub fn rebuild(
        &mut self,
        candidates: impl IntoIterator<Item = (u32, u32, f32)>,
        keys: &[u64],
        rules: ContactRules,
    ) {
        std::mem::swap(&mut self.prev, &mut self.keys);
        self.keys.clear();
        self.edges.clear();
        for (i, j, gap) in candidates {
            if i == j {
                continue;
            }
            let (ki, kj) = (keys[i as usize], keys[j as usize]);
            let key = (ki.min(kj), ki.max(kj));
            let keep = gap <= rules.margin
                || (gap <= rules.reach() && self.prev.binary_search(&key).is_ok());
            if keep {
                self.keys.push(key);
                let (a, b) = if ki < kj { (i, j) } else { (j, i) };
                self.edges.push(Edge { a, b });
            }
        }
        self.keys.sort_unstable();
        self.keys.dedup();
        self.edges
            .sort_unstable_by_key(|e| (keys[e.a as usize], keys[e.b as usize]));
        self.edges.dedup();
    }

    /// Forgets every edge, as after a scene switch.
    pub fn clear(&mut self) {
        self.edges.clear();
        self.prev.clear();
        self.keys.clear();
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Node {
    pub material: Material,
    pub moisture: f64,
    pub wet_ticks: u32,
    pub sprouted: bool,
}

impl Node {
    pub fn new(material: Material, moisture: f64) -> Self {
        Self {
            material,
            moisture: moisture.clamp(0.0, material.capacity),
            wet_ticks: 0,
            sprouted: false,
        }
    }

    /// How full it is, 0-1.
    pub fn head(&self) -> f64 {
        if self.material.capacity > 0.0 {
            self.moisture / self.material.capacity
        } else {
            0.0
        }
    }
}

/// Transport state. Every buffer is kept between ticks.
#[derive(Debug, Default)]
pub struct Flow {
    pub nodes: Vec<Node>,
    /// Water the reservoirs and outside writes put in, total.
    pub supplied: f64,
    /// Water lost to evaporation, total.
    pub evaporated: f64,
    /// Water held when the nodes were set.
    pub initial: f64,
    /// Nodes that sprouted on the last step.
    pub sprouted_now: Vec<u32>,
    flows: Vec<f64>,
    out: Vec<f64>,
    inn: Vec<f64>,
}

impl Flow {
    /// Starts empty, reservoirs full.
    pub fn new(materials: impl IntoIterator<Item = Material>) -> Self {
        let mut flow = Self::default();
        flow.reset(materials.into_iter().map(|m| {
            let start = if m.reservoir { m.capacity } else { 0.0 };
            Node::new(m, start)
        }));
        flow
    }

    /// Replaces every node and zeroes the books.
    pub fn reset(&mut self, nodes: impl IntoIterator<Item = Node>) {
        self.nodes.clear();
        self.nodes.extend(nodes);
        self.supplied = 0.0;
        self.evaporated = 0.0;
        self.initial = self.total();
        // Room for every sprout at once, so the tick one fires allocates nothing.
        let sprouters = self.nodes.iter().filter(|n| n.material.dwell > 0).count();
        self.sprouted_now.clear();
        self.sprouted_now.reserve(sprouters);
    }

    pub fn total(&self) -> f64 {
        self.nodes.iter().map(|n| n.moisture).sum()
    }

    /// Water unaccounted for: zero when nothing leaked.
    pub fn imbalance(&self) -> f64 {
        self.total() + self.evaporated - self.supplied - self.initial
    }

    /// Sets a node's moisture from outside (a block, a script), counting
    /// the change as supplied so the books stay honest.
    pub fn set_moisture(&mut self, node: usize, moisture: f64) {
        let n = &mut self.nodes[node];
        let next = moisture.clamp(0.0, n.material.capacity);
        self.supplied += next - n.moisture;
        n.moisture = next;
        n.wet_ticks = 0;
    }

    /// One fixed step. Flows come from the old state, then each edge is
    /// scaled so no node goes below empty or above full.
    pub fn step(&mut self, edges: &[Edge], dt: f64) {
        let n = self.nodes.len();
        self.flows.clear();
        self.out.clear();
        self.out.resize(n, 0.0);
        self.inn.clear();
        self.inn.resize(n, 0.0);
        for e in edges {
            let (a, b) = (&self.nodes[e.a as usize], &self.nodes[e.b as usize]);
            let k = a.material.permeability.min(b.material.permeability);
            let c = a.material.capacity.min(b.material.capacity);
            let q = k * dt * c * (a.head() - b.head());
            let (from, to) = if q >= 0.0 { (e.a, e.b) } else { (e.b, e.a) };
            self.out[from as usize] += q.abs();
            self.inn[to as usize] += q.abs();
            self.flows.push(q);
        }
        for i in 0..n {
            let node = &self.nodes[i];
            let out_limit = node.moisture;
            let in_limit = (node.material.capacity - node.moisture).max(0.0);
            self.out[i] = if self.out[i] > out_limit {
                out_limit / self.out[i]
            } else {
                1.0
            };
            self.inn[i] = if self.inn[i] > in_limit {
                in_limit / self.inn[i]
            } else {
                1.0
            };
        }
        for (e, q) in edges.iter().zip(&self.flows) {
            let (from, to) = if *q >= 0.0 { (e.a, e.b) } else { (e.b, e.a) };
            let moved = q.abs() * self.out[from as usize].min(self.inn[to as usize]);
            self.nodes[from as usize].moisture -= moved;
            self.nodes[to as usize].moisture += moved;
        }
        self.sprouted_now.clear();
        for (i, node) in self.nodes.iter_mut().enumerate() {
            let m = &node.material;
            if m.reservoir {
                self.supplied += m.capacity - node.moisture;
                node.moisture = m.capacity;
            } else if m.evaporation > 0.0 {
                let lost = node.moisture * (m.evaporation * dt).min(1.0);
                node.moisture -= lost;
                self.evaporated += lost;
            }
            if m.dwell == 0 || node.sprouted {
                continue;
            }
            if node.head() >= m.threshold {
                node.wet_ticks += 1;
                if node.wet_ticks >= m.dwell {
                    node.sprouted = true;
                    self.sprouted_now.push(i as u32);
                }
            } else {
                node.wet_ticks = 0;
            }
        }
    }

    /// Bytes kept between ticks, buffers included.
    pub fn state_bytes(&self) -> usize {
        self.nodes.capacity() * size_of::<Node>()
            + (self.flows.capacity() + self.out.capacity() + self.inn.capacity()) * size_of::<f64>()
            + self.sprouted_now.capacity() * size_of::<u32>()
    }
}

/// Whether a `when [actor] sprouts` field names the actor that grew:
/// empty is the strand's own actor `me`, otherwise an id or a name.
pub fn names_actor(want: &str, me: &str, id: &str, name: &str) -> bool {
    let want = want.trim();
    if want.is_empty() {
        id == me
    } else {
        want == id || want.eq_ignore_ascii_case(name)
    }
}

/// The actor id a `set moisture of` field means: empty is the running
/// actor `me`, otherwise an id or a name in this tick's sensors. Text that
/// names nobody is kept as typed, and the runtime finds no node for it.
pub fn target_id(me: &str, target: &str) -> String {
    let target = target.trim();
    if target.is_empty() {
        return me.to_string();
    }
    crate::sense::read(|s| s.find_id(target).map(str::to_string))
        .unwrap_or_else(|| target.to_string())
}

/// One wet body, as blocks read it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct MoistureReading {
    /// 0-1.
    pub head: f32,
    pub sprouted: bool,
}

/// Every body with a Moisture component, by actor id, sampled on the fixed
/// tick.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MoistureSense {
    pub bodies: HashMap<String, MoistureReading>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 1.0 / 60.0;

    fn chain(n: usize) -> Vec<Edge> {
        (0..n as u32 - 1).map(|i| Edge { a: i, b: i + 1 }).collect()
    }

    #[test]
    fn basin_to_seed_sprouts_and_balances() {
        let spec = |p| MoistureSpec::preset(p).material(DT);
        let mut mats = vec![spec(MoisturePreset::Basin)];
        mats.extend((0..3).map(|_| spec(MoisturePreset::Cloth)));
        mats.push(spec(MoisturePreset::Seed));
        let mut flow = Flow::new(mats);
        let edges = chain(5);
        let mut sprouted = None;
        for tick in 1..=3600 {
            flow.step(&edges, DT);
            if flow.sprouted_now.contains(&4) {
                sprouted = Some(tick);
            }
            assert!(flow.imbalance().abs() < 1e-9);
        }
        let tick = sprouted.expect("seed sprouts");
        assert!(tick > 120, "{tick}");
        assert!(flow.nodes[4].sprouted);
    }

    #[test]
    fn hydrophobic_blocks_and_never_overfills() {
        let spec = |p| MoistureSpec::preset(p).material(DT);
        let mut flow = Flow::new([
            spec(MoisturePreset::Basin),
            spec(MoisturePreset::Hydrophobic),
            spec(MoisturePreset::Seed),
        ]);
        let edges = chain(3);
        for _ in 0..3600 {
            flow.step(&edges, DT);
        }
        assert_eq!(flow.nodes[2].moisture, 0.0);

        // A fast pair still clamps to empty and full.
        let fast = Material::new(1.0, 1000.0);
        let mut flow = Flow::new([
            Material {
                reservoir: true,
                ..fast
            },
            fast,
            fast,
        ]);
        let star = [
            Edge { a: 0, b: 1 },
            Edge { a: 0, b: 2 },
            Edge { a: 1, b: 2 },
        ];
        for _ in 0..100 {
            flow.step(&star, DT);
            for n in &flow.nodes {
                assert!((0.0..=1.0 + 1e-12).contains(&n.moisture));
            }
        }
    }

    #[test]
    fn edges_hold_with_hysteresis() {
        let rules = ContactRules {
            margin: 0.2,
            hysteresis: 0.05,
        };
        let keys = [10, 20];
        let mut set = EdgeSet::default();
        set.rebuild([(0, 1, 0.22)], &keys, rules);
        assert!(set.edges.is_empty(), "never formed past the margin");
        set.rebuild([(1, 0, 0.1)], &keys, rules);
        assert_eq!(set.edges, [Edge { a: 0, b: 1 }]);
        set.rebuild([(0, 1, 0.24)], &keys, rules);
        assert_eq!(set.edges.len(), 1, "held inside the hysteresis band");
        set.rebuild([(0, 1, 0.26)], &keys, rules);
        assert!(set.edges.is_empty());
    }

    #[test]
    fn custom_spec_only_counts_when_custom() {
        let mut spec = MoistureSpec::preset(MoisturePreset::Cloth);
        spec.permeability = 0.0;
        assert_eq!(spec.material(DT).permeability, 1.0);
        spec.preset = MoisturePreset::Custom;
        assert_eq!(spec.material(DT).permeability, 0.0);
        assert_eq!(
            MoistureSpec::preset(MoisturePreset::Seed)
                .material(DT)
                .dwell,
            120
        );
    }
}

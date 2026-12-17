//! Sparse contact transport: one moisture scalar per body, flow along edges.

use crate::contacts::Contact;

/// What a body is made of, as far as water goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material {
    /// Water the body can hold.
    pub capacity: f64,
    /// How fast water crosses into or out of it, per second. 0 is hydrophobic.
    pub permeability: f64,
    /// Fraction of held water lost per second.
    pub evaporation: f64,
    /// Holds its head at full: a basin or a spring.
    pub reservoir: bool,
    /// Head (moisture over capacity) that counts as wet enough to sprout.
    pub threshold: f64,
    /// Ticks the head must stay at `threshold` before it sprouts. 0 never sprouts.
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

#[derive(Debug, Clone, Copy)]
pub struct Node {
    pub material: Material,
    pub moisture: f64,
    pub wet_ticks: u32,
    pub sprouted: bool,
}

impl Node {
    pub fn head(&self) -> f64 {
        if self.material.capacity > 0.0 {
            self.moisture / self.material.capacity
        } else {
            0.0
        }
    }
}

/// Transport state. Every buffer is kept between ticks.
#[derive(Default)]
pub struct Flow {
    pub nodes: Vec<Node>,
    /// Water the reservoirs put in, total.
    pub supplied: f64,
    /// Water lost to evaporation, total.
    pub evaporated: f64,
    /// Water at the start, for the balance check.
    pub initial: f64,
    flows: Vec<f64>,
    out: Vec<f64>,
    inn: Vec<f64>,
    /// Indices of nodes that sprouted on the last step.
    pub sprouted_now: Vec<u32>,
}

impl Flow {
    pub fn new(materials: impl IntoIterator<Item = Material>) -> Self {
        let mut flow = Self::default();
        flow.nodes
            .extend(materials.into_iter().map(|material| Node {
                moisture: if material.reservoir {
                    material.capacity
                } else {
                    0.0
                },
                material,
                wet_ticks: 0,
                sprouted: false,
            }));
        flow.initial = flow.total();
        // Room for every sprout at once, so the tick one fires allocates nothing.
        let sprouters = flow.nodes.iter().filter(|n| n.material.dwell > 0).count();
        flow.sprouted_now.reserve(sprouters);
        flow
    }

    pub fn total(&self) -> f64 {
        self.nodes.iter().map(|n| n.moisture).sum()
    }

    /// Water unaccounted for: zero when nothing leaked.
    pub fn imbalance(&self) -> f64 {
        self.total() + self.evaporated - self.supplied - self.initial
    }

    /// Sets a node's moisture from outside (a block, a script), keeping the
    /// balance honest by counting it as supplied.
    pub fn set_moisture(&mut self, node: usize, moisture: f64) {
        let n = &mut self.nodes[node];
        let next = moisture.clamp(0.0, n.material.capacity);
        self.supplied += next - n.moisture;
        n.moisture = next;
    }

    /// One fixed step. Flows are worked out from the old state, then
    /// clamped so no node goes below empty or above full.
    pub fn step(&mut self, edges: &[Contact], dt: f64) {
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
        // Scale each edge by the tighter of its source's and sink's limits.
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

    /// Bytes of state kept between ticks, buffers included.
    pub fn state_bytes(&self) -> usize {
        self.nodes.capacity() * size_of::<Node>()
            + (self.flows.capacity() + self.out.capacity() + self.inn.capacity()) * size_of::<f64>()
            + self.sprouted_now.capacity() * size_of::<u32>()
    }
}

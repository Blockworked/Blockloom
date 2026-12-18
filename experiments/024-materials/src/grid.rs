//! The local-grid alternative: bodies rasterised into square cells, water
//! diffusing between neighbouring wet-able cells.

use crate::geometry::Obb;
use crate::sparse::Material;
use glam::Vec2;

/// No body in this cell.
const AIR: u32 = u32::MAX;

pub struct Grid {
    pub cell: f32,
    pub width: usize,
    pub height: usize,
    pub origin: Vec2,
    /// Body index per cell, or `AIR`.
    pub owner: Vec<u32>,
    pub moisture: Vec<f64>,
    capacity: Vec<f64>,
    permeability: Vec<f64>,
    next: Vec<f64>,
    pub supplied: f64,
    pub initial: f64,
    materials: Vec<Material>,
}

impl Grid {
    /// Cells take the first body whose box holds their centre. Each body's
    /// capacity is spread over its area, so a cell holds its share.
    pub fn rasterise(
        shapes: &[Obb],
        materials: &[Material],
        origin: Vec2,
        size: Vec2,
        cell: f32,
    ) -> Self {
        let width = (size.x / cell).ceil() as usize;
        let height = (size.y / cell).ceil() as usize;
        let mut owner = vec![AIR; width * height];
        for y in 0..height {
            for x in 0..width {
                let p = origin + Vec2::new(x as f32 + 0.5, y as f32 + 0.5) * cell;
                if let Some(i) = shapes.iter().position(|s| s.contains(p)) {
                    owner[y * width + x] = i as u32;
                }
            }
        }
        let area = cell as f64 * cell as f64;
        let mut capacity = vec![0.0; owner.len()];
        let mut permeability = vec![0.0; owner.len()];
        let mut moisture = vec![0.0; owner.len()];
        for (i, &o) in owner.iter().enumerate() {
            if o == AIR {
                continue;
            }
            let m = &materials[o as usize];
            capacity[i] = m.capacity * area / shapes[o as usize].area() as f64;
            // Keeps one unit of length crossing in about the same time as a
            // one-unit body does in the sparse graph.
            permeability[i] = m.permeability / (cell as f64 * cell as f64);
            if m.reservoir {
                moisture[i] = capacity[i];
            }
        }
        let initial = moisture.iter().sum();
        Self {
            cell,
            width,
            height,
            origin,
            owner,
            next: moisture.clone(),
            moisture,
            capacity,
            permeability,
            supplied: 0.0,
            initial,
            materials: materials.to_vec(),
        }
    }

    /// Takes each body's water from `old` and spreads it over this grid's
    /// cells for that body, by capacity. Keeps the books.
    pub fn carry_from(&mut self, old: &Grid) {
        let bodies = self.materials.len();
        let (mut water, mut cap) = (vec![0.0; bodies], vec![0.0; bodies]);
        for (i, &o) in old.owner.iter().enumerate() {
            if o != AIR {
                water[o as usize] += old.moisture[i];
            }
        }
        for (i, &o) in self.owner.iter().enumerate() {
            if o != AIR {
                cap[o as usize] += self.capacity[i];
            }
        }
        for (i, &o) in self.owner.iter().enumerate() {
            if o != AIR && cap[o as usize] > 0.0 {
                self.moisture[i] = water[o as usize] * self.capacity[i] / cap[o as usize];
            }
        }
        self.initial = old.initial;
        self.supplied = old.supplied;
    }

    pub fn cells(&self) -> usize {
        self.owner.len()
    }

    pub fn total(&self) -> f64 {
        self.moisture.iter().sum()
    }

    pub fn imbalance(&self) -> f64 {
        self.total() - self.supplied - self.initial
    }

    /// Mean head over a body's cells; 0 for a body no cell landed in.
    pub fn head_of(&self, body: u32) -> f64 {
        let (mut m, mut c) = (0.0, 0.0);
        for (i, &o) in self.owner.iter().enumerate() {
            if o == body {
                m += self.moisture[i];
                c += self.capacity[i];
            }
        }
        if c > 0.0 { m / c } else { 0.0 }
    }

    fn head(&self, i: usize) -> f64 {
        if self.capacity[i] > 0.0 {
            self.moisture[i] / self.capacity[i]
        } else {
            0.0
        }
    }

    /// One fixed step, split into as many substeps as explicit diffusion
    /// needs to stay stable.
    pub fn step(&mut self, dt: f64) {
        let k_max = self.permeability.iter().cloned().fold(0.0, f64::max);
        let subs = ((4.0 * k_max * dt) / 0.5).ceil().max(1.0) as usize;
        let h = dt / subs as f64;
        for _ in 0..subs {
            self.substep(h);
        }
    }

    fn substep(&mut self, dt: f64) {
        self.next.copy_from_slice(&self.moisture);
        let w = self.width;
        for y in 0..self.height {
            for x in 0..w {
                let i = y * w + x;
                if self.owner[i] == AIR {
                    continue;
                }
                // Right and up neighbours, so each face is visited once.
                for j in [
                    (x + 1 < w).then(|| i + 1),
                    (y + 1 < self.height).then(|| i + w),
                ]
                .into_iter()
                .flatten()
                {
                    if self.owner[j] == AIR {
                        continue;
                    }
                    let k = self.permeability[i].min(self.permeability[j]);
                    let c = self.capacity[i].min(self.capacity[j]);
                    let mut q = k * dt * c * (self.head(i) - self.head(j));
                    // Clamp against the old state, like the sparse solver.
                    q = if q > 0.0 {
                        q.min(self.moisture[i] / 4.0)
                            .min((self.capacity[j] - self.moisture[j]) / 4.0)
                    } else {
                        q.max(-self.moisture[j] / 4.0)
                            .max(-(self.capacity[i] - self.moisture[i]) / 4.0)
                    };
                    self.next[i] -= q;
                    self.next[j] += q;
                }
            }
        }
        std::mem::swap(&mut self.moisture, &mut self.next);
        for (i, &o) in self.owner.iter().enumerate() {
            if o != AIR && self.materials[o as usize].reservoir {
                self.supplied += self.capacity[i] - self.moisture[i];
                self.moisture[i] = self.capacity[i];
            }
        }
    }

    pub fn state_bytes(&self) -> usize {
        self.owner.capacity() * size_of::<u32>()
            + (self.moisture.capacity()
                + self.capacity.capacity()
                + self.permeability.capacity()
                + self.next.capacity())
                * size_of::<f64>()
    }
}

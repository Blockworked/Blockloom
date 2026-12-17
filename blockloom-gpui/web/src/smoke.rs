//! `puff smoke`: a small rising density plane per puff, stepped by the
//! core's `SmokeGrid` in the wind and drawn as a grey sprite, as desktop's
//! destruction systems do. The oldest puff makes room past the cap.

use std::collections::VecDeque;

use blockloom_core::destruction::{GRID, SMOKE_CAP, SmokeGrid, Vec2, Vec3};

#[derive(Default)]
pub struct Smoke {
    grids: VecDeque<(u64, SmokeGrid)>,
    serial: u64,
    /// Whether the page last got any puffs, so it hears once when the last
    /// one fades.
    shown: bool,
}

impl Smoke {
    pub fn puff(&mut self, at: [f32; 3], radius: f32, strength: f32) {
        let Some(grid) = SmokeGrid::new(Vec3::from(at), radius, strength) else {
            return;
        };
        if self.grids.len() >= SMOKE_CAP {
            self.grids.pop_front();
        }
        self.serial += 1;
        self.grids.push_back((self.serial, grid));
    }

    /// Drifts every puff in the air where it stands and drops the spent
    /// ones.
    pub fn step(&mut self, dt: f32, air: impl Fn([f32; 3]) -> [f32; 3]) {
        for (_, grid) in &mut self.grids {
            let wind = air(grid.at.to_array());
            grid.step(dt, Vec2::new(wind[0], wind[1]));
        }
        self.grids
            .retain(|(_, grid)| grid.age < 20.0 && grid.density.iter().any(|d| *d > 0.005));
    }

    /// A new scene drops every puff, as desktop clears them on rebuild.
    pub fn clear(&mut self) {
        self.grids.clear();
    }

    /// `[serial, x, y, z, radius]` for each puff, oldest first, with its
    /// grid's alpha after: `GRID * GRID` bytes a puff, top row first, as
    /// desktop's `smoke_pixels` writes them. Sends no puffs once, then
    /// nothing until another puff.
    pub fn snapshot(&mut self) -> Option<(String, Vec<u8>)> {
        if self.grids.is_empty() && !self.shown {
            return None;
        }
        self.shown = !self.grids.is_empty();
        let mut alpha = Vec::with_capacity(self.grids.len() * GRID * GRID);
        for (_, grid) in &self.grids {
            for y in (0..GRID).rev() {
                for x in 0..GRID {
                    alpha.push((grid.density[y * GRID + x].clamp(0.0, 1.0) * 180.0) as u8);
                }
            }
        }
        let list: Vec<_> = self
            .grids
            .iter()
            .map(|(serial, g)| (*serial, g.at.x, g.at.y, g.at.z, g.radius))
            .collect();
        Some((serde_json::to_string(&list).ok()?, alpha))
    }
}

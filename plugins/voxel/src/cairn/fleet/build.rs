//! Picks use the last visible pose. Edits keep a stable local frame as the grid grows.
use super::*;
use crate::cairn::controls::Ghost;
use crate::ray::Hit;

#[derive(Clone, Copy, Debug)]
pub(in crate::cairn) struct Target {
    pub ship: Option<usize>,
    pub hit: Hit,
    pub block: u16,
}
impl Target {
    pub(in crate::cairn) fn is_helm(self) -> bool {
        self.ship.is_some_and(|i| i < NAMES.len()) && self.hit.cell == [7, 6, 22]
    }
}
impl Fleet {
    pub(in crate::cairn) fn pick(
        &self,
        eye: [f32; 3],
        dir: [f32; 3],
        reach: f32,
        mut best: Option<Target>,
    ) -> Option<Target> {
        for (i, s) in self.ships.iter().enumerate() {
            let pose = s.previous;
            let d = eye[1] - pose.position[1];
            if d < s.low - reach
                || d > s.high + reach
                || (eye[0] - pose.position[0]).hypot(eye[2] - pose.position[2]) > s.radius + reach
            {
                continue;
            }
            let local = pose.local(eye);
            let origin = [0, 1, 2].map(|k| local[k] + s.offset[k] as f32);
            let limit = best.map_or(reach, |t| t.hit.distance);
            if let Some(mut hit) = crate::ray::cast(
                &s.grid,
                origin,
                (pose.q.inverse() * V::from(dir)).to_array(),
                limit,
            ) && hit.distance < limit
            {
                let block = s.grid.get(hit.cell);
                hit.cell = [0, 1, 2].map(|k| hit.cell[k] - s.offset[k]);
                best = Some(Target {
                    ship: Some(i),
                    hit,
                    block,
                });
            }
        }
        best
    }
    pub(in crate::cairn) fn name(&self, i: usize) -> &'static str {
        NAMES.get(i).copied().unwrap_or("Fallen section")
    }
    pub(in crate::cairn) fn clear_of_ships(&self, p: [f32; 3]) -> bool {
        !self
            .ships
            .iter()
            .any(|s| s.overlaps(s.pose, p, Q::IDENTITY))
    }
    pub(in crate::cairn) fn fit(
        &self,
        w: &World,
        i: usize,
        p: [i32; 3],
        player: [f32; 3],
        height: f32,
    ) -> Option<Ghost> {
        let s = &self.ships[i];
        let center = p.map(|v| v as f32 + 0.5);
        let loc = s.previous.local(player);
        let at = s.pose.world(center);
        if s.block_at(p) != 0
            || (i < NAMES.len()
                && ((center[0] - PIVOT[0]).hypot(center[2] - PIVOT[2]) > 24.
                    || !(-6..=36).contains(&p[1])))
            || !(1.5..=2999.5).contains(&at[1])
            || (i < NAMES.len() && p[0] == 7 && p[2] == 22 && (7..=8).contains(&p[1]))
            || (0..3).all(|k| (center[k] - loc[k]).abs() < [0.86, 0.5 + height * 0.5, 0.86][k])
            || contact::world_blocked(w, at, s.pose.q)
            || self
                .ships
                .iter()
                .any(|other| other.id != s.id && other.overlaps(other.pose, at, s.pose.q))
        {
            return None;
        }
        Some(Ghost {
            previous: s.previous.world(center),
            current: at,
            from: blockloom_engine::bevy::prelude::Quat::from_array(s.previous.q.to_array()),
            to: blockloom_engine::bevy::prelude::Quat::from_array(s.pose.q.to_array()),
        })
    }
    pub(in crate::cairn) fn edit(
        &mut self,
        w: &mut World,
        i: usize,
        p: [i32; 3],
        block: u16,
    ) -> Result<bool, &'static str> {
        if i < NAMES.len() && p == [7, 6, 22] {
            return Err("The helm holds this ship together. Choose another block.");
        }
        if block == 28 {
            return Err("Water needs a fixed surface. Place it on land.");
        }
        self.edit_piece(w, i, p, block)
    }
}

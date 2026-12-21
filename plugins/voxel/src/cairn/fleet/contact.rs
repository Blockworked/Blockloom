//! Collision against occupied cells, including the open space inside a hull.
use super::*;

pub(super) fn solid(id: u16) -> bool {
    !matches!(id, 0 | 28..=32)
}

// Test only the cells inside the rotated cube's bounds.
fn intersects(grid: impl Fn([i32; 3]) -> bool, p: [f32; 3], q: Q) -> bool {
    use rapier3d::{
        math::Pose as Iso,
        parry::{query, shape::Cuboid},
    };
    let cube = Cuboid::new(V::splat(0.49975));
    let center = V::from(p);
    let transform = Iso::from_parts(center, q);
    let lo = (center - V::splat(0.8661)).floor().as_ivec3().to_array();
    let hi = (center + V::splat(0.8661)).floor().as_ivec3().to_array();
    for x in lo[0]..=hi[0] {
        for y in lo[1]..=hi[1] {
            for z in lo[2]..=hi[2] {
                if grid([x, y, z])
                    && query::intersection_test(
                        &transform,
                        &cube,
                        &Iso::translation(x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5),
                        &cube,
                    )
                    .map_or(true, |hit| hit.intersecting)
                {
                    return true;
                }
            }
        }
    }
    false
}

pub(super) fn world_solid(w: &World, p: [i32; 3]) -> bool {
    solid(
        w.grid
            .get([0, 1, 2].map(|k| p[k] + w.shift[k] - w.origin[k] as i32)),
    )
}
pub(super) fn world_blocked(w: &World, center: [f32; 3], q: Q) -> bool {
    intersects(|p| world_solid(w, p), center, q)
}

impl Ship {
    pub(super) fn refresh(&mut self) {
        self.blocks = self
            .grid
            .solid_cells()
            .into_iter()
            .map(|(p, _)| [0, 1, 2].map(|k| (p[k] - self.offset[k]) as f32 + 0.5))
            .collect();
        // Only cells in the envelope contribute lift, so a tall stone mast cannot fly.
        let fabric = self
            .grid
            .solid_cells()
            .into_iter()
            .filter(|(p, id)| {
                let [x, y, z] = [0, 1, 2].map(|k| p[k] - self.offset[k]);
                let r = 4 * ((x - 7).pow(2) + (y - 17).pow(2)) + (z - 15).pow(2);
                (132..=196).contains(&r) && matches!(id, 10 | 11 | 12 | 13 | 23)
            })
            .count();
        self.lift = fabric >= 100 && fabric * 5 >= self.blocks.len();
        self.radius = self
            .blocks
            .iter()
            .map(|&p| (V::from(p) - V::from(PIVOT)).length() + 0.867)
            .fold(0., f32::max);
        self.low = -self.radius;
        self.high = self.radius;
    }
    pub(super) fn block_at(&self, p: [i32; 3]) -> u16 {
        self.grid.get([0, 1, 2].map(|k| p[k] + self.offset[k]))
    }
    pub(super) fn overlaps(&self, pose: Pose, center: [f32; 3], q: Q) -> bool {
        let dy = center[1] - pose.position[1];
        if dy < self.low - 0.51
            || dy > self.high + 0.51
            || (pose.position[0] - center[0]).hypot(pose.position[2] - center[2])
                > self.radius + 0.72
        {
            return false;
        }
        intersects(
            |p| self.block_at(p) != 0,
            pose.local(center),
            pose.q.inverse() * q,
        )
    }
    pub(super) fn blocked(&self, w: &World, pose: Pose, ships: &[Ship]) -> bool {
        let [x, y, z] = pose.position;
        if y + self.low < 1. || y + self.high > 3000. {
            return true;
        }
        for other in ships {
            let [ox, oy, oz] = other.pose.position;
            if self.id == other.id
                || y + self.low >= oy + other.high
                || y + self.high <= oy + other.low
                || (x - ox).hypot(z - oz) > self.radius + other.radius
            {
                continue;
            }
            if self
                .blocks
                .iter()
                .any(|&p| other.overlaps(other.pose, pose.world(p), pose.q))
            {
                return true;
            }
        }
        let r = self.radius.ceil() as i32 + 1;
        let gx = x.floor() as i32 + w.shift[0] - w.origin[0] as i32;
        let gz = z.floor() as i32 + w.shift[2] - w.origin[2] as i32;
        let lo = (y + self.low).floor() as i32;
        let hi = (y + self.high).ceil() as i32;
        // Open sky is common. Test sparse player builds directly in ship space.
        if lo >= 512
            && (lo >= 2048
                || hi < 1024
                || !sky::overlaps(seed32(w.seed), gx - r, gz - r, 2 * r + 1, lo, hi))
        {
            return w
                .grid
                .horizon_edits(gx - r, gz - r, 2 * r + 1)
                .iter()
                .any(|(p, id)| {
                    solid(*id)
                        && (lo..hi).contains(&p[1])
                        && self.overlaps(
                            pose,
                            [0, 1, 2]
                                .map(|k| (p[k] - w.shift[k] + w.origin[k] as i32) as f32 + 0.5),
                            Q::IDENTITY,
                        )
                });
        }
        self.blocks
            .iter()
            .any(|&p| world_blocked(w, pose.world(p), pose.q))
    }
}

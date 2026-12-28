//! Per-camera draw distance for moving bodies. The host still owns their physics.
use crate::{Value, World, assembly, fracture, grid, json};
use std::collections::BTreeSet;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Body {
    Member(u64),
    Fragment(u64),
}

impl Body {
    fn name(self) -> String {
        match self {
            Self::Member(id) => assembly::name(id),
            Self::Fragment(id) => fracture::name(id),
        }
    }

    fn present(self, world: &World) -> bool {
        match self {
            Self::Member(id) => world.assemblies.contains_key(&id),
            Self::Fragment(id) => world.fragments.contains_key(&id),
        }
    }
}

struct View {
    at: [f64; 3],
    focal: f64,
}

impl View {
    fn read(view: &Value) -> Option<Self> {
        let at = crate::serde_json_from::<[f64; 3]>(view["position"].clone()).ok()?;
        let height = view["viewport_height"].as_f64()?;
        let angle = view["fov_y"].as_f64()?;
        if height <= 0. || !(1.0..=179.0).contains(&angle) {
            return None;
        }
        Some(Self {
            at,
            focal: height * 0.5 / (angle.to_radians() * 0.5).tan(),
        })
    }
}

struct Bounds {
    centre: [f64; 3],
    radius: f64,
}

impl Bounds {
    fn for_grid(
        grid: &grid::Snapshot,
        voxel: f32,
        at: [f32; 3],
        turn: [f32; 4],
        pivot: [f32; 3],
    ) -> Self {
        let half = grid.size.map(|side| side as f32 * 0.5 * voxel);
        let local = [0, 1, 2].map(|i| grid.min[i] as f32 * voxel + half[i] - pivot[i]);
        let offset = fracture::rotate(turn, local);
        Self {
            centre: [0, 1, 2].map(|i| f64::from(at[i]) + f64::from(offset[i])),
            radius: half
                .into_iter()
                .map(|h| f64::from(h).powi(2))
                .sum::<f64>()
                .sqrt(),
        }
    }

    fn distance(&self, at: [f64; 3]) -> f64 {
        (0..3)
            .map(|i| (at[i] - self.centre[i]).powi(2))
            .sum::<f64>()
            .sqrt()
            - self.radius
    }

    fn near_page(&self, world: &World, hidden: bool) -> bool {
        let page = |pad: f64| {
            [0, 1, 2].map(|i| {
                let cell = (self.centre[i] + pad - f64::from(world.origin[i]))
                    / f64::from(world.voxel)
                    + f64::from(world.shift[i]);
                (cell / f64::from(grid::SECTION)).floor() as i32
            })
        };
        let lo = page(-self.radius);
        let hi = page(self.radius);
        world.visible.range(lo..=hi).any(|p| {
            // A returning section may still be waiting for its first mesh budget.
            (1..3).all(|i| (lo[i]..=hi[i]).contains(&p[i]))
                && (!hidden || !world.pending.contains(p))
        })
    }

    fn show(&self, world: &World, view: &View, viewers: &[[f64; 3]], hidden: bool) -> bool {
        let distance = self.distance(view.at);
        let voxel = f64::from(world.voxel);
        let reach = (voxel * 8.).max(4.);
        if distance <= reach || viewers.iter().any(|&at| self.distance(at) <= reach) {
            return true;
        }
        let limit = f64::from(world.settings.visual_radius() * grid::SECTION) * voxel;
        let min_pixels = f64::from(world.settings.member_pixels);
        let pixels = view.focal * (2. * self.radius) / distance;
        // A hidden body must move farther inside both thresholds to return.
        let in_range = distance <= limit * if hidden { 0.9 } else { 1. };
        let large = pixels >= min_pixels * if hidden { 1.25 } else { 1. };
        (in_range && large) || self.near_page(world, hidden)
    }
}

impl World {
    pub(super) fn member_view(
        &mut self,
        view: &Value,
        viewers: &[[f64; 3]],
        effects: &mut Vec<Value>,
    ) {
        if self.assemblies.is_empty() && self.fragments.is_empty() {
            self.hidden_bodies.clear();
            return;
        }
        let mut hidden = BTreeSet::new();
        if self.settings.streamed
            && let Some(view) = View::read(view)
        {
            for (&id, member) in &self.assemblies {
                if self.pilot.as_ref().is_some_and(|seat| seat.assembly == id) {
                    continue;
                }
                let body = Body::Member(id);
                let bounds = Bounds::for_grid(
                    &member.grid,
                    self.voxel,
                    member.position,
                    member.rotation,
                    member.pivot,
                );
                if !bounds.show(self, &view, viewers, self.hidden_bodies.contains(&body)) {
                    hidden.insert(body);
                }
            }
            // Keep a connected machine together, including a pilot's driven links.
            loop {
                let before = hidden.len();
                for joint in self.joints.values() {
                    let (a, b) = (Body::Member(joint.a), Body::Member(joint.b));
                    if !hidden.contains(&a) || !hidden.contains(&b) {
                        hidden.remove(&a);
                        hidden.remove(&b);
                    }
                }
                if hidden.len() == before {
                    break;
                }
            }
            for (&id, fragment) in &self.fragments {
                if self.pending_fragments.contains_key(&id) {
                    continue;
                }
                let body = Body::Fragment(id);
                let bounds = Bounds::for_grid(
                    &fragment.grid,
                    self.voxel,
                    fragment.origin,
                    fragment.rotation,
                    [0.; 3],
                );
                if !bounds.show(self, &view, viewers, self.hidden_bodies.contains(&body)) {
                    hidden.insert(body);
                }
            }
        }
        for &body in hidden.symmetric_difference(&self.hidden_bodies) {
            if body.present(self) {
                effects.push(json!({"effect":"mesh_visibility","name":body.name(),
                    "visible":!hidden.contains(&body)}));
            }
        }
        self.hidden_bodies = hidden;
    }
}

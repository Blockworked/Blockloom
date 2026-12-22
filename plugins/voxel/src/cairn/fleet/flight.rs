//! One fixed-step solver owns hulls, loose sections and nearby terrain.
//! The host receives interpolated mesh poses and never integrates them again.
use super::*;
use rapier3d::{
    math::Pose as Iso,
    prelude::{
        ColliderBuilder, ColliderHandle, PhysicsWorld, RigidBodyBuilder, RigidBodyHandle,
        SharedShape,
    },
};
use std::collections::BTreeSet;
type Slot = super::super::Slot;

#[derive(Default, Clone, Copy)]
pub(super) struct Drive {
    // Velocity at the grid pivot, independent of centre of mass changes.
    pub velocity: [f32; 3],
    pub spin: [f32; 3],
}

#[derive(Default)]
pub(super) struct Solver {
    sim: PhysicsWorld,
    pub(super) impacts: impact::Impacts,
    bodies: BTreeMap<u64, (RigidBodyHandle, ColliderHandle)>,
    terrain: BTreeMap<[i32; 3], Option<ColliderHandle>>,
    revision: Option<u64>,
    /// The world's floor and ceiling. A plane pairs with every body however
    /// far off, so each only works while one is close.
    limits: Vec<ColliderHandle>,
}

/// How high the floor and ceiling planes sit.
const LIMITS: [f32; 2] = [1., 3000.];
const TILE: i32 = 8;
impl Solver {
    pub(super) fn invalidate(&mut self, id: u64) {
        if let Some((h, _)) = self.bodies.remove(&id) {
            self.sim.remove_body(h);
        }
    }
    #[cfg(test)]
    pub(super) fn limits_on(&self) -> [bool; 2] {
        [0, 1].map(|i| self.sim.colliders[self.limits[i]].is_enabled())
    }
    fn attach(&mut self, s: &Ship, powered: bool) {
        if self.bodies.contains_key(&s.id) {
            return;
        }
        let pivot = [0, 1, 2].map(|k| PIVOT[k] + s.offset[k] as f32);
        let parts = crate::assembly::compound_boxes(&s.grid, 1., pivot)
            .into_iter()
            .map(|b| {
                let [x, y, z] = b.half_extents;
                (
                    Iso::from_parts(V::from(b.center), Q::IDENTITY),
                    SharedShape::cuboid(x, y, z),
                )
            })
            .collect();
        let p = V::from(s.pose.position);
        let spin = V::from(s.drive.spin);
        let body = RigidBodyBuilder::dynamic()
            .user_data(s.id as u128)
            .pose(Iso::from_parts(p, s.pose.q))
            .angvel(spin)
            .gravity_scale(if powered { 0. } else { 1. })
            .angular_damping(if powered { 0. } else { 0.08 })
            .ccd_enabled(true);
        let collider = ColliderBuilder::compound(parts)
            .active_events(rapier3d::prelude::ActiveEvents::CONTACT_FORCE_EVENTS)
            .contact_force_event_threshold(20.)
            .friction(0.75)
            .restitution(0.04);
        let pair = self.sim.insert(body, collider);
        let b = &mut self.sim.bodies[pair.0];
        b.set_linvel(
            V::from(s.drive.velocity) + spin.cross(b.center_of_mass() - p),
            true,
        );
        self.bodies.insert(s.id, pair);
    }
    fn tile(&mut self, w: &World, base: [i32; 3]) -> Option<ColliderHandle> {
        let [x, y, z] = [0, 1, 2].map(|k| base[k] + w.shift[k] - w.origin[k] as i32);
        if y >= 512
            && (y >= 2048
                || y + TILE <= 1024
                || !sky::overlaps(seed32(w.seed), x, z, TILE, y, y + TILE))
            && !w
                .grid
                .authored([x, y, z].map(|i| i.div_euclid(crate::grid::SECTION)))
        {
            return None;
        }
        let mut shapes = vec![];
        for dz in 0..TILE {
            for dx in 0..TILE {
                let mut start = 0;
                for dy in 0..=TILE {
                    if dy < TILE && contact::solid(w.grid.get([x + dx, y + dy, z + dz])) {
                        continue;
                    }
                    if dy > start {
                        let half = (dy - start) as f32 * 0.5;
                        shapes.push((
                            Iso::translation(dx as f32 + 0.5, start as f32 + half, dz as f32 + 0.5),
                            SharedShape::cuboid(0.5, half, 0.5),
                        ));
                    }
                    start = dy + 1;
                }
            }
        }
        if shapes.is_empty() {
            return None;
        }
        Some(
            self.sim.insert_collider(
                ColliderBuilder::compound(shapes)
                    .translation(V::from(base.map(|x| x as f32)))
                    .friction(0.8),
                None,
            ),
        )
    }
    fn terrain(&mut self, w: &World, dt: f32) {
        if self.revision.is_none() {
            for (height, normal) in LIMITS.into_iter().zip([V::Y, V::NEG_Y]) {
                self.limits.push(
                    self.sim.insert_collider(
                        ColliderBuilder::halfspace(rapier3d::na::Unit::new_unchecked(normal))
                            .translation(V::Y * height)
                            .enabled(false),
                        None,
                    ),
                );
            }
        }
        let mut close = [false; 2];
        let mut needed = BTreeSet::new();
        for &(handle, c) in self.bodies.values() {
            let b = &mut self.sim.bodies[handle];
            // Bound swept terrain requests after high-energy impacts.
            if b.linvel().length_squared() > 90. * 90. {
                b.set_linvel(b.linvel().clamp_length_max(90.), true);
            }
            if b.angvel().length_squared() > 16. * 16. {
                b.set_angvel(b.angvel().clamp_length_max(16.), true);
            }
            let aabb = self.sim.colliders[c].compute_aabb();
            let extent = aabb.half_extents().length();
            let d = b.linvel() * dt;
            let pad = V::splat(1. + dt * (b.angvel().length() + 0.5) * extent);
            let tile = |v: V| (v / TILE as f32).floor().as_ivec3().to_array();
            let lo = aabb.mins + d.min(V::ZERO) - pad;
            let hi = aabb.maxs + d.max(V::ZERO) + pad;
            close[0] |= lo.y < LIMITS[0] + TILE as f32;
            close[1] |= hi.y > LIMITS[1] - TILE as f32;
            let (lo, hi) = (tile(lo), tile(hi));
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        needed.insert([x * TILE, y * TILE, z * TILE]);
                    }
                }
            }
        }
        for (&handle, close) in self.limits.iter().zip(close) {
            let limit = &mut self.sim.colliders[handle];
            if limit.is_enabled() != close {
                limit.set_enabled(close);
            }
        }
        let changed = self.revision.replace(w.grid.revision()) != Some(w.grid.revision());
        self.terrain.retain(|cell, h| {
            if !changed && needed.contains(cell) {
                return true;
            }
            if let Some(handle) = h {
                self.sim.remove_collider(*handle);
            }
            false
        });
        for cell in needed {
            if !self.terrain.contains_key(&cell) {
                let handle = self.tile(w, cell);
                self.terrain.insert(cell, handle);
            }
        }
    }
}

impl Fleet {
    pub fn reset_poses(&mut self, w: &mut World, slot: &Slot) {
        let shift =
            V::from([0, 1, 2].map(|k| (self.shift[k] as f64 - slot.shift[k] as f64) as f32));
        self.shift = slot.shift;
        self.solver = Default::default();
        for (i, s) in self.ships.iter_mut().enumerate() {
            s.pose.position = (V::from(s.pose.position) + shift).to_array();
            if i < NAMES.len()
                && let Some(m) = slot.moorings[i]
            {
                s.pose = m.pose(slot.shift);
            }
            s.previous = s.pose;
            s.sync(w);
        }
    }
    pub fn resume(&mut self, w: &mut World, slot: &mut Slot, i: usize) -> bool {
        if self.occupied(i) {
            return false;
        }
        let pose = orbit(slot, i, slot.shift);
        if self.ships[i].blocked(w, pose, &self.ships) || self.ships[i].landing().is_none() {
            return false;
        }
        self.pilot = None;
        slot.moorings[i] = None;
        self.ships[i].drive = Drive::default();
        self.ships[i].pose = pose;
        self.reset_poses(w, slot);
        true
    }
    pub fn advance(&mut self, w: &mut World, slot: &mut Slot, dt: f32) {
        for s in &mut self.ships {
            s.previous = s.pose;
        }
        if self.pilot.is_none() {
            self.solve(w, slot, dt, [0.; 3], false);
        }
    }
    pub fn drive(
        &mut self,
        w: &mut World,
        slot: &mut Slot,
        dt: f32,
        wish: [f32; 3],
        fast: bool,
    ) -> bool {
        self.pilot.is_some() && self.solve(w, slot, dt, wish, fast)
    }
    pub fn pilot_position(&self) -> Option<[f32; 3]> {
        self.pilot.map(|i| self.ships[i].pose.world(HELM))
    }

    fn solve(
        &mut self,
        w: &mut World,
        slot: &mut Slot,
        dt: f32,
        wish: [f32; 3],
        fast: bool,
    ) -> bool {
        let dt = dt.clamp(0.0001, 0.1);
        let solver = &mut self.solver;
        for (i, s) in self.ships.iter().enumerate() {
            solver.attach(s, i < NAMES.len() && s.lift);
        }
        solver.terrain(w, dt);
        let sim = &mut solver.sim;
        let steps = (dt * 60.).ceil() as usize;
        let h = dt / steps as f32;
        sim.integration_parameters.dt = h;
        sim.integration_parameters.max_ccd_substeps = 4;
        let mut blocked = false;
        for _ in 0..steps {
            slot.orbit_seconds += h as f64;
            for (i, s) in self.ships.iter().enumerate() {
                let (handle, _) = solver.bodies[&s.id];
                let b = &mut sim.bodies[handle];
                if i >= NAMES.len() || !s.lift {
                    continue;
                }
                let q = *b.rotation();
                let p = b.translation();
                let bow = q * V::Z;
                let yaw = bow.x.atan2(bow.z);
                let orbiting = slot.moorings[i].is_none();
                let piloting = self.pilot == Some(i) || self.remote[i].is_some();
                let (wish, fast) = self.remote[i].map_or((wish, fast), |(_, v, f)| (v, f));
                let (target, heading, rate) = if orbiting {
                    let next = orbit(slot, i, slot.shift);
                    let angle = std::f32::consts::TAU / [150., 190., 215.][i];
                    let r = [163., 176., 158.][i];
                    let a = -next.yaw();
                    let feed = V::new(-r * a.sin(), 6. * (2. * a).cos(), r * a.cos()) * angle;
                    let error = V::from(next.position) - p - feed * h;
                    ((feed + error * 2.).clamp_length_max(12.), next.yaw(), 32.)
                } else if piloting && wish != [0.; 3] {
                    // Thrust follows the keel. Looking around does not steer the ship.
                    let [rudder, up, forward] = wish;
                    let speed = if fast { 56. } else { 24. };
                    let thrust = Q::from_rotation_y(yaw) * V::new(0., up * 0.68, forward);
                    (
                        thrust * speed,
                        yaw - rudder * 0.35,
                        if fast { 32. } else { 23. },
                    )
                } else {
                    (V::ZERO, yaw, 48.)
                };
                let load = (2000. / b.mass().max(1.)).clamp(0.6, 1.3);
                let delta = target - b.velocity_at_point(p);
                let dv = delta.clamp_length_max(rate * h * load);
                // A damped attitude controller banks into thrust. Impacts can overpower it.
                let error = heading - yaw;
                let turn = (error.sin().atan2(error.cos()) * 2.8).clamp(-1.15, 1.15);
                let up = (V::Y + V::new(dv.x, 0., dv.z) * (0.003 / h)).normalize();
                let axis = (q * V::Y).cross(up);
                let desired = axis * 3.6 + V::Y * turn;
                let spin = b.angvel();
                let change = (desired - spin).clamp_length_max(3.5 * h * load);
                b.set_angvel(spin + change, true);
                b.set_linvel(b.linvel() + dv + change.cross(b.center_of_mass() - p), true);
            }
            solver.impacts.step(sim);
            for (i, s) in self.ships.iter().take(NAMES.len()).enumerate() {
                let (_, c) = solver.bodies[&s.id];
                if sim
                    .contact_pairs_with(c)
                    .any(|pair| pair.has_any_active_contact())
                {
                    if slot.moorings[i].is_none() {
                        slot.orbit_delay[i] += h as f64;
                    }
                    blocked |= self.pilot == Some(i);
                }
            }
        }
        for (i, s) in self.ships.iter_mut().enumerate() {
            let b = &sim.bodies[solver.bodies[&s.id].0];
            s.pose = Pose {
                position: b.translation().to_array(),
                q: *b.rotation(),
            };
            s.drive = Drive {
                velocity: b.velocity_at_point(b.translation()).to_array(),
                spin: b.angvel().to_array(),
            };
            if i < NAMES.len() && (slot.moorings[i].is_some() || !s.lift) {
                slot.moorings[i] = Some(s.pose.mooring(slot.shift));
            }
            s.sync(w);
        }
        self.apply_impacts(w, slot.position);
        blocked
    }
}

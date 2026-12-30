//! Cast both physical paths in the initial opening's frame over this candidate interval.
use super::*;
use bevy_rapier3d::rapier::geometry::Collider;

pub(super) struct SweptFrame {
    centre: Vec3,
    motion: PortalMotion,
    start: f64,
    linear: [Vec3; 2],
    angular: [Vec3; 2],
    ds: f32,
    dt: f32,
    accel: f32,
}

impl SweptFrame {
    pub(super) fn new(link: Link, time: f64, dt: f32) -> Option<Self> {
        let m = link.motion?;
        let at = m.segment(time);
        let to = m.segment(time + f64::from(dt));
        let to_a = link.door.map(Side::B);
        let lift =
            |a: [f32; 3], b: [f32; 3]| [Vec3::from_array(a), rotate(to_a, Vec3::from_array(b))];
        Some(Self {
            motion: m,
            start: time,
            centre: link.door.openings[0].centre.to_array().into(),
            linear: lift(m.linear(Side::A).to_array(), m.linear(Side::B).to_array()),
            angular: lift(m.angular(Side::A).to_array(), m.angular(Side::B).to_array()),
            ds: (to.displacement - at.displacement) as f32,
            dt,
            accel: if f64::from(dt) > at.duration + 1e-9 {
                8. / m.period
            } else {
                at.acceleration.abs() as f32
            },
        })
    }

    // The COM ball encloses every orientation of a child collider.
    pub(super) fn reach(
        &self,
        side: usize,
        path: &NonlinearRigidMotion,
        collider: &Collider,
    ) -> f32 {
        let bounds = collider.shape().compute_local_aabb();
        let r = (bounds.center() - path.local_center).length() + bounds.half_extents().length();
        let travel = path.linvel.length() + self.linear[side].length() * self.dt;
        let offset = (path.start * path.local_center).distance(self.centre);
        r + travel + offset * self.angular[side].length() * self.dt + collider.contact_skin()
    }

    pub(super) fn freeze(
        &self,
        k: usize,
        path: &mut NonlinearRigidMotion,
        collider: &Collider,
        events: &mut Events,
    ) {
        let u = self.linear[k];
        let w = self.angular[k];
        let h = self.dt;
        let speed = path.linvel.length() / h + u.length();
        path.linvel -= u * self.ds;
        if w == Vec3::ZERO {
            return;
        }
        let r = path.start * path.local_center - self.centre;
        let inverse = Quat::from_scaled_axis(-w * self.ds);
        let bounds = collider.shape().compute_local_aabb();
        let radius =
            (bounds.center() - path.local_center).length() + bounds.half_extents().length();
        // Bound the COM chord and the noncommuting rotations of every surface point.
        let spin = w.length();
        let accel = u.length() * self.accel
            + 2. * spin * speed
            + spin * (spin + self.accel) * (r.length() + h * speed);
        let turn = spin * (self.accel + path.angvel.length() / h);
        let error = (accel / 8. + radius * turn) * h * h;
        if error > CONTACT_TOLERANCE * 0.25 {
            events.shorten((CONTACT_TOLERANCE * 0.24 / error).sqrt());
        }
        path.linvel = inverse * (r + path.linvel) - r;
        path.angvel = short_spin(
            Quat::IDENTITY,
            inverse * Quat::from_scaled_axis(path.angvel),
        );
    }
}

// A joint keeps its directed route as the opening moves. Only a crossing changes sides.
pub(super) fn routes(world: &mut World, ctx: &mut QueryState<Context>) -> Result<(), &'static str> {
    use bevy_rapier3d::rapier::dynamics::{JointAxesMask, MappedMotion};
    world.resource_scope(|world, mut doors: Mut<Doorways3>| {
        let Some((rest, motion)) = doors.motion() else {
            return Ok(());
        };
        let sample = rest.sample(Some(motion), doors.elapsed);
        let (_, _, mut joints, bodies) = ctx.single_mut(world).unwrap();
        let set = &mut joints.impulse_joints;
        doors.routes.retain(|h, _| {
            set.get(*h)
                .is_some_and(|j| j.data.second_to_first.is_some())
        });
        let mut changes = Vec::new();
        for (h, joint) in set.iter() {
            let data = &joint.data;
            if data.mapped_contact.is_some() || data.second_to_first.is_none() {
                continue;
            }
            if (data.motor_axes & data.coupled_axes).intersects(JointAxesMask::ANG_AXES) {
                return Err("Unsupported portal motor: use independent angular axes");
            }
            let side = if let Some(&side) = doors.routes.get(&h) {
                side
            } else {
                let from = bodies.bodies[joint.body2()].translation();
                let Some((_, side)) = doors.continuous(from) else {
                    return Err(
                        "Portal joint lost its route: restart with both endpoints in rooms",
                    );
                };
                doors.routes.insert(h, side);
                side
            };
            let map = as_pose(sample.door.map(side));
            let drift = sample.drift(side);
            let speed = MappedMotion {
                origin: drift.origin.to_array().into(),
                linear: drift.linear.to_array().into(),
                angular: drift.angular.to_array().into(),
            };
            if data.second_to_first != Some(map) || data.second_to_first_motion != Some(speed) {
                changes.push((h, map, speed));
            }
        }
        for (h, map, speed) in changes {
            let joint = set.get_mut(h, true).unwrap();
            joint.data.second_to_first = Some(map);
            joint.data.second_to_first_motion = Some(speed);
        }
        Ok(())
    })
}

use bevy_rapier3d::rapier::{dynamics::RigidBodySet, geometry::ColliderHandle};
use blockloom_core::physics::doorway3::DoorSample3;

pub(super) struct Mirror {
    pub body: RigidBodyHandle,
    pub source: ColliderHandle,
    pub side: Side,
}

impl Mirror {
    // Solve with the derivative at this instant, even for very short event segments.
    pub fn drive(&self, start: &Checkpoint, bodies: &mut RigidBodySet, at: DoorSample3) {
        let lift = as_pose(at.door.map(self.side));
        let drift = at.drift(self.side);
        let source = &start.colliders.colliders[self.source];
        let point = *bodies[self.body].position() * bodies[self.body].local_center_of_mass();
        let mut linear: Vec3 = drift.at(point.to_array().into()).to_array().into();
        let mut angular: Vec3 = drift.angular.to_array().into();
        if let Some(h) = source.parent() {
            let src = &bodies[h];
            let p = lift.inverse_transform_point(point);
            if !src.is_fixed() {
                linear += lift.rotation * src.velocity_at_point(p);
                angular += lift.rotation * src.angvel();
            }
        }
        let mirror = &mut bodies[self.body];
        mirror.set_linvel(linear, true);
        mirror.set_angvel(angular, true);
    }

    pub fn place(
        &self,
        shapes: &RapierContextColliders,
        bodies: &mut RigidBodySet,
        at: DoorSample3,
    ) {
        let source = &shapes.colliders[self.source];
        let pose = source.parent().map_or(*source.position(), |h| {
            *bodies[h].position() * source.position_wrt_parent().copied().unwrap_or_default()
        });
        bodies[self.body].set_position(as_pose(at.door.map(self.side)) * pose, true);
    }
}

// The trailing cap stays in the sending room after the kinematic owner changes sides.
pub(super) fn handoff(
    world: &mut World,
    ctx: &mut QueryState<Context>,
    copies: &mut [Mirror],
    transfer: Transfer,
    instant: f64,
) {
    let link = world.resource::<Doorways3>().pair().unwrap();
    let sample = link.rest.sample(link.motion, instant);
    let (mut sim, mut shapes, _, mut set) = ctx.single_mut(world).unwrap();
    if !set.bodies[transfer.handle].is_kinematic() {
        return;
    }
    let mut changed = Vec::new();
    for copy in copies {
        if copy.side != transfer.side
            || shapes.colliders[copy.source].parent() != Some(transfer.handle)
        {
            continue;
        }
        copy.side = transfer.side.other();
        copy.place(&shapes, &mut set.bodies, sample);
        changed.push((copy.body, set.rigid_body_entity(copy.body).unwrap()));
    }
    if changed.is_empty() {
        return;
    }
    set.propagate_modified_body_positions_to_colliders(&mut shapes);
    let params = sim.integration_parameters;
    for &(h, _) in &changed {
        for &handle in set.bodies[h].colliders() {
            let aabb = shapes.colliders[handle].compute_broad_phase_aabb(&params, &set.bodies);
            sim.broad_phase.set_aabb(&params, handle, aabb);
        }
    }
    for (_, entity) in changed {
        let mut key = world.get_mut::<DoorProxy>(entity).unwrap();
        let old = *key;
        key.region = transfer.side;
        let new = *key;
        let mut doors = world.resource_mut::<Doorways3>();
        let state = doors.copies.remove(&old).unwrap();
        doors.copies.insert(new, state);
    }
}

// Project the actual, accepted normal and tangential impulses onto the driven frame.
pub(super) fn scenery_work(
    world: &World,
    at: DoorSample3,
    start: &Checkpoint,
    sim: &RapierContextSimulation,
    shapes: &RapierContextColliders,
    end: &RapierRigidBodySet,
) -> f32 {
    let proxy = |h| world.get::<DoorProxy>(shapes.collider_entity(h)?);
    let mut work = 0.;
    for pair in sim
        .narrow_phase
        .contact_pairs()
        .filter(|p| p.has_any_active_contact())
    {
        let (mirror, sign, other) = match (proxy(pair.collider1), proxy(pair.collider2)) {
            (Some(a), None) => (a, -1., pair.collider2),
            (None, Some(b)) => (b, 1., pair.collider1),
            _ => continue,
        };
        let Some(body) = shapes.colliders[other].parent() else {
            continue;
        };
        if !end.bodies[body].is_dynamic() || end.bodies[body].is_sleeping() {
            continue;
        }
        let drift = at.drift(mirror.region.other());
        for m in pair.solver_manifolds() {
            for c in &m.data.solver_contacts {
                let point = &m.points[(c.contact_id[0] & 0x7fff_ffff) as usize];
                let data = &point.data;
                let (a, b) = m.data.solver_contact_world_points(c, &start.bodies.bodies);
                let p = if sign < 0. { a } else { b };
                let velocity: Vec3 = drift.at(p.to_array().into()).to_array().into();
                let impulse = data.warmstart_tangent_world - data.impulse * m.data.normal;
                work += sign * impulse.dot(velocity);
            }
        }
    }
    work
}

impl SweptFrame {
    // Refine a chord witness on the original two motions, before forming either solver anchor.
    pub(super) fn refine(
        &self,
        left: (&NonlinearRigidMotion, &Collider),
        right: (&NonlinearRigidMotion, &Collider),
        initial: f32,
        travel: f32,
    ) -> f32 {
        if self.accel == 0. && self.angular == [Vec3::ZERO; 2] {
            return initial;
        }
        let start = self.motion.segment(self.start).displacement;
        let skin = left.1.contact_skin() + right.1.contact_skin();
        let mut t = initial;
        for _ in 0..4 {
            let at = self.motion.segment(self.start + f64::from(self.dt * t));
            let s = (at.displacement - start) as f32;
            let rate = at.rate as f32 * self.dt;
            let sample = |k: usize, m: &NonlinearRigidMotion| {
                let pose = m.position_at_time(t);
                let q = Quat::from_scaled_axis(-s * self.angular[k]);
                let pos = self.centre + q * (pose.translation - self.centre - s * self.linear[k]);
                let mapped = Pose::from_parts(pos, q * pose.rotation);
                let com = mapped * m.local_center;
                let v = q * (m.linvel - rate * self.linear[k])
                    - rate * self.angular[k].cross(com - self.centre);
                let w = q * m.angvel - rate * self.angular[k];
                (mapped, move |p: Vec3| v + w.cross(p - com))
            };
            let (a, va) = sample(0, left.0);
            let (b, vb) = sample(1, right.0);
            let Ok(Some(point)) = query::contact(
                &a,
                left.1.shape(),
                &b,
                right.1.shape(),
                skin + CONTACT_TOLERANCE,
            ) else {
                break;
            };
            let gap = point.dist - skin;
            let closing = (va(point.point1) - vb(point.point2)).dot(point.normal1);
            if gap.abs() < f32::EPSILON || closing <= 0. {
                break;
            }
            let next = t + gap / closing;
            // A grazing or discontinuous witness requires a new conservative sweep.
            if !(0.0..=1.0).contains(&next)
                || (next - initial).abs() * travel > CONTACT_TOLERANCE
                || (next - initial).abs() * self.dt > 0.00005
            {
                break;
            }
            t = next;
        }
        t
    }
}

//! Solve a pair once, with the two lever arms and impulses in their own rooms.
use super::*;
use crate::physics_install::{
    PhysicsLayers, PlannedBody, PlannedCollider, depenetration_cap, pair_allowed,
};
use bevy::platform::collections::HashMap;
use bevy_rapier2d::rapier::geometry::SharedShape;
use bevy_rapier2d::rapier::{
    dynamics::{
        CoefficientCombineRule, GenericJoint, ImpulseJointHandle, ImpulseJointSet, JointAxesMask,
        MappedContact, RigidBody, RigidBodyHandle, RigidBodySet, RigidBodyType,
    },
    parry::query::{ContactManifold, DefaultQueryDispatcher, PersistentQueryDispatcher},
};
use blockloom_core::physics::{ContactPayload, ContactPoint};
use std::sync::Arc;

// Pixel tolerance for resting contacts at a mapped edge.
pub(super) const SLOP: f32 = 0.01;

pub(super) struct Candidate {
    pub entity: Entity,
    pub body: Entity,
    pub reach: f32,
    pub along: f32,
    pub radius: f32,
}

type Pair = (Entity, Entity);

#[derive(Default)]
pub struct Contacts {
    pub current: HashMap<Pair, ContactPayload>,
    pub previous: HashMap<Pair, ContactPayload>,
    slots: HashMap<(Pair, usize), Slot>,
    points: Vec<Vec<ContactPoint>>,
}

impl Contacts {
    fn advance(&mut self) {
        std::mem::swap(&mut self.current, &mut self.previous);
        self.points.truncate(self.previous.len());
        for (_, mut old) in self.current.drain() {
            old.points.clear();
            self.points.push(old.points);
        }
        for slot in self.slots.values_mut() {
            slot.used = false;
        }
    }

    pub fn get(&self, a: Entity, b: Entity) -> Option<ContactPayload> {
        self.current.get(&(a, b)).cloned().or_else(|| {
            let mut hit = self.current.get(&(b, a))?.clone();
            hit.reverse();
            Some(hit)
        })
    }
}

struct Slot {
    handle: ImpulseJointHandle,
    used: bool,
}

impl Contacts {
    // Keep the island edge alive while the same two shapes touch.
    fn attach(
        &mut self,
        joints: &mut ImpulseJointSet,
        key: (Pair, usize),
        [a, b]: [RigidBodyHandle; 2],
        data: GenericJoint,
    ) {
        if let Some(slot) = self.slots.get_mut(&key)
            && let Some(old) = joints.get(slot.handle)
            && old.data.mapped_contact.is_some()
        {
            if old.body1() == a && old.body2() == b {
                if old.data != data {
                    joints.get_mut(slot.handle, false).unwrap().data = data;
                }
                slot.used = true;
                return;
            }
            joints.remove(slot.handle, false);
        }
        self.slots.insert(
            key,
            Slot {
                handle: joints.insert(a, b, data, true),
                used: true,
            },
        );
    }

    fn retire(&mut self, joints: &mut ImpulseJointSet) {
        self.slots.retain(|_, slot| {
            if !slot.used
                && joints
                    .get(slot.handle)
                    .is_some_and(|j| j.data.mapped_contact.is_some())
            {
                joints.remove(slot.handle, true);
            }
            slot.used
        });
    }

    pub(super) fn readback(&mut self, joints: &ImpulseJointSet, bodies: &RigidBodySet) {
        for (&(pair, _), slot) in &self.slots {
            if let Some(joint) = joints.get(slot.handle)
                && !(bodies[joint.body1()].is_sleeping() && bodies[joint.body2()].is_sleeping())
                && let Some(hit) = self.current.get_mut(&pair)
            {
                hit.impulse -= joint.impulses[0];
                if joint
                    .data
                    .mapped_contact
                    .is_some_and(|c| c.second.is_some())
                {
                    hit.impulse -= joint.impulses[1];
                }
            }
        }
    }
}

// A wide face may cover the opening even when both of its endpoints miss it.
fn clip_face(door: Doorway, points: &mut [(Vec2, f32)]) -> bool {
    let along = |p: Vec2| door.along(Side::A, p.to_array().into());
    let half = door.a.width * 0.5;
    match points {
        [(p, _)] => along(*p).abs() <= half,
        [first, last] => {
            let (a, b) = (*first, *last);
            let (x, y) = (along(a.0), along(b.0));
            if x.min(y) > half || x.max(y) < -half {
                return false;
            }
            for (point, s) in [(first, x), (last, y)] {
                if s.abs() > half {
                    let t = (s.clamp(-half, half) - x) / (y - x);
                    *point = (a.0.lerp(b.0, t), a.1 + t * (b.1 - a.1));
                }
            }
            true
        }
        _ => false,
    }
}

// Reuse Parry geometry only. Live filters, materials, velocities and jambs still apply.
struct Geometry {
    shapes: [SharedShape; 2],
    relative: Pose,
    prediction: f32,
    manifolds: Vec<ContactManifold<(), ()>>,
}

#[derive(Default)]
pub struct Scratch {
    geometry: Vec<Geometry>,
}

impl Scratch {
    fn manifold(
        &mut self,
        index: usize,
        a: &SharedShape,
        b: &SharedShape,
        relative: Pose,
        prediction: f32,
    ) -> &[ContactManifold<(), ()>] {
        if index == self.geometry.len() {
            self.geometry.push(Geometry {
                shapes: [a.clone(), b.clone()],
                relative,
                prediction: -1.,
                manifolds: Vec::new(),
            });
        }
        let slot = &mut self.geometry[index];
        let same = Arc::ptr_eq(&slot.shapes[0].0, &a.0) && Arc::ptr_eq(&slot.shapes[1].0, &b.0);
        if !same || slot.prediction != prediction || slot.relative != relative {
            if !same {
                slot.shapes = [a.clone(), b.clone()];
            }
            slot.relative = relative;
            slot.prediction = prediction;
            slot.manifolds.clear();
            if DefaultQueryDispatcher
                .contact_manifolds(
                    &relative,
                    a.as_ref(),
                    b.as_ref(),
                    prediction,
                    &mut slot.manifolds,
                    &mut None,
                )
                .is_err()
            {
                slot.manifolds.clear();
            }
        }
        &slot.manifolds
    }
}

fn sweep(
    [left, right]: &mut [Vec<Candidate>; 2],
) -> impl Iterator<Item = (&Candidate, &Candidate)> {
    // Cull distant bodies before sorting the ones that can meet this tick.
    let furthest = |list: &[Candidate]| {
        list.iter()
            .map(|c| c.reach)
            .fold(f32::NEG_INFINITY, f32::max)
    };
    let (a_max, b_max) = (furthest(left), furthest(right));
    left.retain(|c| c.reach + b_max >= 0.);
    right.retain(|c| c.reach + a_max >= 0.);
    for list in [&mut *left, &mut *right] {
        list.sort_unstable_by(|a, b| {
            (a.along - a.radius)
                .total_cmp(&(b.along - b.radius))
                .then(a.entity.cmp(&b.entity))
        });
    }

    // Sweep along the opening so each box only visits overlapping intervals.
    let right = right.as_slice();
    let mut first = 0;
    left.iter().flat_map(move |a| {
        let min = a.along - a.radius;
        let max = a.along + a.radius;
        while first < right.len() && right[first].along + right[first].radius < min {
            first += 1;
        }
        right[first..]
            .iter()
            .take_while(move |b| b.along - b.radius <= max)
            .filter(move |b| {
                b.along + b.radius >= min && a.reach + b.reach >= 0. && a.body != b.body
            })
            .map(move |b| (a, b))
    })
}

struct ContactPair<'a> {
    bodies: [&'a RigidBody; 2],
    door: Doorway,
    pose_a: Pose,
    to_b: Pose,
    skin: f32,
    dt: f32,
    bounce: f32,
    friction: f32,
    cap: f32,
}

impl ContactPair<'_> {
    fn constraint(
        &self,
        manifold: &ContactManifold<(), ()>,
        hit: &mut ContactPayload,
    ) -> Option<GenericJoint> {
        let Self {
            bodies: [ra, rb],
            door,
            pose_a,
            to_b,
            skin,
            dt,
            bounce,
            friction,
            cap,
        } = *self;
        let face = pose_a * manifold.subshape_pos1().copied().unwrap_or_default();
        let na = face.rotation * manifold.local_n1;
        let mut points = [(Vec2::ZERO, 0.); 2];
        for (out, point) in points.iter_mut().zip(&manifold.points) {
            *out = (
                face * point.local_p1 + na * point.dist * 0.5,
                point.dist - skin,
            );
        }
        let points = &mut points[..manifold.points.len()];
        if !clip_face(door, points) {
            return None;
        }
        let mut face_joint: Option<GenericJoint> = None;
        for &(pa, gap) in points.iter() {
            let pb = to_b * pa;
            let v = to_b.rotation.inverse() * rb.velocity_at_point(pb) - ra.velocity_at_point(pa);
            let speed = v.dot(na);
            if gap > SLOP && gap + speed * dt > SLOP {
                continue;
            }
            hit.normal = na.extend(0.).to_array();
            hit.relative_velocity = v.extend(0.).to_array();
            hit.points.push(ContactPoint {
                point: pa.extend(0.).to_array(),
                separation: gap,
            });
            let offset = na * (gap * 0.5);
            let a_local = ra.position().inverse() * (pa - offset);
            let b_local = rb.position().inverse() * (to_b * (pa + offset));
            let rebound = -speed.min(0.) * bounce;
            if let Some(data) = &mut face_joint {
                data.mapped_contact.as_mut().unwrap().second = Some((
                    a_local - data.local_frame1.translation,
                    b_local - data.local_frame2.translation,
                    rebound,
                ));
            } else {
                let mut data = GenericJoint::new(JointAxesMask::empty());
                data.second_to_first = Some(to_b.inverse());
                data.mapped_contact = Some(MappedContact {
                    normal: na,
                    friction,
                    rebound,
                    max_correction: cap,
                    second: None,
                });
                data.local_frame1.translation = a_local;
                data.local_frame2.translation = b_local;
                face_joint = Some(data);
            }
        }

        face_joint
    }
}

pub fn solve(
    mut doors: ResMut<Doorways>,
    mut context: rp::WriteRapierContext,
    config: Query<&rp::RapierConfiguration>,
    time: Res<Time>,
    layers: Res<PhysicsLayers>,
    colliders: Query<&PlannedCollider>,
    planned: Query<&PlannedBody>,
    mut scratch: Local<Scratch>,
) {
    let doors = &mut *doors;
    let Ok(config) = config.single() else { return };
    if !config.physics_pipeline_active {
        return;
    }
    doors.contacts.advance();
    let Ok(mut world) = context.single_mut() else {
        return;
    };
    world
        .simulation
        .pipeline
        .set_stitch_static_contacts(!doors.spans.is_empty());
    if doors.contacts.slots.is_empty()
        && doors
            .candidates
            .iter()
            .all(|[a, b]| a.is_empty() || b.is_empty())
    {
        if !scratch.geometry.is_empty() {
            scratch.geometry.clear();
        }
        return;
    }
    let dt = time.delta_secs();
    let mut tested = 0;
    let bodies = &world.rigidbody_set.bodies;
    let joints = &mut world.joints.impulse_joints;
    let shapes = &world.colliders;
    for (link, candidates) in doors.links.iter().zip(&mut doors.candidates) {
        if candidates.iter().any(Vec::is_empty) {
            continue;
        }
        let map = link.door.map(Side::A);
        let to_b = link.pose(Side::A);
        let to_a = to_b.inverse();
        for (a, b) in sweep(candidates) {
            let pair = (a.entity, b.entity);
            let (Some(&ia), Some(&ib)) = (
                shapes.entity2collider().get(&a.entity),
                shapes.entity2collider().get(&b.entity),
            ) else {
                continue;
            };
            let (ca, cb) = (&shapes.colliders[ia], &shapes.colliders[ib]);
            let (Some(ha), Some(hb)) = (ca.parent(), cb.parent()) else {
                continue;
            };
            let dynamic = RigidBodyType::Dynamic;
            if ha == hb
                || !ca.is_enabled()
                || !cb.is_enabled()
                || !ca.collision_groups().test(cb.collision_groups())
                || !ca.solver_groups().test(cb.solver_groups())
                || !(ca.active_collision_types() | cb.active_collision_types())
                    .test(dynamic, dynamic)
                || !pair_allowed(
                    &layers,
                    colliders.get(a.entity).ok(),
                    colliders.get(b.entity).ok(),
                )
                || joints
                    .joints_between(ha, hb)
                    .any(|(_, j)| j.data.is_enabled() && !j.data.contacts_enabled)
                || doors.contacts.current.contains_key(&pair)
                || doors.contacts.current.contains_key(&(pair.1, pair.0))
            {
                continue;
            }
            let (ra, rb) = (&bodies[ha], &bodies[hb]);
            let pose_a = *ra.position() * ca.position_wrt_parent().copied().unwrap_or_default();
            let pose_b =
                to_a * *rb.position() * cb.position_wrt_parent().copied().unwrap_or_default();
            let skin = ca.contact_skin() + cb.contact_skin();
            let relative = to_a.rotation * rb.linvel() - ra.linvel();
            let prediction = skin + SLOP + relative.length() * dt;
            let manifolds = scratch.manifold(
                tested,
                ca.shared_shape(),
                cb.shared_shape(),
                pose_a.inverse() * pose_b,
                prediction,
            );
            tested += 1;
            if manifolds.is_empty() {
                continue;
            }
            let bounce = CoefficientCombineRule::combine(
                ca.restitution(),
                cb.restitution(),
                ca.restitution_combine_rule(),
                cb.restitution_combine_rule(),
            );
            let friction = CoefficientCombineRule::combine(
                ca.friction(),
                cb.friction(),
                ca.friction_combine_rule(),
                cb.friction_combine_rule(),
            );
            let cap = depenetration_cap(planned.get(a.body).ok(), planned.get(b.body).ok())
                .unwrap_or(f32::INFINITY)
                .min(
                    world
                        .simulation
                        .integration_parameters
                        .max_corrective_velocity(),
                );
            let mut hit = ContactPayload {
                points: doors.contacts.points.pop().unwrap_or_default(),
                other_frame: Some(map),
                ..default()
            };
            let contact = ContactPair {
                bodies: [ra, rb],
                door: link.door,
                pose_a,
                to_b,
                skin,
                dt,
                bounce,
                friction,
                cap,
            };
            for (index, manifold) in manifolds.iter().enumerate() {
                if let Some(mut data) = contact.constraint(manifold, &mut hit) {
                    data.user_data = a.entity.to_bits() as u128;
                    doors.contacts.attach(joints, (pair, index), [ha, hb], data);
                }
            }
            if !hit.points.is_empty() {
                doors.contacts.current.insert(pair, hit);
            }
        }
    }
    scratch.geometry.truncate(tested);
    doors.contacts.retire(joints);
}

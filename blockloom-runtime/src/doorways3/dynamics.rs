//! Solve a pair once, with the two lever arms and impulses in their own rooms.
mod motion;

use self::motion::{ImpactBody, Sweep};
use super::*;
use crate::physics_install::{
    PhysicsLayers, PlannedBody, PlannedCollider, STICK_SPEED, Surface3, depenetration_cap,
    pair_allowed,
};
use bevy::platform::collections::HashMap;
use bevy_rapier3d::rapier::geometry::{Collider, ColliderHandle, SharedShape};
use bevy_rapier3d::rapier::parry::bounding_volume::Aabb;
use bevy_rapier3d::rapier::{
    dynamics::{
        CoefficientCombineRule, GenericJoint, ImpulseJointHandle, ImpulseJointSet, JointAxesMask,
        MappedContact, MappedMotion, RigidBody, RigidBodyHandle, RigidBodySet, RigidBodyType,
    },
    parry::query::{ContactManifold, DefaultQueryDispatcher, PersistentQueryDispatcher},
};
use blockloom_core::physics::doorway3::Opening3;
use blockloom_core::physics::{ContactPayload, ContactPoint};
use std::sync::Arc;

// Allow one millimetre of movement between resting faces.
const SLOP: f32 = 0.001;

fn normal_count(contact: &MappedContact) -> usize {
    usize::from(contact.len)
}

crate::doorways::shared::mapped_contacts!();

pub(super) struct Source {
    pub entity: Entity,
    pub body: Entity,
    pub bounds: Aabb,
    pub dynamic: bool,
}

pub(super) struct Candidate {
    handle: ColliderHandle,
    entity: Entity,
    body: Entity,
    min: Vec2,
    max: Vec2,
    reach: f32,
    dynamic: bool,
    sensor: bool,
}

impl Candidate {
    fn project(
        source: &Source,
        side: Side,
        opening: Opening3,
        handle: ColliderHandle,
        collider: &Collider,
        bodies: &RigidBodySet,
        dt: f32,
    ) -> Option<Self> {
        let bounds = &source.bounds;
        let sensor = collider.is_sensor();
        let mut pad = collider.contact_skin() + SLOP;
        let mut travel = Vec3::ZERO;
        if source.dynamic && !sensor {
            let body = &bodies[collider.parent()?];
            travel = body.linvel() * dt;
            if body.angvel() != Vec3::ZERO {
                // Bound every child corner's chord about the body's centre of mass.
                let pivot = *body.position() * body.local_center_of_mass();
                let radius = (bounds.center() - pivot).abs() + bounds.half_extents();
                pad += radius.length() * (body.angvel().length() * dt).min(2.);
            }
        }
        let centre = bounds.center() + travel * 0.5 - Vec3::from_array(opening.centre.to_array());
        let radius = bounds.half_extents() + travel.abs() * 0.5 + Vec3::splat(pad);
        let mut right = Vec3::from_array(opening.right.to_array());
        if side == Side::B {
            right = -right;
        }
        let up = Vec3::from_array(opening.up.to_array());
        let normal = Vec3::from_array(opening.normal.to_array());
        let at = Vec2::new(centre.dot(right), centre.dot(up));
        let extent = Vec2::new(radius.dot(right.abs()), radius.dot(up.abs()));
        if (at.abs() - extent)
            .cmpgt(Vec2::from_array(opening.half.to_array()))
            .any()
        {
            return None;
        }
        Some(Self {
            handle,
            entity: source.entity,
            body: source.body,
            dynamic: source.dynamic,
            sensor,
            min: at - extent,
            max: at + extent,
            reach: centre.dot(normal) + radius.dot(normal.abs()),
        })
    }
}

fn sweep(
    [left, right]: &mut [Vec<Candidate>; 2],
) -> impl Iterator<Item = (&Candidate, &Candidate)> {
    let furthest = |list: &[Candidate]| {
        list.iter()
            .map(|c| c.reach)
            .fold(f32::NEG_INFINITY, f32::max)
    };
    let (a_max, b_max) = (furthest(left), furthest(right));
    left.retain(|c| c.reach + b_max >= 0.);
    right.retain(|c| c.reach + a_max >= 0.);
    for list in [&mut *left, &mut *right] {
        list.sort_unstable_by(|a, b| a.min.x.total_cmp(&b.min.x).then(a.entity.cmp(&b.entity)));
    }
    let right = right.as_slice();
    let mut first = 0;
    left.iter().flat_map(move |a| {
        while first < right.len() && right[first].max.x < a.min.x {
            first += 1;
        }
        right[first..]
            .iter()
            .take_while(move |b| b.min.x <= a.max.x)
            .filter(move |b| {
                b.max.x >= a.min.x
                    && b.max.y >= a.min.y
                    && b.min.y <= a.max.y
                    && a.reach + b.reach >= 0.
                    && a.body != b.body
                    && (a.sensor || b.sensor || (a.dynamic && b.dynamic))
            })
            .map(move |b| (a, b))
    })
}

#[derive(Default)]
pub struct Polygon {
    // xyz is the midpoint, w is signed separation. Clip both by the same fraction.
    points: Vec<Vec4>,
    temp: Vec<Vec4>,
}

impl Polygon {
    fn face(
        &mut self,
        manifold: &ContactManifold<(), ()>,
        pose: Pose,
        opening: Opening3,
        skin: f32,
    ) -> Option<Vec3> {
        let face = pose * manifold.subshape_pos1().copied().unwrap_or_default();
        let normal = (face.rotation * manifold.local_n1).try_normalize()?;
        self.points.clear();
        self.points.extend(manifold.points.iter().map(|point| {
            (face * point.local_p1 + normal * (point.dist * 0.5)).extend(point.dist - skin)
        }));
        self.clip(opening, normal);
        Some(normal)
    }

    fn clip(&mut self, opening: Opening3, normal: Vec3) {
        if self
            .points
            .iter()
            .all(|p| opening.overlaps(p.truncate().to_array().into(), default()))
        {
            return;
        }
        // Parry can return the vertices of a face in any order.
        if self.points.len() > 2 {
            let centre =
                self.points.iter().map(|p| p.truncate()).sum::<Vec3>() / self.points.len() as f32;
            let u = normal.any_orthonormal_vector();
            let v = normal.cross(u);
            let angle = |p: Vec4| {
                let offset = p.truncate() - centre;
                offset.dot(v).atan2(offset.dot(u))
            };
            self.points
                .sort_unstable_by(|a, b| angle(*a).total_cmp(&angle(*b)));
        }
        let centre = Vec3::from_array(opening.centre.to_array());
        for (axis, limit) in [
            (opening.right, opening.half.x),
            (opening.up, opening.half.y),
        ] {
            let axis = Vec3::from_array(axis.to_array());
            for outward in [axis, -axis] {
                let distance = |p: Vec4| (p.truncate() - centre).dot(outward) - limit;
                let Some(mut prev) = self.points.last().copied() else {
                    return;
                };
                self.temp.clear();
                let mut d = distance(prev);
                for &point in &self.points {
                    let next = distance(point);
                    if (d < 0. && next > 0.) || (d > 0. && next < 0.) {
                        self.temp.push(prev.lerp(point, d / (d - next)));
                    }
                    if next <= 0. {
                        self.temp.push(point);
                    }
                    prev = point;
                    d = next;
                }
                std::mem::swap(&mut self.points, &mut self.temp);
                self.points.dedup_by(|a, b| a.distance_squared(*b) <= 1e-12);
                if self.points.len() > 1
                    && self.points[0].distance_squared(*self.points.last().unwrap()) <= 1e-12
                {
                    self.points.pop();
                }
            }
        }
    }
}

impl Scratch {
    fn trigger_overlap(
        &mut self,
        tested: &mut usize,
        polygon: &mut Polygon,
        opening: Opening3,
        (ca, pose_a, fixed_a): (&Collider, Pose, bool),
        (cb, pose_b, fixed_b): (&Collider, Pose, bool),
    ) -> bool {
        let Some(overlap) = ca
            .shape()
            .compute_aabb(&pose_a)
            .intersection(&cb.shape().compute_aabb(&pose_b))
        else {
            return false;
        };
        let centre = overlap.center().to_array().into();
        let half = overlap.half_extents().to_array().into();
        let depth = opening.depth(centre);
        let radius = opening.normal.abs().dot(half);
        // A scenery volume only exists on its own side of the plane.
        if (fixed_a && depth > radius)
            || (fixed_b && -depth > radius)
            || !opening.overlaps(centre, half)
        {
            return false;
        }
        if opening.overlaps(centre, -half) {
            bevy_rapier3d::rapier::parry::query::intersection_test(
                &pose_a,
                ca.shape(),
                &pose_b,
                cb.shape(),
            )
            .is_ok_and(|hit| hit.intersecting)
        } else {
            let manifolds = self.manifold(
                *tested,
                ca.shared_shape(),
                cb.shared_shape(),
                pose_a.inverse() * pose_b,
                0.,
            );
            *tested += 1;
            manifolds.iter().any(|m| {
                polygon.face(m, pose_a, opening, 0.).is_some()
                    && polygon.points.iter().any(|p| p.w <= 0.)
            })
        }
    }
}

struct ContactPair {
    continuous: bool,
    motion: Option<MappedMotion>,
    bodies: [ImpactBody; 2],
    door: Doorway3,
    pose_a: Pose,
    skin: f32,
    impact_time: f32,
    prediction_dt: f32,
    bounce: f32,
    friction: [f32; 2],
    cap: f32,
}

impl ContactPair {
    fn constraint(
        &self,
        manifold: &ContactManifold<(), ()>,
        hit: &mut ContactPayload,
        poly: &mut Polygon,
    ) -> Option<GenericJoint> {
        let [ra, rb] = &self.bodies;
        let normal = poly.face(manifold, self.pose_a, self.door.openings[0], self.skin)?;
        let inverse = self.door.map(Side::B);
        let mut contact = MappedContact {
            normal,
            friction: self.friction[0],
            max_correction: self.cap,
            impact_time: self.impact_time,
            points: default(),
            gaps: self.continuous.then_some([0.; 4]),
            len: 0,
        };
        let points = &mut poly.points;
        points.retain(|p| {
            if p.w <= SLOP {
                return true;
            }
            let at = p.truncate();
            let v = rb.velocity(at) - ra.velocity(at);
            p.w + v.dot(normal) * self.prediction_dt <= SLOP
        });
        if points.is_empty() {
            return None;
        }
        // Keep the deepest point and spread the remaining contacts across the face.
        if points.len() > contact.points.len() {
            let deepest = (0..points.len())
                .min_by(|&a, &b| points[a].w.total_cmp(&points[b].w))
                .unwrap();
            points.swap(0, deepest);
            for i in 1..contact.points.len() {
                let spread = |p: Vec4| {
                    points[..i]
                        .iter()
                        .map(|q| p.truncate().distance_squared(q.truncate()))
                        .fold(f32::INFINITY, f32::min)
                };
                let next = (i..points.len())
                    .max_by(|&a, &b| spread(points[a]).total_cmp(&spread(points[b])))
                    .unwrap();
                points.swap(i, next);
            }
        }
        for &p in points.iter().take(contact.points.len()) {
            let at = p.truncate();
            let witness = at + normal * (0.5 * p.w);
            let drift = self.motion.map_or(Vec3::ZERO, |m| m.velocity_at(witness));
            let v = rb.velocity(at) - ra.velocity(at) + drift;
            let speed = v.dot(normal);
            if contact.len == 0 {
                hit.normal = normal.to_array();
                hit.relative_velocity = v.to_array();
                if (v - normal * speed).length_squared() >= STICK_SPEED * STICK_SPEED {
                    contact.friction = self.friction[1];
                }
            }
            hit.points.push(ContactPoint {
                point: at.to_array(),
                separation: p.w,
            });
            let offset = normal * (p.w * 0.5);
            if let Some(gaps) = &mut contact.gaps {
                gaps[contact.len as usize] = p.w;
            }
            contact.points[contact.len as usize] = (
                ra.pose.inverse_transform_point(at - offset),
                rb.pose.inverse_transform_point(at + offset),
                -speed.min(0.) * self.bounce,
            );
            contact.len += 1;
        }
        let mut data = GenericJoint::new(JointAxesMask::empty());
        data.second_to_first = Some(as_pose(inverse));
        data.second_to_first_motion = self.motion;
        data.mapped_contact = Some(contact);
        Some(data)
    }
}

pub fn solve(
    mut doors: ResMut<Doorways3>,
    mut context: rp::WriteRapierContext,
    config: Query<&rp::RapierConfiguration>,
    time: Res<Time>,
    layers: Res<PhysicsLayers>,
    colliders: Query<&PlannedCollider>,
    planned: Query<&PlannedBody>,
    surfaces: Query<&Surface3>,
    mut scratch: Local<Scratch>,
    mut polygon: Local<Polygon>,
) {
    let doors = &mut *doors;
    let Ok(config) = config.single() else { return };
    if !config.physics_pipeline_active {
        return;
    }
    doors.contacts.advance();
    std::mem::swap(&mut doors.triggers, &mut doors.previous_triggers);
    doors.triggers.clear();
    let Ok(mut world) = context.single_mut() else {
        return;
    };
    // An opening can change which anchors survive even if neither collider moved.
    if doors.links_changed {
        for entity in doors.spans.keys().chain(doors.prior_spans.keys()) {
            if let Some(&h) = world.rigidbody_set.entity2body().get(entity) {
                world.rigidbody_set.bodies[h].wake_up(true);
            }
        }
    }
    world
        .simulation
        .pipeline
        .set_stitch_static_contacts(!doors.spans.is_empty());
    if doors.contacts.slots.is_empty()
        && doors
            .sources
            .iter()
            .all(|[a, b]| a.is_empty() || b.is_empty())
    {
        if !scratch.geometry.is_empty() {
            scratch.geometry.clear();
        }
        return;
    }
    // The event clock advances to the witness before a continuous row can act.
    let dt = if doors.pair().is_some() {
        0.
    } else {
        time.delta_secs()
    };
    let mut tested = 0;
    let mut driven = Vec::new();
    let bodies = &world.rigidbody_set.bodies;
    let joints = &mut world.joints.impulse_joints;
    let shapes = &world.colliders;
    for (link, sources) in doors.rooms.links.iter().zip(&doors.sources) {
        if sources.iter().any(Vec::is_empty) {
            continue;
        }
        let map = link.door.map(Side::A);
        let to_a = link.door.map(Side::B);
        let motion = link.motion.map(|spec| {
            let frame = link.rest.sample(Some(spec), doors.elapsed).drift(Side::B);
            MappedMotion {
                linear: frame.linear.to_array().into(),
                angular: frame.angular.to_array().into(),
                origin: frame.origin.to_array().into(),
            }
        });
        // Read velocity after SyncBackend has applied impulses and attached child colliders.
        for side in [Side::A, Side::B] {
            let k = side as usize;
            let list = &mut doors.projected[k];
            list.clear();
            list.extend(sources[k].iter().filter_map(|src| {
                let h = *shapes.entity2collider().get(&src.entity)?;
                Candidate::project(
                    src,
                    side,
                    link.door.openings[k],
                    h,
                    &shapes.colliders[h],
                    bodies,
                    dt,
                )
            }));
        }
        for (a, b) in sweep(&mut doors.projected) {
            let pair = (a.entity, b.entity);
            let (ca, cb) = (&shapes.colliders[a.handle], &shapes.colliders[b.handle]);
            let sensor = ca.is_sensor() || cb.is_sensor();
            let body_type = |handle: Option<RigidBodyHandle>| {
                handle.map_or(RigidBodyType::Fixed, |h| bodies[h].body_type())
            };
            let parents = (ca.parent(), cb.parent());
            if !ca.is_enabled()
                || !cb.is_enabled()
                || !ca.collision_groups().test(cb.collision_groups())
                || (!sensor && !ca.solver_groups().test(cb.solver_groups()))
                || !(ca.active_collision_types() | cb.active_collision_types())
                    .test(body_type(parents.0), body_type(parents.1))
                || !pair_allowed(
                    &layers,
                    colliders.get(a.entity).ok(),
                    colliders.get(b.entity).ok(),
                )
                || parents.0.zip(parents.1).is_some_and(|(ha, hb)| {
                    ha == hb
                        || !sensor
                            && joints
                                .joints_between(ha, hb)
                                .any(|(_, j)| j.data.is_enabled() && !j.data.contacts_enabled)
                })
                || doors.contacts.current.contains_key(&pair)
                || doors.contacts.current.contains_key(&(pair.1, pair.0))
            {
                continue;
            }
            let pose = |c: &Collider| {
                c.parent().map_or(*c.position(), |h| {
                    *bodies[h].position() * c.position_wrt_parent().copied().unwrap_or_default()
                })
            };
            let pose_a = pose(ca);
            let source_b = pose(cb);
            let pose_b = Pose::from_parts(
                if link.continuous {
                    link.contact_point(Side::B, source_b.translation)
                } else {
                    map_point(to_a, source_b.translation)
                },
                (as_pose(to_a).rotation * source_b.rotation).normalize(),
            );
            if sensor {
                if scratch.trigger_overlap(
                    &mut tested,
                    &mut polygon,
                    link.door.openings[0],
                    (ca, pose_a, body_type(parents.0) == RigidBodyType::Fixed),
                    (cb, pose_b, body_type(parents.1) == RigidBodyType::Fixed),
                ) {
                    doors
                        .triggers
                        .insert((pair.0.min(pair.1), pair.0.max(pair.1)));
                }
                continue;
            }
            let (Some(ha), Some(hb)) = parents else {
                continue;
            };
            let (ra, rb) = (&bodies[ha], &bodies[hb]);
            let skin = ca.contact_skin() + cb.contact_skin();
            let first = Sweep::new(ca, pose_a, ra, None, dt);
            let second = Sweep::new(cb, pose_b, rb, Some(to_a), dt);
            let Some(impact) = first.impact(&second, skin, dt) else {
                continue;
            };
            let (pose_a, pose_b) = (first.pose(impact), second.pose(impact));
            // A swept manifold is already at impact. Do not predict its travel twice.
            let prediction_dt = if impact == 0. { dt } else { 0. };
            let relative = rotate(to_a, rb.linvel()) - ra.linvel();
            let prediction = if link.continuous {
                skin + timeline::CONTACT_TOLERANCE
            } else {
                skin + SLOP + relative.length() * prediction_dt
            };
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
            let friction = match (surfaces.get(a.entity), surfaces.get(b.entity)) {
                (Ok(a), Ok(b)) => {
                    let (stuck, slip, _) =
                        blockloom_core::physics::PhysicsMaterial::contact(&a.0, &b.0);
                    [stuck, slip]
                }
                _ => [friction; 2],
            };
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
                other_frame_3d: Some(Box::new(map)),
                ..default()
            };
            let contact = ContactPair {
                continuous: link.continuous,
                motion,
                bodies: [first.at(pose_a), second.at(pose_b)],
                door: link.door,
                pose_a,
                skin,
                impact_time: impact,
                prediction_dt,
                bounce: if link.continuous { 0. } else { bounce },
                friction,
                cap,
            };
            for (index, manifold) in manifolds.iter().enumerate() {
                if let Some(mut data) = contact.constraint(manifold, &mut hit, &mut polygon) {
                    data.event_time_contact = link.continuous;
                    data.user_data = a.entity.to_bits() as u128;
                    doors.contacts.attach(joints, (pair, index), [ha, hb], data);
                }
            }
            if !hit.points.is_empty() {
                if motion.is_some() && (ra.is_sleeping() || rb.is_sleeping()) {
                    driven.push([ha, hb]);
                }
                doors.contacts.current.insert(pair, hit);
            }
        }
    }
    scratch.geometry.truncate(tested);
    doors.contacts.retire(joints);
    // A new drive twist can start a reaction without either sleeping owner moving first.
    for h in driven.into_iter().flatten() {
        world.rigidbody_set.bodies[h].wake_up(true);
    }
}

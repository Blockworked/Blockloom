//! Solve a pair once, with the two lever arms and impulses in their own rooms.
use super::*;
use crate::physics_install::{
    PhysicsLayers, PlannedBody, PlannedCollider, depenetration_cap, pair_allowed,
};
use bevy_rapier2d::rapier::{
    dynamics::{CoefficientCombineRule, RigidBody, RigidBodyHandle, RigidBodySet, RigidBodyType},
    parry::query::{ContactManifold, DefaultQueryDispatcher, PersistentQueryDispatcher},
};
use blockloom_core::physics::{ContactPayload, ContactPoint};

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
}

impl Contacts {
    fn advance(&mut self) {
        std::mem::swap(&mut self.current, &mut self.previous);
        self.current.clear();
    }

    pub fn get(&self, a: Entity, b: Entity) -> Option<ContactPayload> {
        self.current.get(&(a, b)).cloned().or_else(|| {
            let mut hit = self.current.get(&(b, a))?.clone();
            hit.reverse();
            Some(hit)
        })
    }
}

struct Row {
    pair: Pair,
    bodies: [RigidBodyHandle; 2],
    points: [Vec2; 2],
    normals: [Vec2; 2],
    normal_mass: f32,
    tangent_mass: f32,
    friction: f32,
    target: f32,
    normal: f32,
    tangent: f32,
    delay: f32,
    correction: f32,
}

fn inverse_mass(body: &RigidBody, point: Vec2, axis: Vec2) -> f32 {
    let mass = body.mass_properties();
    let lever = (point - mass.world_com).perp_dot(axis);
    axis.dot(axis * mass.effective_inv_mass) + lever * lever * mass.effective_world_inv_inertia
}

fn reciprocal(x: f32) -> f32 {
    if x > 0. { x.recip() } else { 0. }
}

impl Row {
    fn iterate(&mut self, bodies: &mut RigidBodySet) -> bool {
        let [ha, hb] = self.bodies;
        let (Some(a), Some(b)) = bodies.get_pair_mut(ha, hb) else {
            return false;
        };
        let [na, nb] = self.normals;
        let [pa, pb] = self.points;
        let speed = b.velocity_at_point(pb).dot(nb) - a.velocity_at_point(pa).dot(na);
        let next = (self.normal + (self.target - speed) * self.normal_mass).max(0.);
        let delta = next - self.normal;
        self.normal = next;
        let mut changed = delta != 0.;
        if changed {
            a.apply_impulse_at_point(-delta * na, pa, true);
            b.apply_impulse_at_point(delta * nb, pb, true);
        }
        if self.friction > 0. {
            let limit = self.friction * next;
            let slip =
                b.velocity_at_point(pb).dot(nb.perp()) - a.velocity_at_point(pa).dot(na.perp());
            let next = (self.tangent - slip * self.tangent_mass).clamp(-limit, limit);
            let delta = next - self.tangent;
            self.tangent = next;
            if delta != 0. {
                changed = true;
                a.apply_impulse_at_point(-delta * na.perp(), pa, true);
                b.apply_impulse_at_point(delta * nb.perp(), pb, true);
            }
        }
        changed
    }

    fn finish(&self, bodies: &mut RigidBodySet) {
        // Keep penetration repair out of velocity. For predicted hits keep travel up to impact.
        for i in 0..2 {
            let n = self.normals[i];
            let shift =
                n * self.correction - (n * self.normal + n.perp() * self.tangent) * self.delay;
            if shift != Vec2::ZERO {
                let body = &mut bodies[self.bodies[i]];
                let offset = shift * body.mass_properties().effective_inv_mass;
                body.set_translation(
                    body.translation() + if i == 0 { -offset } else { offset },
                    true,
                );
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

#[derive(Default)]
pub struct Scratch {
    rows: Vec<Row>,
    manifolds: Vec<ContactManifold<(), ()>>,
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
    if doors
        .candidates
        .iter()
        .all(|[a, b]| a.is_empty() || b.is_empty())
    {
        return;
    }
    let Ok(mut world) = context.single_mut() else {
        return;
    };
    let dt = time.delta_secs();
    let scratch = &mut *scratch;
    scratch.rows.clear();
    let bodies = &mut world.rigidbody_set.bodies;
    let shapes = &world.colliders;
    for (link, [left, right]) in doors.links.iter().zip(&mut doors.candidates) {
        if left.is_empty() || right.is_empty() {
            continue;
        }
        // Cull distant bodies before sorting the ones that can meet this tick.
        let furthest = |list: &[Candidate]| {
            list.iter()
                .map(|c| c.reach)
                .fold(f32::NEG_INFINITY, f32::max)
        };
        let (a_max, b_max) = (furthest(left), furthest(right));
        if a_max + b_max < 0. {
            continue;
        }
        left.retain(|c| c.reach + b_max >= 0.);
        right.retain(|c| c.reach + a_max >= 0.);
        for list in [&mut *left, &mut *right] {
            list.sort_unstable_by(|a, b| b.reach.total_cmp(&a.reach).then(a.entity.cmp(&b.entity)));
        }
        let map = link.door.map(Side::A);
        let to_b = Pose::new(map.translation.to_array().into(), map.angle);
        let to_a = to_b.inverse();
        for a in left {
            for b in right.iter() {
                if a.reach + b.reach < 0. {
                    break;
                }
                if (a.along - b.along).abs() > a.radius + b.radius || a.body == b.body {
                    continue;
                }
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
                    || world
                        .joints
                        .impulse_joints
                        .joints_between(ha, hb)
                        .any(|(_, j)| !j.data.contacts_enabled)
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
                scratch.manifolds.clear();
                if DefaultQueryDispatcher
                    .contact_manifolds(
                        &(pose_a.inverse() * pose_b),
                        ca.shape(),
                        cb.shape(),
                        prediction,
                        &mut scratch.manifolds,
                        &mut None,
                    )
                    .is_err()
                {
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
                let acceleration = |body: &RigidBody| {
                    let inverse = body.mass_properties().effective_inv_mass;
                    (config.gravity * body.gravity_scale() * body.mass() + body.user_force())
                        * inverse
                };
                let acceleration = to_a.rotation * acceleration(rb) - acceleration(ra);
                let steps = world
                    .simulation
                    .integration_parameters
                    .num_solver_iterations
                    + ra.additional_solver_iterations()
                        .max(rb.additional_solver_iterations());
                // A support impulse is spread over Rapier's substeps. Its mean time is (N-1)dt/2N.
                let support_time = dt * 0.5 * (1. - 1. / steps.max(1) as f32);
                let mut hit = ContactPayload {
                    other_frame: Some(map),
                    ..default()
                };
                for manifold in &scratch.manifolds {
                    let face = pose_a * manifold.subshape_pos1().copied().unwrap_or_default();
                    let na = face.rotation * manifold.local_n1;
                    let nb = to_b.rotation * na;
                    let start = scratch.rows.len();
                    let mut deepest = 0f32;
                    let mut points = [(Vec2::ZERO, 0.); 2];
                    for (out, point) in points.iter_mut().zip(&manifold.points) {
                        *out = (
                            face * point.local_p1 + na * point.dist * 0.5,
                            point.dist - skin,
                        );
                    }
                    let points = &mut points[..manifold.points.len()];
                    if !clip_face(link.door, points) {
                        continue;
                    }
                    for &(pa, gap) in points.iter() {
                        let pb = to_b * pa;
                        let v = to_a.rotation * rb.velocity_at_point(pb) - ra.velocity_at_point(pa);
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
                        if ra.is_sleeping() && rb.is_sleeping() {
                            continue;
                        }
                        let mass =
                            |x, y| reciprocal(inverse_mass(ra, pa, x) + inverse_mass(rb, pb, y));
                        let support = -dt * acceleration.dot(na);
                        let target = -speed.min(0.) * bounce + support;
                        deepest = deepest.max(-gap - SLOP);
                        scratch.rows.push(Row {
                            pair,
                            bodies: [ha, hb],
                            points: [pa, pb],
                            normals: [na, nb],
                            normal_mass: mass(na, nb),
                            tangent_mass: mass(na.perp(), nb.perp()),
                            friction,
                            target,
                            normal: 0.,
                            tangent: 0.,
                            delay: if speed < 0. && gap > SLOP {
                                (-gap / speed).min(dt)
                            } else if support > 0. {
                                support_time * support / (target - speed).max(support)
                            } else {
                                0.
                            },
                            correction: 0.,
                        });
                    }
                    if deepest > 0. {
                        let inv = na.dot(na * ra.mass_properties().effective_inv_mass)
                            + nb.dot(nb * rb.mass_properties().effective_inv_mass);
                        scratch.rows[start].correction =
                            (0.5 * deepest).min(cap * dt) * reciprocal(inv);
                    }
                }
                if !hit.points.is_empty() {
                    doors.contacts.current.insert(pair, hit);
                }
            }
        }
    }
    if scratch.rows.is_empty() {
        return;
    }
    for _ in 0..10 {
        let mut changed = false;
        for row in &mut scratch.rows {
            changed |= row.iterate(bodies);
        }
        if !changed {
            break;
        }
    }
    for row in &scratch.rows {
        row.finish(bodies);
        doors.contacts.current.get_mut(&row.pair).unwrap().impulse += row.normal;
    }
}

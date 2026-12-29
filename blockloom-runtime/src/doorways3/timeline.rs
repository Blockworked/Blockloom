//! One clock for the whole resident Rapier context. Only the physics step can retry.
mod checkpoint;
mod kinematic;
mod moving;
mod skin;
use self::checkpoint::Checkpoint;
use self::kinematic::KinematicTarget;
use super::*;
use bevy::ecs::schedule::ScheduleLabel;
use bevy_rapier3d::rapier::{
    dynamics::{LockedAxes, RigidBodyHandle, RigidBodyType},
    parry::query::{self, NonlinearRigidMotion},
};
use rp::{
    PhysicsSet, RapierContextColliders, RapierContextJoints, RapierContextSimulation,
    RapierRigidBodySet, TimestepMode,
};

pub(super) const CONTACT_TOLERANCE: f32 = 0.0001;
const TIME_TOLERANCE: f32 = 0.000001;
pub(super) const MAX_STEPS: usize = 48;

#[derive(Clone, Copy, Debug)]
pub(crate) struct CrossingReceipt {
    pub tick: u64,
    pub ordinal: usize,
    pub incoming: rp::Velocity,
    pub outgoing: rp::Velocity,
    pub transport_work: f32,
    pub revision: u64,
    pub side: Side,
    pub fraction: f32,
    pub before: Transform,
    pub after: Transform,
    pub map: Frame3,
    pub linear_bias: Vec3,
    pub angular_bias: Vec3,
}

#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct Prepare;
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct Advance;

pub(crate) fn scheduled(
    doors: Res<Doorways3>,
    cloth: Query<(), With<crate::cloth::Body>>,
    config: Query<&rp::RapierConfiguration>,
    following: Option<Res<crate::server::Following>>,
) -> bool {
    following.is_none()
        && (doors.has_continuous_pair() || !cloth.is_empty())
        && config.single().is_ok_and(|c| c.physics_pipeline_active)
}

pub(crate) fn install(app: &mut App) {
    type Plugin = rp::RapierPhysicsPlugin<crate::physics_install::d3::Hooks3<'static, 'static>>;
    app.init_resource::<crate::cloth::Admission>()
        .add_plugins(
            Plugin::default()
                .in_fixed_schedule()
                .with_physics_sets_systems(
                    [PhysicsSet::SyncBackend, PhysicsSet::Writeback]
                        .into_iter()
                        .collect(),
                ),
        )
        .add_systems(
            FixedUpdate,
            Plugin::get_systems(PhysicsSet::StepSimulation).run_if(not(scheduled)),
        )
        .add_systems(
            FixedUpdate,
            run.in_set(PhysicsSet::StepSimulation).run_if(scheduled),
        )
        .add_systems(Prepare, (refresh, dynamics::solve).chain())
        .add_systems(Advance, Plugin::get_systems(PhysicsSet::StepSimulation));
}

// Rebuild the two candidate lists at every accepted boundary, including newly moving bodies.
fn refresh(mut doors: ResMut<Doorways3>, context: rp::ReadRapierContext) {
    let context = context.single().unwrap();
    let doors = &mut *doors;
    let link = doors.pair().unwrap();
    let sources = &mut doors.sources[0];
    let all = std::mem::take(sources);
    doors.spans.clear();
    for (k, list) in all.into_iter().enumerate() {
        for mut src in list {
            let Some(&handle) = context.colliders.entity2collider().get(&src.entity) else {
                continue;
            };
            let collider = &context.colliders.colliders[handle];
            let mut owner = k;
            if let Some(parent) = collider.parent() {
                let body = &context.rigidbody_set.bodies[parent];
                let local = collider.position_wrt_parent().copied().unwrap_or_default();
                src.bounds = collider.shape().compute_aabb(&(*body.position() * local));
                if src.dynamic {
                    let side = if let Some(event) = doors.receipts.get(&src.body) {
                        event.side.other()
                    } else if link.contains(Side::A, body.translation()) {
                        Side::A
                    } else {
                        Side::B
                    };
                    owner = side as usize;
                    doors.spans.insert(src.body, (0, side));
                }
            }
            sources[owner].push(src);
        }
    }
}

type Context = (
    &'static mut RapierContextSimulation,
    &'static mut RapierContextColliders,
    &'static mut RapierContextJoints,
    &'static mut RapierRigidBodySet,
);

#[derive(Clone, Copy)]
struct Transfer {
    entity: Entity,
    handle: RigidBodyHandle,
    side: Side,
    time: f32,
}

#[derive(Clone, Copy)]
struct Impact {
    colliders: [u128; 2],
    range: f32,
}

impl Impact {
    fn stalled(self, previous: Self, fraction: f32) -> bool {
        // A joint correcting a pose error can move just as far on a shorter trial.
        self.colliders == previous.colliders
            && self.range >= previous.range * (0.5 + 0.5 * fraction)
    }
}

#[derive(Default)]
struct Events {
    impact: Option<Impact>,
    transfers: Vec<Transfer>,
    limit: Option<f32>,
    denied: Option<(f32, &'static str)>,
}

impl Events {
    fn shorten(&mut self, fraction: f32) {
        if self.limit.is_none_or(|f| fraction < f) {
            self.limit = Some(fraction);
            self.impact = None;
        }
    }

    fn deny(&mut self, fraction: f32, reason: &'static str) {
        if self.denied.is_none_or(|(t, _)| t > fraction) {
            self.denied = Some((fraction, reason));
        }
    }
}

fn scan(
    world: &World,
    start: &Checkpoint,
    end: &RapierRigidBodySet,
    dt: f32,
    gravity: Vec3,
    elapsed: f32,
    tick_length: f32,
) -> Result<Events, &'static str> {
    let doors = world.resource::<Doorways3>();
    let mut events = Events::default();
    let link = doors.pair().unwrap();
    for (h, body) in start.bodies.bodies.iter() {
        if body.is_soft_frame() || !body.is_dynamic_or_kinematic() || !body.is_enabled() {
            continue;
        }
        let Some(entity) = start.bodies.rigid_body_entity(h) else {
            continue;
        };
        if world.get::<DoorProxy>(entity).is_some() {
            continue;
        }
        let from = *body.position();
        let next = &end.bodies[h];
        let to = *next.position();
        if body.is_fast_rotation_allowed() {
            // Endpoint quaternions cannot distinguish a short turn from a full revolution.
            let angle = body.angvel().length().max(next.angvel().length()) * dt;
            if angle > std::f32::consts::FRAC_PI_2 {
                events.shorten(std::f32::consts::FRAC_PI_2 / angle);
                continue;
            }
        }
        if from == to && link.motion.is_none() {
            continue;
        }
        let Some((_, side)) = doors.continuous(from.translation) else {
            continue;
        };
        let lip = link.door.openings[side as usize];
        let mouth_travel = link.motion.map_or(0., |m| {
            (m.linear(side).length() + lip.half.length() * m.angular(side).length()) * dt
        });
        let depth = |p: Pose| lip.depth(p.translation.to_array().into());
        if depth(from) > PLANE_EPSILON {
            continue;
        }
        let mut crossing = None;
        let mut travel = from.translation.distance(to.translation) + mouth_travel;
        for &c in body.colliders() {
            let shape = &start.colliders.colliders[c];
            if shape.is_sensor() || !shape.is_enabled() {
                continue;
            }
            let local = shape.position_wrt_parent().copied().unwrap_or_default();
            let bounds = shape.shape().compute_local_aabb();
            let com = if body.is_dynamic() {
                body.local_center_of_mass()
            } else {
                Vec3::ZERO
            };
            let orbit = (local * bounds.center() - com).length()
                + bounds.half_extents().length()
                + com.length();
            travel = travel.max(
                from.translation.distance(to.translation)
                    + mouth_travel
                    + short_spin(from.rotation, to.rotation).length() * orbit,
            );
            if depth(from).max(depth(to)) + orbit + mouth_travel < 0. {
                continue;
            }
            let result = if let Some(motion) = link.motion {
                sweep::crossing_moving(
                    lip,
                    motion,
                    side,
                    doors.elapsed,
                    dt,
                    from,
                    to,
                    shape.shape(),
                    local,
                    com,
                )
            } else {
                sweep::crossing_com(lip, from, to, shape.shape(), local, com)
            };
            match result {
                sweep::Outcome::Clear => {}
                sweep::Outcome::Cross(f) => crossing = Some(f),
                sweep::Outcome::Blocked(f) => {
                    if f * dt <= TIME_TOLERANCE {
                        return Err("Portal rim obstructed: widen the opening or add a solid jamb");
                    }
                    events.shorten(f * 0.99);
                }
                sweep::Outcome::Unknown => {
                    return Err(
                        "Unresolved portal sweep: use a supported primitive or reduce the step",
                    );
                }
            }
        }
        let Some(f) = crossing else { continue };
        if link.motion.is_some() && is_controller(world, entity) {
            if world
                .get::<crate::engine::ActorId>(entity)
                .and_then(|actor| blockloom_core::physics::controller::last_move(&actor.0))
                .is_some_and(|m| m.error.is_some())
            {
                events.deny(
                    f,
                    "Portal controller path blocked: clear the receiving space",
                );
                continue;
            }
            let event = link.at(doors.elapsed + f64::from(dt * f));
            let map = event.door.map(side);
            // Only an accepted gravity arc knows the derivative and receiving leg.
            let fraction = (elapsed + f * dt) / tick_length;
            if gravity.distance(rotate(map, gravity)) > 1e-4
                && crate::controller::crossing_velocity(world, entity, fraction).is_none()
            {
                events.deny(
                    f,
                    "Portal turns gravity: align the openings' up axes or set gravity to zero",
                );
                continue;
            }
        }
        if world
            .get::<crate::plugin_meshes::PluginBody>(entity)
            .is_some()
        {
            events.deny(
                f,
                "Plugin member transfer unavailable: keep the member pivot in its room",
            );
            continue;
        }
        if doors.receipts.contains_key(&entity) {
            events.deny(f, "Repeated portal transfer: increase the fixed rate");
            continue;
        }
        let locks = body.locked_axes();
        if [LockedAxes::TRANSLATION_LOCKED, LockedAxes::ROTATION_LOCKED]
            .into_iter()
            .any(|mask| locks.intersects(mask) && !locks.contains(mask))
        {
            events.deny(
                f,
                "Partial world axis lock at portal: release the lock before crossing",
            );
            continue;
        }
        if (1. - f) * dt > TIME_TOLERANCE || (1. - f) * travel > CONTACT_TOLERANCE {
            // A pivot starting exactly on the lip still needs a positive solver interval.
            let resolution = (TIME_TOLERANCE / dt).min(CONTACT_TOLERANCE / travel);
            events.shorten(f.max(resolution * 0.5));
        }
        events.transfers.push(Transfer {
            entity,
            handle: h,
            side,
            time: f,
        });
    }
    Ok(events)
}

// Bound both the original trajectory and motion acquired in the tentative solve.
// A TOI only cuts time. The next pass must find a clipped manifold to apply a row.
fn contacts(
    doors: &Doorways3,
    start: &Checkpoint,
    simulation: &RapierContextSimulation,
    end: &RapierRigidBodySet,
    dt: f32,
    events: &mut Events,
) -> Result<(), &'static str> {
    let link = doors.pair().unwrap();
    let bodies = &start.bodies.bodies;
    let colliders = &start.colliders;
    let frame = moving::SweptFrame::new(link, doors.elapsed, dt);
    // A local row can already have arrested the free path. Always certify the solved path.
    let resolved = |a, b| {
        simulation
            .narrow_phase
            .contact_pair(a, b)
            .is_some_and(|pair| {
                pair.has_any_active_contact() && pair.total_impulse_magnitude() > 0.
            })
    };
    let mut all = Vec::new();
    for (k, sources) in doors.sources[0].iter().enumerate() {
        for src in sources {
            let Some(&handle) = colliders.entity2collider().get(&src.entity) else {
                continue;
            };
            let c = &colliders.colliders[handle];
            let Some(h) = c.parent() else { continue };
            if !src.dynamic || !c.is_enabled() || c.is_sensor() {
                continue;
            }
            let map = if k == 0 {
                Pose::IDENTITY
            } else {
                as_pose(link.door.map(Side::B))
            };
            let body = &bodies[h];
            let local = c.position_wrt_parent().copied().unwrap_or_default();
            let lift = |p: Pose| {
                if k != 0 && link.motion.is_some() {
                    Pose::from_parts(
                        link.contact_point(Side::B, p.translation),
                        map.rotation * p.rotation,
                    )
                } else {
                    map * p
                }
            };
            let origin = *body.position() * local;
            let centre = local.inverse_transform_point(body.local_center_of_mass());
            let motion = |start: Pose, finish: Pose| {
                NonlinearRigidMotion::new(
                    start,
                    centre,
                    finish * centre - start * centre,
                    short_spin(start.rotation, finish.rotation),
                )
            };
            let endpoints = [
                body.predict_position_using_velocity(dt) * local,
                *end.bodies[h].position() * local,
            ];
            // Same-room casts use the exact coordinates of Rapier's local manifold.
            let paths = endpoints.map(|to| motion(origin, to));
            for (other_handle, other) in colliders.colliders.iter() {
                if !other.is_enabled()
                    || other.is_sensor()
                    || other.parent().is_some_and(|p| bodies[p].is_dynamic())
                    || !c.collision_groups().test(other.collision_groups())
                    || !c.solver_groups().test(other.solver_groups())
                {
                    continue;
                }
                let pose = |set: &RapierRigidBodySet| {
                    other.parent().map_or(*other.position(), |p| {
                        *set.bodies[p].position()
                            * other.position_wrt_parent().copied().unwrap_or_default()
                    })
                };
                let (a, b) = (pose(&start.bodies), pose(end));
                let fixed = NonlinearRigidMotion::new(
                    a,
                    Vec3::ZERO,
                    b.translation - a.translation,
                    short_spin(a.rotation, b.rotation),
                );
                let first = usize::from(resolved(handle, other_handle));
                for path in &paths[first..] {
                    cut(path, c, &fixed, other, dt, events, |t, _| t)?;
                }
            }
            let across = if k == 0 {
                paths
            } else {
                endpoints.map(|to| motion(lift(origin), lift(to)))
            };
            all.push((k, h, handle, c, paths, across));
        }
    }
    for (i, &(a, ha, ia, ca, local_a, across_a)) in all.iter().enumerate() {
        for &(b, hb, ib, cb, local_b, across_b) in &all[i + 1..] {
            if ha == hb
                || !ca.collision_groups().test(cb.collision_groups())
                || !ca.solver_groups().test(cb.solver_groups())
            {
                continue;
            }
            let first = usize::from(a == b && resolved(ia, ib));
            let (ma, mb) = if a == b {
                (local_a, local_b)
            } else {
                (across_a, across_b)
            };
            for (mut left, mut right) in ma.into_iter().zip(mb).skip(first) {
                // Every cross-chart cast sees a stationary A lip. Local paths remain inertial.
                let (raw_a, raw_b) = (left, right);
                let moving = frame.as_ref().filter(|_| a != b);
                if let Some(frame) = moving {
                    let distance =
                        (left.start * left.local_center).distance(right.start * right.local_center);
                    if distance
                        > frame.reach(a, &left, ca) + frame.reach(b, &right, cb) + CONTACT_TOLERANCE
                    {
                        continue;
                    }
                    frame.freeze(a, &mut left, ca, events);
                    frame.freeze(b, &mut right, cb, events);
                }
                cut(&left, ca, &right, cb, dt, events, |t, range| {
                    // Sources are grouped by side, so every cross pair starts in A.
                    let Some(frame) = moving else { return t };
                    debug_assert_eq!((a, b), (0, 1));
                    frame.refine((&raw_a, ca), (&raw_b, cb), t, range)
                })?;
                if a != b
                    && let Some(f) =
                        sweep::prism_entry(link.door.openings[0], &left, ca, &right, cb)?
                {
                    events.shorten(f);
                }
            }
        }
    }
    Ok(())
}

fn cut(
    left: &NonlinearRigidMotion,
    ca: &bevy_rapier3d::rapier::geometry::Collider,
    right: &NonlinearRigidMotion,
    cb: &bevy_rapier3d::rapier::geometry::Collider,
    dt: f32,
    events: &mut Events,
    refine: impl Fn(f32, f32) -> f32,
) -> Result<(), &'static str> {
    let skin = ca.contact_skin() + cb.contact_skin();
    let travel = |m: &NonlinearRigidMotion,
                  shape: &dyn bevy_rapier3d::rapier::parry::shape::Shape| {
        let bounds = shape.compute_local_aabb();
        let radius = (bounds.center() - m.local_center).length() + bounds.half_extents().length();
        m.angvel.length() * radius
    };
    let range = (left.linvel - right.linvel).length()
        + travel(left, ca.shape())
        + travel(right, cb.shape());
    if range <= CONTACT_TOLERANCE {
        return Ok(());
    }
    let a = ca.shape().compute_aabb(&left.start);
    let b = cb.shape().compute_aabb(&right.start);
    if ((a.center() - b.center()).abs() - a.half_extents() - b.half_extents()).max_element()
        > range + skin
    {
        return Ok(());
    }
    let distance = query::distance(&left.start, ca.shape(), &right.start, cb.shape())
        .map_err(|_| "Unsupported portal contact: use convex primitives")?
        .distance;
    if distance <= skin + CONTACT_TOLERANCE || distance > range + skin {
        return Ok(());
    }
    let time = if left.angvel.length_squared() + right.angvel.length_squared() < 1e-12 {
        let options = query::ShapeCastOptions {
            max_time_of_impact: 1.,
            target_distance: skin,
            ..default()
        };
        query::cast_shapes(
            &left.start,
            left.linvel,
            ca.shape(),
            &right.start,
            right.linvel,
            cb.shape(),
            options,
        )
        .map_err(|_| "Unsupported portal sweep: use convex primitives")?
    } else {
        skin::cast(left, ca.shape(), right, cb.shape(), skin)?
    };
    if let Some(hit) = time {
        if !hit.time_of_impact.is_finite() || hit.time_of_impact < 0. {
            return Err("Unresolved portal contact: reduce speed or increase the fixed rate");
        }
        // A near-zero nonlinear TOI can precede the fastest possible closure of this gap.
        let earliest = (distance - skin - CONTACT_TOLERANCE) / range;
        let f = refine(hit.time_of_impact.max(earliest), range).max(earliest);
        if f < 1.
            && (dt * (1. - f) > TIME_TOLERANCE || range * (1. - f) > CONTACT_TOLERANCE)
            && events.limit.is_none_or(|old| f < old)
        {
            events.shorten(f);
            events.impact = Some(Impact {
                colliders: [ca.user_data, cb.user_data],
                range,
            });
        }
    }
    Ok(())
}

// Limit the deviation of a linear sweep from a mouth's actual path to 0.025 mm.
fn interval(link: Link, time: f64, dt: f32) -> f32 {
    let Some(motion) = link.motion else { return dt };
    let path = motion.segment(time);
    let speed = [Side::A, Side::B]
        .map(|s| motion.linear(s).length())
        .into_iter()
        .sum::<f32>();
    let mut h = dt;
    // The velocity is continuous. A near-end shuttle reversal needs a curvature
    // bound over both arcs, not an extra nanosecond of constraint stabilization.
    if path.duration > f64::from(TIME_TOLERANCE) && path.duration < f64::from(dt - TIME_TOLERANCE) {
        h = path.duration as f32;
    }
    let acceleration = if path.duration < f64::from(h) {
        8. / motion.period
    } else {
        path.acceleration.abs() as f32
    };
    if speed * acceleration > 0. {
        h = h.min((2. * CONTACT_TOLERANCE / (speed * acceleration)).sqrt());
    }
    h
}

fn is_controller(world: &World, entity: Entity) -> bool {
    world
        .get_resource::<crate::controller::ControllerEntities>()
        .is_some_and(|controllers| controllers.actors.values().any(|&e| e == entity))
}

fn commit(
    world: &mut World,
    ctx: &mut QueryState<Context>,
    transfer: Transfer,
    fraction: f32,
    instant: f64,
    dt: f32,
    targets: &mut HashMap<RigidBodyHandle, KinematicTarget>,
) {
    let Transfer {
        entity,
        handle,
        side,
        ..
    } = transfer;
    let doors = world.resource::<Doorways3>();
    let link = doors.pair().unwrap();
    let sample = link.rest.sample(link.motion, instant);
    let map = sample.door.map(side);
    let drift = sample.drift(side);
    let revision = doors.rooms.revision;
    let ordinal = doors.receipts.len();
    let tick = world.non_send::<Engine>().contact_ticks;
    let scale = world
        .get::<Transform>(entity)
        .map_or(Vec3::ONE, |t| t.scale);
    let controller = is_controller(world, entity);
    let derivative = crate::controller::crossing_velocity(world, entity, fraction);
    let (mut sim, mut shapes, mut joints, mut bodies) = ctx.single_mut(world).unwrap();
    let body = &mut bodies.bodies[handle];
    let before = Transform {
        translation: body.translation(),
        rotation: *body.rotation(),
        scale,
    };
    let after = mapped(before, map);
    let lift = as_pose(map);
    let incoming = rp::Velocity {
        linear: derivative.unwrap_or_else(|| body.linvel()),
        angular: body.angvel(),
    };
    // A prescribed pivot and its COM differ when the receiving room spins.
    let com = if !controller {
        after.translation + after.rotation * body.local_center_of_mass()
    } else {
        after.translation
    };
    let linear_bias = Vec3::from_array(drift.at(com.to_array().into()).to_array());
    let angular_bias = if controller {
        Vec3::ZERO
    } else {
        Vec3::from_array(drift.angular.to_array())
    };
    let mut receipt = CrossingReceipt {
        tick,
        revision,
        ordinal,
        side,
        fraction,
        before,
        after,
        map,
        linear_bias,
        angular_bias,
        transport_work: 0.,
        incoming,
        outgoing: rp::Velocity {
            linear: rotate(map, incoming.linear) + linear_bias,
            angular: rotate(map, incoming.angular) + angular_bias,
        },
    };
    debug_assert!(receipt.incoming.linear.is_finite() && receipt.incoming.angular.is_finite());
    let energy = body.kinetic_energy();
    body.set_position(Pose::from_parts(after.translation, after.rotation), true);
    body.set_linvel(receipt.outgoing.linear, true);
    body.set_angvel(receipt.outgoing.angular, true);
    if body.is_dynamic() && link.motion.is_some() {
        receipt.transport_work = body.kinetic_energy() - energy;
    }
    trace!(work = receipt.transport_work, drift = ?receipt.angular_bias, "portal transfer");
    if let Some(target) = targets.get_mut(&handle) {
        let pivot = rp::Velocity {
            linear: drift
                .at(after.translation.to_array().into())
                .to_array()
                .into(),
            angular: angular_bias,
        };
        target.map(lift, pivot, fraction * dt);
    }
    let moved = body.colliders().to_vec();
    bodies.propagate_modified_body_positions_to_colliders(&mut shapes);
    let params = sim.integration_parameters;
    for h in moved {
        let shape = &shapes.colliders[h];
        if shape.is_enabled() {
            let bounds = shape.compute_broad_phase_aabb(&params, &bodies.bodies);
            sim.broad_phase.set_aabb(&params, h, bounds);
        }
    }
    let mut updated = Vec::new();
    joints
        .impulse_joints
        .map_attached_joints_mut(handle, |first, _, h, joint| {
            if joint.data.mapped_contact.is_some() {
                return;
            }
            let route = joint
                .data
                .second_to_first
                .is_none()
                .then_some(if first == handle { side } else { side.other() });
            joint.data.second_to_first = route.map(|s| as_pose(sample.door.map(s)));
            joint.data.second_to_first_motion = None;
            joint.impulses.fill(0.);
            joint.mapped_work = 0.;
            for limit in &mut joint.data.limits {
                limit.impulse = 0.;
            }
            for motor in &mut joint.data.motors {
                motor.impulse = 0.;
            }
            updated.push((h, route));
        });
    let mut doors = world.resource_mut::<Doorways3>();
    for (h, route) in updated {
        if let Some(side) = route {
            doors.routes.insert(h, side);
        } else {
            doors.routes.remove(&h);
        }
    }
    doors.crossed.insert(entity, lift);
    doors.receipts.insert(entity, receipt);
}

fn configure(
    simulation: &mut RapierContextSimulation,
    set: &mut RapierRigidBodySet,
) -> (bevy_rapier3d::rapier::dynamics::IntegrationParameters, bool) {
    let params = &mut simulation.integration_parameters;
    let saved = (*params, set.bodies.set_exact_angular_integration(true));
    params.max_ccd_substeps = params.max_ccd_substeps.min(1);
    params.num_solver_iterations = 1;
    // A change of frame can alter particle speed. Only the event clock cuts the sweep.
    params.soft_bodies.max_extra_substeps = 0;
    params.num_internal_pgs_iterations = 32;
    params.num_internal_stabilization_iterations = 0;
    params.contact_recycling = false;
    params.contact_softness.natural_frequency = 1e6;
    params.static_contact_softness.natural_frequency = 1e6;
    saved
}

// The unfolded scene runs stock StepSimulation with the pilot's integration settings.
#[cfg(test)]
pub(crate) fn configure_reference(world: &mut World) {
    let (mut simulation, mut set) = world
        .query::<(&mut RapierContextSimulation, &mut RapierRigidBodySet)>()
        .single_mut(world)
        .unwrap();
    configure(&mut simulation, &mut set);
}

fn run(world: &mut World) {
    if let Some(reason) = world.resource::<Doorways3>().stopped {
        stop(world, reason);
        return;
    }
    let saved = *world.resource::<TimestepMode>();
    let TimestepMode::Fixed { dt, .. } = saved else {
        unreachable!()
    };
    let gravity = world
        .query::<&rp::RapierConfiguration>()
        .single(world)
        .unwrap()
        .gravity;
    let mut ctx = world.query::<Context>();
    let (_, shapes, joints, bodies) = ctx.single(world).unwrap();
    let mut cloth = match crate::cloth::Tick::begin(world, bodies, shapes) {
        Ok(tick) => tick,
        Err(reason) => {
            stop(world, reason);
            return;
        }
    };
    if !joints.entity2multibody_joint().is_empty() {
        stop(
            world,
            "Unsupported portal constraints: use rigid bodies and impulse joints",
        );
        return;
    }
    let (original, original_rotation) = {
        let (mut sim, _, _, mut set) = ctx.single_mut(world).unwrap();
        configure(&mut sim, &mut set)
    };
    let (_, shapes, joints, set) = ctx.single(world).unwrap();
    // A powered joint pressing against a stop still has an active load at zero speed.
    let driven: Vec<_> = joints
        .impulse_joints
        .iter()
        .filter(|(_, joint)| {
            let data = &joint.data;
            data.is_enabled()
                && data.motors.iter().enumerate().any(|(i, m)| {
                    data.motor_axes.bits() & (1 << i) != 0
                        && m.max_force > 0.
                        && ((m.target_vel != 0. && m.damping > 0.)
                            || (m.stiffness > 0. && m.impulse != 0.))
                })
        })
        .flat_map(|(_, joint)| [joint.body1(), joint.body2()])
        .filter(|&h| set.bodies[h].is_dynamic())
        .collect();
    let doors = world.resource::<Doorways3>();
    let link = doors.pair();
    let copies: Vec<_> = doors
        .copies
        .iter()
        .filter_map(|(proxy, copy)| {
            link?.motion?;
            Some(moving::Mirror {
                body: *set.entity2body().get(&copy.entity)?,
                source: *shapes.entity2collider().get(&proxy.source)?,
                side: proxy.region.other(),
            })
        })
        .collect();
    let mut targets = set
        .bodies
        .iter()
        .filter(|(_, b)| b.body_type() == RigidBodyType::KinematicPositionBased)
        .map(|(h, b)| {
            let bends = set
                .rigid_body_entity(h)
                .and_then(|e| world.get::<crate::controller::KinematicPath>(e))
                .into_iter()
                .flat_map(|path| path.0.iter().map(|&(f, p)| (f * dt, p)))
                .collect();
            (h, KinematicTarget::new(b, bends, dt))
        })
        .collect::<HashMap<_, _>>();
    let mut elapsed = 0.;
    let tick_start = world.resource::<Doorways3>().elapsed;
    let mut remaining = dt;
    let mut duration = dt;
    let mut aggregate = crate::contacts::MappedPairs::default();
    let (previous, previous_triggers) = {
        let mut doors = world.resource_mut::<Doorways3>();
        (
            std::mem::take(&mut doors.contacts.current),
            std::mem::take(&mut doors.triggers),
        )
    };
    let mut reason = "Physics event budget exhausted: increase the fixed rate";
    let mut prepare = true;
    let mut retry = None;
    for step in 0..MAX_STEPS {
        if prepare && link.is_some() {
            if let Err(error) = moving::routes(world, &mut ctx) {
                reason = error;
                break;
            }
            world.run_schedule(Prepare);
        }
        let start = Checkpoint::begin(world, &mut ctx);
        let clock = tick_start + f64::from(elapsed);
        if let Some(link) = link {
            duration = interval(link, clock, duration);
        }
        duration = cloth.interval(duration);
        if let Err(error) = cloth.admit(world, &start.bodies, &start.colliders) {
            start.finish(world, &mut ctx, false);
            reason = error;
            break;
        }
        let bodies = ctx.single_mut(world).unwrap().3;
        let bodies = &mut bodies.into_inner().bodies;
        for &handle in &driven {
            bodies[handle].wake_up(true);
        }
        for path in targets.values() {
            duration = duration.min(path.remaining(elapsed, dt));
        }
        for (&h, target) in &targets {
            target.drive(&mut bodies[h], elapsed, duration, dt);
        }
        if let Some(link) = link
            && !copies.is_empty()
        {
            let sample = link.rest.sample(link.motion, clock);
            for copy in &copies {
                copy.drive(&start, bodies, sample);
            }
        }
        let slice = crate::cloth::Slice {
            start: tick_start,
            clock,
            duration,
            tick_length: dt,
            fraction: ((elapsed + duration) / dt).min(1.),
            gravity,
        };
        if let Err(error) = cloth.drive(&mut ctx.single_mut(world).unwrap().3, slice) {
            start.finish(world, &mut ctx, false);
            reason = error;
            break;
        }
        *world.resource_mut::<TimestepMode>() = TimestepMode::Fixed {
            dt: duration,
            substeps: 1,
        };
        world.resource_mut::<Doorways3>().segment_dt = Some(duration);
        world.run_schedule(Advance);
        world.resource_mut::<Doorways3>().segment_dt = None;
        if let Some(link) = link
            && !copies.is_empty()
        {
            let sample = link.rest.sample(link.motion, clock + f64::from(duration));
            let (_, mut shapes, _, mut bodies) = ctx.single_mut(world).unwrap();
            for copy in &copies {
                copy.place(&start, &mut bodies.bodies, sample);
            }
            bodies.propagate_modified_body_positions_to_colliders(&mut shapes);
        }
        if !world
            .resource::<Messages<rp::PhysicsQuarantineEvent>>()
            .is_empty()
        {
            start.finish(world, &mut ctx, false);
            reason = "Non-finite portal trial: check masses, forces and actor transforms";
            break;
        }
        let doors = world.resource::<Doorways3>();
        let (simulation, _, _, end) = ctx.single(world).unwrap();
        let result = (|| {
            let mut events = if link.is_some() {
                let mut events = scan(world, &start, end, duration, gravity, elapsed, dt)?;
                contacts(doors, &start, simulation, end, duration, &mut events)?;
                events
            } else {
                Events::default()
            };
            if let Some(f) = cloth.verify(
                &start.bodies,
                &start.colliders,
                end,
                doors,
                duration,
                gravity,
            )? {
                events.shorten(f);
            }
            // An earlier physical hit can prevent an unsupported transfer altogether.
            if let Some((at, reason)) = events.denied
                && events.limit.is_none_or(|first| first >= at)
            {
                return Err(reason);
            }
            Ok(events)
        })();
        let mut events = match result {
            Err(error) => {
                start.finish(world, &mut ctx, false);
                reason = error;
                break;
            }
            Ok(events) => events,
        };
        trace!(step, elapsed, duration, limit = ?events.limit, "portal event");
        if let Some(f) = events.limit {
            start.finish(world, &mut ctx, false);
            // Bisect only if the same cast lost less than half the expected travel.
            let stalled = events
                .impact
                .zip(retry)
                .is_some_and(|(impact, (prior, used))| impact.stalled(prior, used));
            let f = if stalled { f.min(0.5) } else { f };
            retry = events.impact.map(|impact| (impact, f));
            let shorter = duration * f;
            if !(0. < shorter && shorter < duration && elapsed + shorter > elapsed) {
                reason = "Portal time precision exhausted: reduce speed or increase the fixed rate";
                break;
            }
            duration = shorter;
            prepare = false;
            continue;
        }
        if let Err(error) = crate::plugin_joints::check_routes(
            world,
            &start.bodies,
            ctx.single(world).unwrap().3,
            duration,
        ) {
            start.finish(world, &mut ctx, false);
            reason = error;
            break;
        }
        if let Some(link) = link
            && !copies.is_empty()
        {
            let (sim, shapes, _, end) = ctx.single(world).unwrap();
            let at = link.rest.sample(link.motion, clock);
            let work = moving::scenery_work(world, at, &start, sim, shapes, end);
            world.resource_mut::<Doorways3>().contact_work += work;
        }
        let (simulation, _, _, set) = ctx.single(world).unwrap();
        cloth.accepted(
            elapsed,
            slice,
            &start.bodies,
            set,
            &start.colliders,
            simulation,
        );
        start.finish(world, &mut ctx, true);
        world.resource_scope(|world, mut doors: Mut<Doorways3>| {
            let (sim, shapes, joints, bodies) = ctx.single(world).unwrap();
            crate::constraints::d3::accumulate(&mut doors, joints, bodies);
            if link.is_some_and(|l| l.motion.is_some()) {
                for (_, joint) in joints.impulse_joints.iter() {
                    if joint.data.second_to_first_motion.is_some()
                        && (!bodies.bodies[joint.body1()].is_sleeping()
                            || !bodies.bodies[joint.body2()].is_sleeping())
                    {
                        if joint.data.mapped_contact.is_some() {
                            doors.contact_work += joint.mapped_work;
                        } else {
                            doors.joint_work += joint.mapped_work;
                        }
                    }
                }
            }
            let time = (elapsed + duration) / dt;
            if link.is_some() && time < 1. {
                // Only accepted poses can bend a rendered trajectory. Receipts own the cut itself.
                for (h, body) in bodies.bodies.iter() {
                    if !body.is_dynamic_or_kinematic()
                        || !body.is_enabled()
                        || events.transfers.iter().any(|t| t.handle == h)
                    {
                        continue;
                    }
                    let Some(entity) = bodies.rigid_body_entity(h) else {
                        continue;
                    };
                    let Some(transform) = world.get::<Transform>(entity) else {
                        continue;
                    };
                    let pose = Transform {
                        translation: body.translation(),
                        rotation: *body.rotation(),
                        scale: transform.scale,
                    };
                    doors.samples.entry(entity).or_default().push((time, pose));
                }
            }
            // Only accepted segments contribute to gameplay contact totals.
            for pair in sim
                .narrow_phase
                .contact_pairs()
                .filter(|p| p.has_any_active_contact())
            {
                let source = |h| {
                    let entity = shapes.collider_entity(h)?;
                    if let Some(chart) = world.get::<crate::cloth::Chart>(entity) {
                        return Some(chart.root);
                    }
                    Some(
                        world
                            .get::<DoorProxy>(entity)
                            .map_or(entity, |proxy| proxy.source),
                    )
                };
                if let (Some(a), Some(b)) = (source(pair.collider1), source(pair.collider2)) {
                    let rows = pair.soft_contact_impulses();
                    let impulse = if rows.is_empty() {
                        pair.total_impulse_magnitude()
                    } else {
                        rows.iter().map(|r| r.normal_impulse).sum()
                    };
                    *doors.impulses.entry((a.min(b), a.max(b))).or_default() += impulse;
                }
            }
            doors
                .contacts
                .readback(&joints.impulse_joints, &bodies.bodies);
            let doors = &mut *doors;
            for ((a, b), mut hit) in doors.contacts.current.drain() {
                let total = doors.impulses.entry((a.min(b), a.max(b))).or_default();
                *total += hit.impulse;
                hit.impulse = *total;
                // Keep the impact witness when subsequent unloaded rows turn or separate.
                let first = aggregate.entry((a, b)).or_insert(hit);
                first.impulse = *total;
            }
        });
        events
            .transfers
            .sort_by(|a, b| a.time.total_cmp(&b.time).then(a.entity.cmp(&b.entity)));
        for transfer in events.transfers {
            let fraction = ((elapsed + transfer.time * duration) / dt).clamp(0., 1.);
            let instant = tick_start + f64::from(elapsed + transfer.time * duration);
            commit(
                world,
                &mut ctx,
                transfer,
                fraction,
                instant,
                dt,
                &mut targets,
            );
            cloth.handoff(transfer.entity, transfer.side);
        }
        elapsed += duration;
        let mut doors = world.resource_mut::<Doorways3>();
        let instant = tick_start + f64::from(elapsed);
        doors.elapsed = instant;
        doors.rooms.sample(instant);
        remaining = dt - elapsed;
        if remaining <= f32::EPSILON * dt {
            break;
        }
        duration = remaining;
        prepare = true;
        retry = None;
    }
    cloth.publish(world);
    *world.resource_mut::<TimestepMode>() = saved;
    ctx.single_mut(world).unwrap().0.integration_parameters = original;
    ctx.single_mut(world)
        .unwrap()
        .3
        .bodies
        .set_exact_angular_integration(original_rotation);
    // A local start and the end of a mapped row are one logical contact.
    let (sim, shapes, _, _) = ctx.single(world).unwrap();
    aggregate.retain(|&(a, b), _| {
        let handle = |e| shapes.entity2collider().get(&e).copied();
        !handle(a).zip(handle(b)).is_some_and(|(a, b)| {
            sim.narrow_phase
                .contact_pair(a, b)
                .is_some_and(|pair| pair.has_any_active_contact())
        })
    });
    let mut doors = world.resource_mut::<Doorways3>();
    let doors = &mut *doors;
    doors
        .samples
        .retain(|entity, _| doors.receipts.contains_key(entity));
    doors.contacts.current = aggregate;
    doors.contacts.previous = previous;
    doors.previous_triggers = previous_triggers;
    if let Err(error) = moving::routes(world, &mut ctx) {
        stop(world, error);
    } else if remaining > f32::EPSILON * dt {
        stop(world, reason);
    }
}

fn stop(world: &mut World, reason: &'static str) {
    error!("{reason}");
    use blockloom_core::vm::Effect;
    let failure = Effect::Error {
        actor: String::new(),
        message: reason.into(),
    };
    if let Some(mut outgoing) = world.get_resource_mut::<crate::server::Outgoing>() {
        // Only the client can report an integrated server's error to the editor.
        outgoing
            .0
            .extend([failure, Effect::SetPaused { paused: true }]);
    } else {
        world.non_send_mut::<Engine>().report_output(&failure);
    }
    world.resource_mut::<Doorways3>().stopped = Some(reason);
    let now = world.resource::<Time>().elapsed_secs_f64();
    crate::world::set_paused(&mut world.non_send_mut::<Engine>(), true, now);
}

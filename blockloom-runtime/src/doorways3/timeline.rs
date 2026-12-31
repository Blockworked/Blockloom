//! One clock for the whole resident Rapier context. Only the physics step can retry.
mod casts;
mod checkpoint;
mod kinematic;
mod moving;
mod skin;
use self::casts::contacts;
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
use blockloom_core::physics::doorway3::MAX_EVENT_STEPS as MAX_STEPS;
pub(super) const MAX_INTERVALS: usize = 2 * MAX_STEPS;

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
    app.add_plugins(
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
        // A trigger-only body still has an owner. Extra sensors on a solid
        // body must not enlarge the hull that admits or blocks its crossing.
        let has_solid = body.colliders().iter().any(|&c| {
            let shape = &start.colliders.colliders[c];
            shape.is_enabled() && !shape.is_sensor()
        });
        for &c in body.colliders() {
            let shape = &start.colliders.colliders[c];
            if !shape.is_enabled() || (shape.is_sensor() && has_solid) {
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
) -> (
    bevy_rapier3d::rapier::dynamics::IntegrationParameters,
    bool,
    bool,
) {
    let params = &mut simulation.integration_parameters;
    let saved = (
        *params,
        set.bodies.set_exact_angular_integration(true),
        set.soft_bodies.set_preload_elements(true),
    );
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

// Re-solving the sheet moves the predicted seam time. Charge repeated
// estimates together only after Rapier advances the whole world.
const MAX_TRIALS: usize = 4 * MAX_STEPS;

#[derive(Default)]
struct TrialBudget {
    used: usize,
    refinements: usize,
    intervals: usize,
}

impl TrialBudget {
    fn begin(&mut self) -> bool {
        if self.used >= MAX_STEPS || self.intervals >= MAX_INTERVALS {
            return false;
        }
        self.used += 1;
        true
    }

    fn refine_material(&mut self) {
        self.refinements += 1;
    }

    fn accept(&mut self, crossed: bool) {
        // A confirmed change of room can split an interval for each material point.
        self.intervals += 1;
        self.used -= self.refinements + usize::from(crossed);
        self.refinements = 0;
    }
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
    let mut cloth = match crate::cloth::Tick::begin(world, bodies, shapes, dt) {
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
    let (original, original_rotation, original_preload) = {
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
    let mut copies: Vec<_> = doors
        .copies
        .iter()
        .filter_map(|(proxy, copy)| {
            link?;
            let body = *set.entity2body().get(&copy.entity)?;
            if !set.bodies[body].is_kinematic() {
                return None;
            }
            Some(moving::Mirror {
                body,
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
    let mut material_retry = None;
    let mut budget = TrialBudget::default();
    for step in 0..MAX_TRIALS {
        if !budget.begin() {
            break;
        }
        if prepare && link.is_some() {
            if let Err(error) = moving::routes(world, &mut ctx) {
                reason = error;
                break;
            }
            world.run_schedule(Prepare);
        }
        let start = Checkpoint::begin(world, &mut ctx);
        let clock = tick_start + f64::from(elapsed);
        // Partition the tick first. A looser bound on the opening's curvature
        // must not change the cloth cadence in an otherwise identical world.
        duration = cloth.interval(duration);
        if let Some(link) = link {
            duration = interval(link, clock, duration);
        }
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
                copy.place(&start.colliders, &mut bodies.bodies, sample);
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
        let mut material_cut = None;
        let result = (|| {
            let mut events = if link.is_some() {
                let mut events = scan(world, &start, end, duration, gravity, elapsed, dt)?;
                contacts(
                    doors,
                    &start,
                    simulation,
                    end,
                    &copies,
                    duration,
                    &mut events,
                )?;
                events
            } else {
                Events::default()
            };
            if let Some(cut) = cloth.verify(
                &start.bodies,
                &start.colliders,
                end,
                doors,
                duration,
                gravity,
            )? && events.limit.is_none_or(|older| cut.fraction < older)
            {
                material_cut = Some((cut.crossing, duration * (1. - cut.fraction)));
                events.shorten(cut.fraction);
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
        trace!(step, elapsed, duration, limit = ?events.limit, material = ?material_cut, "portal event");
        if let Some(f) = events.limit {
            start.finish(world, &mut ctx, false);
            // Bisect only if the same cast lost less than half the expected travel.
            let stalled = events
                .impact
                .zip(retry)
                .is_some_and(|(impact, (prior, used))| impact.stalled(prior, used));
            // A cloth contact can creep toward the endpoint just like a crossing.
            // Bisect and verify again if the discarded time fails to halve.
            let slow =
                material_cut
                    .zip(material_retry)
                    .is_some_and(|((id, tail), (other, prior))| {
                        id == other && f > 0.75 && tail >= 0.5 * prior
                    });
            let f = if stalled || slow { f.min(0.5) } else { f };
            if material_cut.is_some() {
                budget.refine_material();
            }
            material_retry = material_cut;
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
            && link.motion.is_some()
            && !copies.is_empty()
        {
            let (sim, shapes, _, end) = ctx.single(world).unwrap();
            let at = link.rest.sample(link.motion, clock);
            let work = moving::scenery_work(world, at, &start, sim, shapes, end);
            world.resource_mut::<Doorways3>().contact_work += work;
        }
        let (simulation, _, _, set) = ctx.single(world).unwrap();
        let (mut hits, crossed) = cloth.accepted(
            elapsed,
            slice,
            &start.bodies,
            set,
            &start.colliders,
            simulation,
        );
        reports::capture(
            world,
            &start.bodies,
            set,
            &start.colliders,
            simulation,
            &mut hits,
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
            #[cfg(test)]
            {
                doors.accepted_intervals.push(duration);
                doors.last_accepted_trial = step + 1;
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
            doors.accept_contacts(world.resource::<Messages<rp::CollisionEvent>>(), hits);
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
            if !copies.is_empty() {
                moving::handoff(world, &mut ctx, &mut copies, transfer, instant);
            }
            cloth.handoff(transfer.entity, transfer.side);
        }
        budget.accept(crossed);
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
        material_retry = None;
    }
    cloth.publish(world, (elapsed / dt).min(1.));
    *world.resource_mut::<TimestepMode>() = saved;
    let (mut sim, _, _, mut set) = ctx.single_mut(world).unwrap();
    sim.integration_parameters = original;
    set.bodies.set_exact_angular_integration(original_rotation);
    set.soft_bodies.set_preload_elements(original_preload);
    let mut doors = world.resource_mut::<Doorways3>();
    let doors = &mut *doors;
    doors
        .samples
        .retain(|entity, _| doors.receipts.contains_key(entity));
    doors.finish_contacts(previous, previous_triggers);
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

#[cfg(test)]
mod budget_tests {
    use super::{MAX_INTERVALS, MAX_STEPS, TrialBudget};

    #[test]
    fn confirmed_crossings_are_bounded_by_the_camera_history() {
        let mut budget = TrialBudget::default();
        for _ in 0..MAX_INTERVALS {
            assert!(budget.begin());
            budget.accept(true);
        }
        assert!(!budget.begin());
    }

    #[test]
    fn a_stalled_particle_cannot_extend_the_tick() {
        let mut budget = TrialBudget::default();
        for _ in 0..MAX_STEPS {
            assert!(budget.begin());
            budget.refine_material();
        }
        assert!(!budget.begin());
    }

    #[test]
    fn a_retry_without_a_crossing_cannot_extend_the_interval_count() {
        let mut budget = TrialBudget::default();
        for _ in 0..MAX_STEPS - 3 {
            for _ in 0..3 {
                assert!(budget.begin());
                budget.refine_material();
            }
            assert!(budget.begin());
            budget.accept(false);
        }
        for _ in 0..3 {
            assert!(budget.begin());
            budget.accept(false);
        }
        assert!(!budget.begin());
    }
}

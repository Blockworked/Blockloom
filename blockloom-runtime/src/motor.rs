//! Drives each CharacterMotor: fills the player's intent from the project's
//! actions, steps the motor through its controller every fixed tick and turns
//! the actor towards where it moves.
//!
//! Core decides (see `blockloom_core::physics::motor`); this module only
//! supplies the world around it: the camera's yaw, the platform under the
//! feet and the actor's transform.

use crate::controller::ControllerAccess;
use crate::engine::Engine;
use crate::vr_player::Reads;
use crate::world::WorldCamera;
use bevy::prelude::*;
use blockloom_core::movers::Invulnerable;
use blockloom_core::physics::PhysicsPlan;
use blockloom_core::physics::motor::{self, MotorOwner, MoveSpace};
use blockloom_core::scene::Mode;
use blockloom_core::vm::Event;
use std::collections::{BTreeMap, HashMap};

/// Registers every motor of a plan and forgets the last world's.
pub fn register_plan(plan: &PhysicsPlan) {
    motor::reset();
    for planned in &plan.motors {
        motor::register(&planned.actor, planned.spec.clone());
    }
}

/// Forgets every motor: the world is going away.
pub fn clear() {
    motor::reset();
}

/// The same accepted transfer that moved the Rapier body owns its controller.
pub(crate) fn cross_portals(
    engine: NonSend<Engine>,
    doors: Res<crate::doorways3::Doorways3>,
    actors: Query<&crate::engine::ActorId>,
    mut facing: ResMut<crate::player_camera::BodyFacing>,
    mut views: Option<ResMut<crate::server::SeatViews>>,
    mut consumed: Local<Option<(u64, u64, u64)>>,
) {
    // A later refusal can pause this tick after Rapier accepted a crossing.
    let Some(first) = doors.receipts.values().next() else {
        return;
    };
    // Playing the same scene again reuses its serial and resets its tick.
    let stamp = (engine.document, first.revision, first.tick);
    if !engine.running || *consumed == Some(stamp) {
        return;
    }
    *consumed = Some(stamp);
    for (&entity, receipt) in &doors.receipts {
        if let Ok(id) = actors.get(entity) {
            // There may be several fixed steps before the next camera update.
            if engine
                .actor(&id.0)
                .is_some_and(|a| a.components.camera().is_some())
                && let Some(spec) = blockloom_core::physics::controller::spec_of(&id.0)
            {
                let up = Vec3::from(spec.up_unit(Mode::ThreeD));
                let turn = crate::doorways3::as_pose(receipt.map).rotation;
                let old = Quat::from_rotation_arc(Vec3::Y, up);
                let new = Quat::from_rotation_arc(Vec3::Y, turn * up);
                let yaw = |angle| {
                    (new.inverse() * turn * old * Quat::from_rotation_y(angle))
                        .to_euler(EulerRot::YXZ)
                        .0
                };
                if let Some(pending) = facing.0.get_mut(&id.0) {
                    *pending = yaw(*pending);
                }
                facing.1 = facing.1.map(yaw);
                if let Some(views) = &mut views {
                    views.transport(&id.0, yaw);
                }
            }
            blockloom_core::physics::controller::cross_portal(
                &id.0,
                receipt.map,
                receipt.linear_bias.to_array(),
            );
        }
    }
}

/// The action's name for the nth local player.
fn action_name(base: &str, player: u8) -> String {
    if player == 0 {
        base.to_string()
    } else {
        format!("{base} P{}", player + 1)
    }
}

/// One guest tick of a LAN seat's motor input.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SeatStep {
    pub stick: [f32; 2],
    pub jump_held: bool,
    pub sprint: bool,
    pub crouch: bool,
    /// The guest's camera yaw that tick, for a camera-relative motor.
    pub yaw: Option<f32>,
}

impl SeatStep {
    /// Reads a tick's input from its actions by base name (`Move`, `Jump`,
    /// `Sprint`, `Crouch`), as `find` answers held and stick for a name.
    pub fn read(find: impl Fn(&str) -> Option<(bool, [f32; 2])>, yaw: Option<f32>) -> Self {
        Self {
            stick: find("Move").map_or([0.0; 2], |(_, v)| v),
            jump_held: find("Jump").is_some_and(|(held, _)| held),
            sprint: find("Sprint").is_some_and(|(held, _)| held),
            crouch: find("Crouch").is_some_and(|(held, _)| held),
            yaw,
        }
    }

    /// The motor's move direction for this stick.
    pub fn direction(&self, mode: Mode) -> [f32; 3] {
        match mode {
            // Up on the stick is away from the camera (-Z).
            Mode::ThreeD => [self.stick[0], 0.0, -self.stick[1]],
            Mode::TwoD => [self.stick[0], self.stick[1], 0.0],
        }
    }
}

/// The guest ticks each seated LAN guest sent for this host tick. A seat's
/// motor runs once for each, and not at all while the next hasn't come, so
/// the host runs exactly the ticks the guest predicted its player through.
#[derive(Resource, Default)]
pub struct SeatSteps(pub BTreeMap<u8, Vec<SeatStep>>);

/// A world whose frames latch player 1's motors (`latch_player_input`), so
/// the fixed step leaves that player's presses to it.
#[derive(Resource)]
pub struct FrameLatch;

/// Fills player-owned motors once a fixed tick, after LAN seats are fed:
/// guests' players everywhere, and every player on a world with no frames
/// of its own (an integrated server). Presses are edges of `held` per tick,
/// so a snapshot repeated across ticks presses once.
pub fn latch_tick_input(
    // Core keeps motors and the snapshot in thread-local state: stay on the main thread.
    _main: NonSend<Engine>,
    framed: Option<Res<FrameLatch>>,
    seats: Option<Res<SeatSteps>>,
    layers: Option<Res<crate::physics_install::PhysicsLayers>>,
    drives: Option<Res<crate::vr_player::Drives>>,
    mut held: Local<HashMap<String, bool>>,
) {
    let mode = layers
        .and_then(|layers| layers.mode)
        .unwrap_or(Mode::ThreeD);
    for actor in motor::actors() {
        let Some(spec) = motor::spec_of(&actor) else {
            continue;
        };
        if spec.owner != MotorOwner::Player || (spec.player == 0 && framed.is_some()) {
            continue;
        }
        // A seated guest's ticks are run one by one in `drive_motors`.
        if seats
            .as_ref()
            .is_some_and(|s| s.0.contains_key(&spec.player))
        {
            continue;
        }
        let (stick, jump_held, sprint, crouch) = blockloom_core::sense::read(|sense| {
            let find = |base: &str| sense.actions.get(&action_name(base, spec.player));
            (
                find("Move").map(|a| a.vector).unwrap_or([0.0; 2]),
                find("Jump").is_some_and(|a| a.held),
                find("Sprint").is_some_and(|a| a.held),
                find("Crouch").is_some_and(|a| a.held),
            )
        });
        let direction = match mode {
            Mode::ThreeD => [stick[0], 0.0, -stick[1]],
            Mode::TwoD => [stick[0], stick[1], 0.0],
        };
        let reads = drives.as_ref().map_or(Reads::All, |d| d.reads(&actor));
        if reads == Reads::Nothing {
            held.remove(&actor);
            continue;
        }
        let direction = if reads == Reads::All {
            direction
        } else {
            [0.0; 3]
        };
        let was = held.insert(actor.clone(), jump_held).unwrap_or(false);
        motor::submit_input(
            &actor,
            direction,
            jump_held && !was,
            jump_held,
            sprint,
            crouch,
        );
    }
}

/// Fills the intent of every player-owned motor from the published actions.
/// Runs after the sensors are published, so a press this frame is seen.
pub fn latch_player_input(
    engine: NonSend<Engine>,
    layers: Option<Res<crate::physics_install::PhysicsLayers>>,
    drives: Option<Res<crate::vr_player::Drives>>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let mode = layers
        .and_then(|layers| layers.mode)
        .unwrap_or(Mode::ThreeD);
    for actor in motor::actors() {
        let Some(spec) = motor::spec_of(&actor) else {
            continue;
        };
        if spec.owner != MotorOwner::Player {
            continue;
        }
        let (direction, jump_pressed, jump_held, sprint, crouch) =
            blockloom_core::sense::read(|sense| {
                let find = |base: &str| sense.actions.get(&action_name(base, spec.player));
                let stick = find("Move").map(|a| a.vector).unwrap_or([0.0; 2]);
                let jump = find("Jump");
                (
                    match mode {
                        // Up on the stick is away from the camera (-Z).
                        Mode::ThreeD => [stick[0], 0.0, -stick[1]],
                        Mode::TwoD => [stick[0], stick[1], 0.0],
                    },
                    jump.is_some_and(|a| a.pressed),
                    jump.is_some_and(|a| a.held),
                    find("Sprint").is_some_and(|a| a.held),
                    find("Crouch").is_some_and(|a| a.held),
                )
            });
        let direction = match drives.as_ref().map_or(Reads::All, |d| d.reads(&actor)) {
            Reads::Nothing => continue,
            Reads::Buttons => [0.0; 3],
            Reads::All => direction,
        };
        motor::submit_input(&actor, direction, jump_pressed, jump_held, sprint, crouch);
    }
}

/// An explicit teleport breaks carry even below the distance threshold.
#[derive(Component)]
pub(crate) struct Teleported;

type Poses<'w, 's> = Query<
    'w,
    's,
    (
        &'static Transform,
        &'static GlobalTransform,
        Option<Ref<'static, Teleported>>,
    ),
>;

/// Where the platform an actor stands on was when it last looked.
#[derive(Clone, Debug)]
pub(crate) struct CarriedPose {
    support: String,
    entity: Option<Entity>,
    position: Vec3,
    rotation: Quat,
    tick: u64,
    episode: u64,
    anchor: Option<crate::controller::d3::portal::Anchor>,
}

type Carried = HashMap<String, CarriedPose>;

/// One support pose sample this fixed tick.
struct PoseSample {
    entity: Option<Entity>,
    position: Vec3,
    rotation: Quat,
    linear: Option<Vec3>,
    angular: Option<Vec3>,
    /// The solver integrates this body; its velocity is the next step, not
    /// the step that moved its pose, so it lacks the plugin pose check.
    solver_owned: bool,
}

/// What this rider gets from its support this tick.
#[derive(Default)]
struct CarryInfo {
    carry: [f32; 3],
    yaw: f32,
    sample: Option<blockloom_core::physics::motor::SupportSample>,
    takeoff: Option<Vec3>,
    anchor: Option<crate::controller::d3::portal::Anchor>,
}

/// Intermediate positions when a seated player catches up in one host tick.
#[cfg(test)]
#[derive(Resource, Default)]
pub struct SeatTrace(pub Vec<(Vec3, motor::MotorState)>);

/// Steps every motor one fixed tick.
pub fn drive_motors(
    // Core keeps motors in thread-local state: stay on the main thread.
    mut engine: NonSendMut<Engine>,
    access: ControllerAccess,
    cameras: Query<&GlobalTransform, With<WorldCamera>>,
    facing: Res<crate::player_camera::BodyFacing>,
    views: Option<Res<crate::server::SeatViews>>,
    transforms: Poses,
    decks: Query<(
        &crate::plugin_meshes::PluginBody,
        &Transform,
        Option<&bevy_rapier3d::prelude::Velocity>,
        Option<&bevy_rapier3d::prelude::RigidBody>,
        Entity,
    )>,
    mut commands: Commands,
    time: Res<Time<Fixed>>,
    mut carried: Local<Carried>,
    mut safe: Local<Invulnerable>,
    mut sample_clock: Local<u64>,
    seats: Option<Res<SeatSteps>>,
    (drives, planets): (
        Option<Res<crate::vr_player::Drives>>,
        Option<Res<crate::planet::Planets>>,
    ),
    #[cfg(test)] mut trace: Option<ResMut<SeatTrace>>,
    mut seat_jump: Local<HashMap<String, bool>>,
) {
    if !engine.running || engine.paused {
        return;
    }
    if engine.contact_ticks == 0 {
        safe.clear();
    }
    let actors = motor::actors();
    if actors.is_empty() {
        carried.clear();
        return;
    }
    let sample_tick = *sample_clock;
    *sample_clock = sample_tick.wrapping_add(1);
    let camera_yaw = cameras.iter().next().map(|camera| {
        let forward = camera.forward();
        (-forward.x).atan2(-forward.z)
    });
    let dt = time.timestep().as_secs_f32();
    let tick = engine.contact_ticks;
    let mode = access.mode();
    for actor in actors {
        let Some(spec) = motor::spec_of(&actor) else {
            continue;
        };
        let Some(&entity) = engine.entities.get(&actor) else {
            continue;
        };
        let Ok((transform, global, _)) = transforms.get(entity) else {
            continue;
        };
        let on_planet = stand_on(planets.as_deref(), &actor, transform);
        let tilt = motor::tilt_of(&actor)
            .map(Quat::from_array)
            .unwrap_or(Quat::IDENTITY);
        let own_yaw = (tilt.inverse() * transform.rotation)
            .to_euler(EulerRot::YXZ)
            .0;
        // On a server, or a host with guests, the seat's own camera counts.
        let (seat_yaw, seat_facing) = views
            .as_ref()
            .map_or((None, None), |views| views.for_motor(spec.player, &actor));
        let portal = access
            .doors()
            .and_then(|doors| doors.continuous(transform.translation))
            .is_some();
        // A headless first-person rig has no drawn camera to update its heading.
        let camera_yaw = if portal
            && engine
                .actor(&actor)
                .and_then(|a| a.components.camera())
                .is_some_and(|rig| rig.view == blockloom_core::components::CameraView::FirstPerson)
        {
            Some(own_yaw)
        } else {
            camera_yaw
        };
        let yaw = match spec.space {
            MoveSpace::World => 0.0,
            MoveSpace::Actor => own_yaw,
            MoveSpace::Camera => seat_yaw.or(facing.1).or(camera_yaw).unwrap_or(own_yaw),
        };
        let before_support = motor::support_of(&actor);
        let riding = !portal || motor::state_of(&actor).is_some_and(|state| state.grounded);
        // A high arc can leave both rooms while the capsule still carries a turn.
        let mapped = access
            .doors()
            .is_some_and(|doors| doors.has_continuous_pair())
            && blockloom_core::physics::controller::has_mapped_up(&actor);
        // The rider may have picked up their platform since the last sweep.
        let info = carry_of(
            &actor,
            before_support
                .as_deref()
                .filter(|id| riding && !access.holds(&actor, id)),
            if portal {
                transform.translation
            } else {
                global.translation()
            },
            portal.then_some(&access),
            &engine,
            &transforms,
            &decks,
            &mut carried,
            sample_tick,
            dt,
        );
        let drive = |actor: &str, yaw, carry, sample| {
            if portal || mapped {
                motor::drive_continuous(
                    actor,
                    yaw,
                    carry,
                    sample,
                    info.takeoff.map(|v| v.to_array()),
                )
            } else {
                motor::drive(actor, yaw, carry, sample)
            }
        };
        let steps = seats
            .as_ref()
            .filter(|_| spec.owner == MotorOwner::Player)
            .and_then(|seats| seats.0.get(&spec.player));
        let reads = drives.as_ref().map_or(Reads::All, |d| d.reads(&actor));
        let driven = match steps {
            // The game moves this headset player, not their actions.
            Some(_) if reads == Reads::Nothing => {
                access.run_at(tick, None, false, info.anchor.as_ref(), || {
                    drive(&actor, yaw, info.carry, info.sample)
                })
            }
            None => access.run_at(tick, None, false, info.anchor.as_ref(), || {
                drive(&actor, yaw, info.carry, info.sample)
            }),
            Some(steps) => {
                let mut last = None;
                let mut carry = info.carry;
                // The deck keeps moving while a packet is late. Sweep the rider
                // without spending a motor tick or repeating the last input.
                if steps.is_empty() && carry != [0.; 3] {
                    access.scope(tick, || motor::carry_idle(&actor, carry));
                }
                let mut sample = info.sample;
                if let Some(sample) = &mut sample
                    && let Some(previous) = motor::state_of(&actor).and_then(|s| s.support_tick)
                {
                    sample.tick = previous.wrapping_add(1);
                }
                let mut position = transform.translation;
                for (i, step) in steps.iter().enumerate() {
                    let was = seat_jump
                        .insert(actor.clone(), step.jump_held)
                        .unwrap_or(false);
                    motor::submit_input(
                        &actor,
                        if reads == Reads::All {
                            step.direction(mode)
                        } else {
                            [0.0; 3]
                        },
                        step.jump_held && !was,
                        step.jump_held,
                        step.sprint,
                        step.crouch,
                    );
                    let yaw = match spec.space {
                        MoveSpace::Camera => {
                            step.yaw.or(seat_yaw).or(camera_yaw).unwrap_or(own_yaw)
                        }
                        _ => yaw,
                    };
                    last = Some(access.run_at(
                        tick,
                        Some(position),
                        false,
                        info.anchor.as_ref(),
                        || drive(&actor, yaw, carry, sample),
                    ));
                    if i + 1 < steps.len() {
                        position += Vec3::from(
                            blockloom_core::physics::controller::take_pending_of(&actor),
                        );
                        #[cfg(test)]
                        if let Some(trace) = trace.as_mut() {
                            trace.0.push((position, motor::state_of(&actor).unwrap()));
                        }
                    }
                    // A second input can jump with the same deck velocity,
                    // but only the first input gets the displacement.
                    carry = [0.0; 3];
                    if i + 1 < steps.len()
                        && let Some(s) = &mut sample
                    {
                        if motor::support_of(&actor) == before_support {
                            s.tick = s.tick.wrapping_add(1);
                        } else {
                            sample = None;
                        }
                    }
                }
                if steps.len() > 1 {
                    crate::controller::commit_replay(&mut commands, entity, position);
                }
                // No guest tick came: the guest's player waits for it.
                let Some(last) = last else {
                    continue;
                };
                last
            }
        };
        let verify =
            portal && driven.is_ok() && motor::state_of(&actor).is_some_and(|s| s.grounded);
        let foot = if verify {
            access.portal_foot(&actor, transform, before_support.as_deref())
        } else {
            None
        };
        if let Some(floor) = &foot {
            motor::settle_support(
                &actor,
                before_support.as_deref(),
                info.sample.map_or([0.; 3], |s| s.velocity),
                &floor.actor,
                floor.velocity.to_array(),
                floor.normal.to_array(),
                floor.up.to_array(),
            );
        } else if verify && let Some(spec) = blockloom_core::physics::controller::spec_of(&actor) {
            let up = access
                .exterior_up(transform.translation)
                .map_or_else(|| spec.up_unit(mode), |up| up.to_array());
            motor::lost_support(&actor, info.sample, up);
        }
        let after_support = motor::support_of(&actor);
        if after_support != before_support {
            remember_support(
                &actor,
                after_support,
                &engine,
                &transforms,
                &decks,
                &mut carried,
                sample_tick,
                portal,
            );
        }
        if let Some(entry) = carried.get_mut(&actor) {
            entry.anchor = foot.map(|f| f.anchor);
        }
        let jumping = info.takeoff.is_some()
            && motor::state_of(&actor)
                .is_some_and(|s| s.last_events.contains(&motor::MotorEvent::Jump));
        let carry_yaw = if jumping { 0. } else { info.yaw };
        match driven {
            Ok(driven) => {
                // A camera that turns the body wins over the motor's own facing.
                // The write is deferred: the controller service reads every Transform.
                let turned = if let Some(yaw) = seat_facing.or(facing.0.get(&actor).copied()) {
                    Some(Quat::from_rotation_y(yaw))
                } else if let (Some(face), true) = (driven.face, driven.turn_speed > 0.0) {
                    let mut delta = face - own_yaw;
                    while delta > std::f32::consts::PI {
                        delta -= std::f32::consts::TAU;
                    }
                    while delta < -std::f32::consts::PI {
                        delta += std::f32::consts::TAU;
                    }
                    let most = driven.turn_speed.to_radians() * dt;
                    Some(Quat::from_rotation_y(own_yaw + delta.clamp(-most, most)))
                } else if carry_yaw != 0.0 {
                    // A turning deck turns who stands on it.
                    Some(Quat::from_rotation_y(own_yaw + carry_yaw))
                } else {
                    // Upright changes under a walker who keeps the heading.
                    on_planet.then(|| Quat::from_rotation_y(own_yaw))
                };
                let tilt = motor::tilt_of(&actor).map(Quat::from_array).unwrap_or(tilt);
                if let Some(rotation) = turned {
                    commands
                        .entity(entity)
                        .queue(move |mut entity: EntityWorldMut| {
                            if let Some(mut transform) = entity.get_mut::<Transform>() {
                                transform.rotation = tilt * rotation;
                            }
                        });
                }
            }
            Err(why) => {
                // Said once per cause, not once per tick.
                if engine.motor_warned.insert(format!("{actor}: {why}")) {
                    warn!("motor {actor}: {why}");
                }
            }
        }
    }
    strike_hazards(
        &mut engine,
        &transforms,
        &mut safe,
        tick as f64 * f64::from(dt),
    );
    for (actor, event) in motor::take_events() {
        engine.fire(Event::Motor { actor, event });
    }
}

/// Whether a planet pulls on an actor. Its motor gets its first footing
/// there, facing the way the actor was put.
pub(crate) fn stand_on(
    planets: Option<&crate::planet::Planets>,
    actor: &str,
    at: &Transform,
) -> bool {
    use blockloom_core::planet::kernel::gravity::Fall;
    let Some(fall) = planets.and_then(|p| p.fall(at.translation)) else {
        return false;
    };
    if let Fall::Pulled(pull) = fall
        && motor::tilt_of(actor).is_none()
    {
        motor::place_on(actor, at.rotation.to_array(), pull.as_vec3().to_array());
    }
    true
}

fn support_pose(
    support: &str,
    engine: &Engine,
    transforms: &Poses,
    decks: &Query<(
        &crate::plugin_meshes::PluginBody,
        &Transform,
        Option<&bevy_rapier3d::prelude::Velocity>,
        Option<&bevy_rapier3d::prelude::RigidBody>,
        Entity,
    )>,
    portal: bool,
) -> Option<PoseSample> {
    if support.starts_with(crate::plugin_meshes::PluginBody::PREFIX) {
        decks
            .iter()
            .find(|(body, ..)| body.0 == support)
            .map(|(_, at, velocity, body, entity)| PoseSample {
                entity: Some(entity),
                position: at.translation,
                rotation: at.rotation.normalize(),
                linear: velocity.map(|v| v.linear),
                angular: velocity.map(|v| v.angular),
                solver_owned: matches!(body, Some(bevy_rapier3d::prelude::RigidBody::Dynamic)),
            })
    } else {
        let entity = engine.entities.get(support).copied()?;
        let (transform, global, _) = transforms.get(entity).ok()?;
        let (_, rotation, position) = if portal {
            (transform.scale, transform.rotation, transform.translation)
        } else {
            global.to_scale_rotation_translation()
        };
        Some(PoseSample {
            entity: Some(entity),
            position,
            rotation: rotation.normalize(),
            linear: None,
            angular: None,
            solver_owned: false,
        })
    }
}

/// How far the point an actor stands on moved since last tick, turning
/// included, and the support point velocity at the carried anchor. A jump,
/// replacement or aliased turn is a discontinuity, not a ride.
fn carry_of(
    actor: &str,
    support: Option<&str>,
    at: Vec3,
    portal: Option<&ControllerAccess>,
    engine: &Engine,
    transforms: &Poses,
    decks: &Query<(
        &crate::plugin_meshes::PluginBody,
        &Transform,
        Option<&bevy_rapier3d::prelude::Velocity>,
        Option<&bevy_rapier3d::prelude::RigidBody>,
        Entity,
    )>,
    carried: &mut Carried,
    tick: u64,
    dt: f32,
) -> CarryInfo {
    let teleport = 5.0 * engine.project.world.mode.units_per_metre();
    let Some(support) = support else {
        carried.remove(actor);
        return CarryInfo::default();
    };
    let Some(now_pose) = support_pose(support, engine, transforms, decks, portal.is_some()) else {
        carried.remove(actor);
        return CarryInfo::default();
    };
    let mut previous = carried.get(actor).cloned();
    let raw_pose = (now_pose.position, now_pose.rotation);
    let mut now_pose = now_pose;
    let mut at = at;
    let mut point_velocity = None;
    let mut takeoff = None;
    let continuous = if let Some(access) = portal {
        if let Some(before) = &mut previous
            && let Some(anchor) = &mut before.anchor
            && access.valid_anchor(anchor)
            && let Some(mut start) = access.support_start(anchor)
            && let Some(doors) = access.doors()
            && let Some((door, rider)) = doors.continuous(at)
        {
            // The deck and rider may cross on different ticks. Compare both
            // support poses in the rider's chart, including the stored anchor.
            let event = now_pose.entity.and_then(|id| doors.receipts.get(&id));
            let current = event.map_or(anchor.side, |event| event.side.other());
            let mut prior = anchor.side;
            point_velocity = start.dynamic.then_some(start.velocity);
            if let Some(pose) = start.prescribed {
                if event.is_some() {
                    before.position = pose.translation;
                    before.rotation = pose.rotation;
                    prior = current;
                }
                // A scripted glide has already written its pose when the motor runs.
                // Use the endpoints of the leg that is carrying this foot.
                let (omega, _) = turn_twist(now_pose.rotation * before.rotation.inverse(), dt);
                start.point = before.position + before.rotation * anchor.local;
                start.velocity = (now_pose.position - before.position) / dt
                    + omega.cross(before.rotation * anchor.local);
                point_velocity = Some(support_velocity(
                    before.position,
                    now_pose.position,
                    now_pose.position + now_pose.rotation * anchor.local,
                    omega,
                    dt,
                ));
            }
            // A jump releases before the carry. An ordinary step off the edge releases after it.
            takeoff = Some(if current == rider {
                start.velocity
            } else {
                let map = door.map(current);
                let point = crate::doorways3::map_point(map, start.point);
                let bias = doors.motion().map_or(Vec3::ZERO, |(rest, motion)| {
                    let sample = rest.sample(Some(motion), doors.elapsed);
                    Vec3::from_array(sample.drift(current).at(point.to_array().into()).to_array())
                });
                crate::doorways3::rotate(map, start.velocity) + bias
            });
            let (mut earlier, mut later) = (door, door);
            let mut drift = blockloom_core::physics::doorway3::FrameMotion3::default();
            if let Some((rest, motion)) = doors.motion() {
                // Solver poses trail prescribed targets by one tick. Keep the two
                // timestamps with the two samples of the same material point.
                let (t0, t1) = if start.dynamic {
                    (doors.previous_elapsed, doors.elapsed)
                } else {
                    (doors.elapsed, doors.elapsed + f64::from(dt))
                };
                earlier = rest.sample(Some(motion), t0).door;
                let sample = rest.sample(Some(motion), t1);
                later = sample.door;
                drift = sample.drift(current);
            }
            if prior != rider {
                let map = earlier.map(prior);
                before.position = crate::doorways3::map_point(map, before.position);
                before.rotation =
                    (crate::doorways3::as_pose(map).rotation * before.rotation).normalize();
            }
            if current != rider {
                let map = later.map(current);
                now_pose.position = crate::doorways3::map_point(map, now_pose.position);
                now_pose.rotation =
                    (crate::doorways3::as_pose(map).rotation * now_pose.rotation).normalize();
                let bias = |p: Vec3| Vec3::from_array(drift.at(p.to_array().into()).to_array());
                now_pose.linear = now_pose
                    .linear
                    .map(|v| crate::doorways3::rotate(map, v) + bias(now_pose.position));
                now_pose.angular = now_pose.angular.map(|v| {
                    crate::doorways3::rotate(map, v) + Vec3::from_array(drift.angular.to_array())
                });
                let foot = now_pose.position + now_pose.rotation * anchor.local;
                point_velocity =
                    point_velocity.map(|v| crate::doorways3::rotate(map, v) + bias(foot));
            }
            at = before.position + before.rotation * anchor.local;
            anchor.side = current;
            true
        } else {
            false
        }
    } else {
        previous.as_ref().is_none_or(|p| p.anchor.is_none())
    };
    let same = previous.as_ref().is_some_and(|was| {
        continuous
            && was.support == support
            && was.entity == now_pose.entity
            && was.tick.wrapping_add(1) == tick
    });
    let mut episode = previous.as_ref().map_or(1, |was| was.episode);
    let mut info = CarryInfo::default();
    let mut delta = Vec3::ZERO;
    if same {
        let before = previous.as_mut().unwrap();
        let (step, yaw) = carry_through(
            (before.position, before.rotation),
            (now_pose.position, now_pose.rotation),
            at,
        );
        let turn = now_pose.rotation * before.rotation.inverse();
        let (omega, angle) = turn_twist(turn, dt);
        let reset = now_pose
            .entity
            .and_then(|e| transforms.get(e).ok())
            .and_then(|(_, _, reset)| reset)
            .is_some_and(|r| r.is_changed());
        let mut discontinuous =
            reset || step.length() > teleport || angle >= std::f32::consts::PI - 1.0e-4;
        if !now_pose.solver_owned
            && let (Some(linear), Some(angular)) = (now_pose.linear, now_pose.angular)
        {
            let expected = linear * dt;
            if ((now_pose.position - before.position) - expected).length()
                > 1.0e-3 + expected.length() * 0.05
            {
                discontinuous = true;
            }
            let expected_turn = Quat::from_scaled_axis(angular * dt);
            let drift = (turn * expected_turn.inverse()).normalize();
            let drift_angle = 2.0 * drift.w.abs().min(1.0).acos();
            if drift_angle > 2.0e-3 + angular.length() * dt * 0.05 {
                discontinuous = true;
            }
        }
        if discontinuous {
            episode = episode.wrapping_add(1).max(1);
            info.sample = Some(blockloom_core::physics::motor::SupportSample {
                episode,
                tick,
                velocity: [0.0; 3],
            });
        } else {
            delta = step;
            info.yaw = yaw;
            info.anchor = before.anchor.take();
            info.takeoff = takeoff.filter(|v| v.is_finite());
            let point_velocity = point_velocity.unwrap_or_else(|| {
                support_velocity(before.position, now_pose.position, at + step, omega, dt)
            });
            info.sample = Some(blockloom_core::physics::motor::SupportSample {
                episode,
                tick,
                velocity: point_velocity.to_array(),
            });
        }
    } else {
        if previous.is_some() {
            episode = episode.wrapping_add(1).max(1);
        }
        info.sample = Some(blockloom_core::physics::motor::SupportSample {
            episode,
            tick,
            velocity: [0.0; 3],
        });
    }
    if let Some(entity) = now_pose.entity
        && let Some(belt) = engine.actor(support).and_then(|a| a.components.conveyor())
    {
        let yaw = transforms
            .get(entity)
            .map_or(0.0, |(t, ..)| t.rotation.to_euler(EulerRot::ZYX).0);
        let [x, y] = belt.velocity(yaw);
        let belt_velocity = Vec3::new(x, y, 0.0);
        delta += belt_velocity * dt;
        if let Some(v) = &mut info.takeoff {
            *v += belt_velocity;
        }
        if let Some(sample) = info.sample.as_mut() {
            let v = Vec3::from(sample.velocity) + belt_velocity;
            sample.velocity = v.to_array();
        }
    }
    carried.insert(
        actor.to_string(),
        CarriedPose {
            support: support.to_owned(),
            entity: now_pose.entity,
            position: raw_pose.0,
            rotation: raw_pose.1,
            tick,
            episode,
            anchor: None,
        },
    );
    info.carry = delta.to_array();
    info
}

/// Keeps a support the motor just landed on or swapped to, so the next tick
/// has a continuous pair for that support.
fn remember_support(
    actor: &str,
    support: Option<String>,
    engine: &Engine,
    transforms: &Poses,
    decks: &Query<(
        &crate::plugin_meshes::PluginBody,
        &Transform,
        Option<&bevy_rapier3d::prelude::Velocity>,
        Option<&bevy_rapier3d::prelude::RigidBody>,
        Entity,
    )>,
    carried: &mut Carried,
    tick: u64,
    portal: bool,
) {
    let Some(support) = support else {
        carried.remove(actor);
        return;
    };
    if carried.get(actor).is_some_and(|was| was.support == support) {
        return;
    }
    let Some(pose) = support_pose(&support, engine, transforms, decks, portal) else {
        carried.remove(actor);
        return;
    };
    let episode = match carried.get(actor) {
        Some(was) => was.episode.wrapping_add(1).max(1),
        None => 1,
    };
    carried.insert(
        actor.to_string(),
        CarriedPose {
            support,
            entity: pose.entity,
            position: pose.position,
            rotation: pose.rotation,
            tick,
            episode,
            anchor: None,
        },
    );
}

pub(crate) fn support_velocity(before: Vec3, now: Vec3, moved: Vec3, omega: Vec3, dt: f32) -> Vec3 {
    (now - before) / dt.max(1.0e-4) + omega.cross(moved - now)
}

pub(crate) fn turn_twist(turn: Quat, dt: f32) -> (Vec3, f32) {
    let turn = turn.normalize();
    let turn = if turn.w < 0.0 {
        Quat::from_xyzw(-turn.x, -turn.y, -turn.z, -turn.w)
    } else {
        turn
    };
    let axis = Vec3::new(turn.x, turn.y, turn.z);
    let sin_half = axis.length();
    let angle = 2.0 * sin_half.atan2(turn.w);
    if sin_half < 1.0e-7 || dt <= 1.0e-6 {
        (Vec3::ZERO, angle)
    } else {
        (axis / sin_half * (angle / dt), angle)
    }
}

/// How a point riding a support moves when the support goes from `before`
/// to `now`, and the support's turn about up over that step.
pub(crate) fn carry_through(before: (Vec3, Quat), now: (Vec3, Quat), at: Vec3) -> (Vec3, f32) {
    // A trip through deck space can round a stationary rider away from its pose.
    if before.1 == now.1 {
        return (now.0 - before.0, 0.0);
    }
    let turn = now.1 * before.1.inverse();
    let moved = now.0 + turn * (at - before.0);
    let (yaw, _, _) = turn.to_euler(EulerRot::YXZ);
    (moved - at, if yaw.abs() < 1e-6 { 0.0 } else { yaw })
}

/// Throws every motor touching a hazard, once per invulnerability window.
fn strike_hazards(engine: &mut Engine, transforms: &Poses, safe: &mut Invulnerable, now: f64) {
    let mut hurts = Vec::new();
    for victim in motor::actors() {
        let touching = blockloom_core::sense::read(|s| {
            s.actors
                .get(&victim)
                .map(|a| a.touching.clone())
                .unwrap_or_default()
        });
        let mut hit = touching
            .iter()
            .filter_map(|id| {
                let spec = engine.actor(id)?.components.hazard()?;
                spec.enabled.then(|| (id.clone(), spec.clone()))
            })
            .collect::<Vec<_>>();
        // The same hazard wins every run, whatever the set's order.
        hit.sort_by(|a, b| a.0.cmp(&b.0));
        let Some((hazard, spec)) = hit.into_iter().next() else {
            continue;
        };
        if !safe.strike(&victim, now, spec.invulnerability) {
            continue;
        }
        let at = |id: &str| {
            engine
                .entities
                .get(id)
                .and_then(|&e| transforms.get(e).ok())
                .map(|(_, g, _)| g.translation())
        };
        let (Some(from), Some(to)) = (at(&hazard), at(&victim)) else {
            continue;
        };
        let [x, y] = spec.throw([from.x, from.y], [to.x, to.y]);
        let _ = motor::run_op(&victim, "push", [x, y, 0.0]);
        if !spec.message.is_empty() {
            hurts.push(spec.message);
        }
    }
    for message in hurts {
        engine.fire(Event::Message(message));
    }
}

#[cfg(test)]
mod carry_tests {
    use super::*;

    #[test]
    fn a_rider_off_centre_is_swung_round_a_turning_deck() {
        let before = (Vec3::new(10.0, 0.0, 0.0), Quat::IDENTITY);
        // A quarter turn about up, no translation.
        let now = (before.0, Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
        let (delta, yaw) = carry_through(before, now, Vec3::new(12.0, 1.0, 0.0));
        // (2, 1, 0) from the pivot turns to (0, 1, -2).
        assert!(
            (delta - Vec3::new(-2.0, 0.0, -2.0)).length() < 1e-5,
            "{delta}"
        );
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    }

    #[test]
    fn a_stationary_floor_never_carries_a_rider() {
        let floor = (Vec3::new(-1000.0, -50.0, 0.0), Quat::IDENTITY);
        let at = Vec3::new(-1.388889, 92.997635, 0.0);
        assert_eq!(carry_through(floor, floor, at), (Vec3::ZERO, 0.0));
    }

    #[test]
    fn a_sliding_deck_carries_by_its_translation_alone() {
        let before = (Vec3::ZERO, Quat::from_rotation_y(0.3));
        let now = (Vec3::new(0.1, 0.0, -0.2), before.1);
        let (delta, yaw) = carry_through(before, now, Vec3::new(5.0, 2.0, 3.0));
        assert!((delta - Vec3::new(0.1, 0.0, -0.2)).length() < 1e-6);
        assert_eq!(yaw, 0.0);
    }
}

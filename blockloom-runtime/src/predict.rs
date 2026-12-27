//! Local player prediction (research study 092). Native solo previews at most
//! one pending input frame. LAN guests preview fresh presses between ticks.
//!
//! Only the local [`MotorOwner::Player`] motor is predicted. The motor's
//! plan and settle are pure, so the guest runs the same motor through its own
//! copy of the level with the input it sends. Every snapshot says which of
//! those ticks the host had applied and where they left the motor; the guest
//! puts its player back there, replays the ticks the host hasn't seen, and
//! draws what moved as an offset that fades. Everyone else, and every other
//! part of the guest's player (its turn, its scale, whether it shows), still
//! comes from the host.

use crate::controller::{ControllerAccess, ControllerEntities};
use crate::engine::{Engine, PhysicsPose};
use crate::motor::{SeatStep, carry_through, support_velocity, turn_twist};
use crate::server::{Following, SeatAck, ServerLink};
use bevy::prelude::*;
use blockloom_core::physics::controller as core_controller;
use blockloom_core::physics::motor::{self, MotorOwner, MoveSpace};
use blockloom_core::sense::Sensors;
use std::collections::VecDeque;

/// Ticks of input kept for replay: what a LAN host keeps of a guest's.
const KEPT: usize = 120;
/// How fast a correction's drawn offset fades, a second.
const FADE: f32 = 12.0;

/// One fixed tick of this guest's input, as the host's motor will read it.
#[derive(Debug)]
struct Step {
    tick: u64,
    input: SeatStep,
    jump_pressed: bool,
    ride: Option<Ride>,
    playback: Option<f64>,
}

/// Replay the deck interval that was visible for this input, even if its
/// datagrams have since fallen out of the playback buffer.
#[derive(Debug)]
struct Ride {
    actor: String,
    reset: u64,
    before: Transform,
    after: Transform,
}

impl Ride {
    fn read(
        actor: &str,
        engine: &Engine,
        poses: &Query<&PhysicsPose>,
        link: &dyn ServerLink,
        dt: f32,
    ) -> Option<Self> {
        let actor = motor::support_of(actor)?;
        if link.remote_reset(&actor) {
            return None;
        }
        let reset = link.support_reset(&actor)?;
        let before = poses.get(*engine.entities.get(&actor)?).ok()?.0;
        let after = link.remote_pose(&actor, dt)?;
        Some(Self {
            actor,
            reset,
            before,
            after,
        })
    }

    fn delta(from: Transform, to: Transform, at: Vec3) -> Vec3 {
        carry_through(
            (from.translation, from.rotation),
            (to.translation, to.rotation),
            at,
        )
        .0
    }

    fn carry(
        &self,
        actor: &str,
        at: Vec3,
        engine: &Engine,
        dt: f32,
        tick: u64,
    ) -> Option<([f32; 3], motor::SupportSample)> {
        let state = motor::state_of(actor)?;
        if !state.grounded || state.support.as_ref() != Some(&self.actor) {
            return None;
        }
        let mut delta = Self::delta(self.before, self.after, at);
        let (omega, angle) = turn_twist(self.after.rotation * self.before.rotation.inverse(), dt);
        if delta.length() > crate::lan::snap_distance(engine.project.world.mode)
            || angle >= std::f32::consts::PI - 1e-4
        {
            return None;
        }
        let mut velocity = support_velocity(
            self.before.translation,
            self.after.translation,
            at + delta,
            omega,
            dt,
        );
        if let Some(belt) = engine
            .actor(&self.actor)
            .and_then(|a| a.components.conveyor())
        {
            let [x, y] = belt.velocity(self.after.rotation.to_euler(EulerRot::ZYX).0);
            let v = Vec3::new(x, y, 0.);
            delta += v * dt;
            velocity += v;
        }
        Some((
            delta.to_array(),
            motor::SupportSample {
                episode: state.support_episode.max(1),
                tick: state.support_tick.map_or(tick, |t| t.wrapping_add(1)),
                velocity: velocity.to_array(),
            },
        ))
    }
}

/// What a guest predicts of its own player, kept with its link.
#[derive(Debug, Default)]
pub struct Prediction {
    steps: VecDeque<Step>,
    jump_held: bool,
    onset: Option<Onset>,
    /// Time since movement began, used to draw the first step across redraws.
    moving_for: Option<f32>,
    /// LAN consumes each snapshot once. Solo keeps its latest baseline.
    ack: Option<SeatAck>,
    /// The actor predicted this tick.
    actor: Option<String>,
    /// Where the player was drawn before this tick's rewind.
    rewound_from: Option<Vec3>,
    /// What the last corrections moved the player by, shown fading.
    offset: Vec3,
    seat: u8,
    remote: bool,
    epoch: u64,
    reset_tick: u64,
    /// Settled guest position before this fixed step and its replay.
    pub(crate) previous: Vec3,
    /// Start display interpolation at the new baseline on this tick.
    pub(crate) snapped: bool,
    #[cfg(test)]
    pub(crate) correction: Option<f32>,
}

impl Prediction {
    #[cfg(test)]
    pub(crate) fn reset_tick(&self) -> u64 {
        self.reset_tick
    }

    #[cfg(test)]
    pub(crate) fn latest_tick(&self) -> u64 {
        self.steps.back().map_or(0, |s| s.tick)
    }

    /// Keeps tick `tick` of this world's input, which its link just sent.
    pub fn record(&mut self, tick: u64, sensors: &Sensors, yaw: Option<f32>) {
        let input = guest_input(sensors, yaw);
        // The host's motor sees a press as an edge of `held` from tick to tick.
        let step = Step {
            tick,
            input,
            jump_pressed: input.jump_held && !self.jump_held,
            ride: None,
            playback: None,
        };
        self.jump_held = input.jump_held;
        if self.steps.back().is_some_and(|s| s.tick + 1 != tick) {
            self.steps.clear();
        }
        self.steps.push_back(step);
        while self.steps.len() > KEPT {
            self.steps.pop_front();
        }
    }

    pub(crate) fn local_baseline(&self) -> bool {
        !self.remote && self.ack.is_some()
    }

    /// The integrated server coalesces input frames. Always start from its
    /// last pose, even when several fixed ticks pass without a reply.
    pub(crate) fn preview(&mut self, frame: u64, input: SeatStep, elapsed: f32) {
        self.moving_for = (input.stick != [0.; 2]).then(|| self.moving_for.unwrap_or(0.) + elapsed);
        self.steps.clear();
        if let Some(ack) = &self.ack
            && frame > ack.input_tick
        {
            self.steps.push_back(Step {
                tick: frame,
                input,
                jump_pressed: input.jump_held && !ack.jump_held,
                ride: None,
                playback: None,
            });
        }
    }

    /// Predicts nothing until there is input to again.
    pub(crate) fn rest(&mut self) {
        self.steps.clear();
        self.moving_for = None;
    }

    pub fn set_seat(&mut self, seat: u8, remote: bool) {
        if self.seat != seat || self.remote != remote {
            *self = Self {
                seat,
                remote,
                ..Default::default()
            };
        }
    }

    /// What the newest snapshot says the host applied of this guest's input.
    pub fn acknowledge(&mut self, ack: SeatAck) {
        if ack.motor.is_empty()
            || self.actor.as_ref() != Some(&ack.actor)
            || self.epoch != ack.epoch
            || self.reset_tick != ack.reset_tick
        {
            // The same seat still holds its buttons. A held jump is not a new press.
            self.steps.clear();
            self.actor = None;
            self.offset = Vec3::ZERO;
            self.rewound_from = None;
            self.onset = None;
        }
        self.epoch = ack.epoch;
        self.reset_tick = ack.reset_tick;
        self.ack = (!ack.motor.is_empty()).then_some(ack);
    }

    /// The actor this world moves itself, whose place the host's poses
    /// leave alone.
    pub fn predicted(&self) -> Option<&str> {
        self.actor.as_deref()
    }
}

/// The motor seat `seat` drives on this world, if it has one.
pub(crate) fn own_motor(seat: u8) -> Option<String> {
    let mut actors = motor::actors();
    actors.sort();
    actors.into_iter().find(|actor| {
        motor::spec_of(actor)
            .is_some_and(|spec| spec.owner == MotorOwner::Player && spec.player == seat)
    })
}

/// Picks this tick's predicted actor and, when a snapshot came, puts it back
/// where the host left it, with the host's motor state, and forgets the input
/// the host has used.
pub fn rewind(
    engine: NonSend<Engine>,
    mut following: ResMut<Following>,
    mut posed: Query<(&mut Transform, &mut PhysicsPose)>,
) {
    let following = &mut *following;
    let p = &mut following.prediction;
    p.rewound_from = None;
    p.snapped = false;
    #[cfg(test)]
    {
        p.correction = None;
    }
    if !engine.running || engine.paused || engine.rebuild || p.steps.is_empty() {
        p.actor = None;
        return;
    }
    let Some(ack) = p.ack.as_ref() else {
        return;
    };
    let snap = p.actor.take().is_none() || !p.remote;
    let actor = &ack.actor;
    if own_motor(p.seat).as_ref() != Some(actor) {
        return;
    }
    let Some(&entity) = engine.entities.get(actor) else {
        return;
    };
    let Some(server) = following.poses.get(actor) else {
        return;
    };
    let Ok((mut transform, mut physics)) = posed.get_mut(entity) else {
        return;
    };
    if let Err(why) = motor::restore_state(actor, &ack.motor, engine.project.world.mode) {
        warn!("can't predict {actor}: {why}");
        return;
    }
    if snap {
        *transform = server.transform;
        physics.0 = server.transform;
        p.offset = Vec3::ZERO;
        p.snapped = p.remote;
    } else {
        p.rewound_from = Some(transform.translation);
        transform.translation = server.transform.translation;
        physics.0.translation = server.transform.translation;
    }
    p.steps.retain(|s| s.tick > ack.input_tick);
    p.actor = Some(ack.actor.clone());
    if p.remote {
        p.ack = None;
    }
}

fn guest_input(sensors: &Sensors, yaw: Option<f32>) -> SeatStep {
    let find = |base: &str| {
        sensors
            .actions
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(base))
            .map(|(_, a)| a)
    };
    SeatStep::read(|base| find(base).map(|a| (a.held, a.vector)), yaw)
}

fn motor_yaw(space: MoveSpace, rotation: Quat, camera: Option<f32>) -> f32 {
    match space {
        MoveSpace::World => 0.,
        MoveSpace::Actor => rotation.to_euler(EulerRot::YXZ).0,
        MoveSpace::Camera => camera.unwrap_or_else(|| rotation.to_euler(EulerRot::YXZ).0),
    }
}

/// The part of the next step already drawn before its input tick.
#[derive(Debug)]
struct Onset {
    tick: u64,
    direction: Vec3,
    fraction: f32,
}

/// Plan on copies so a redraw can't consume a jump or enqueue contacts.
/// Subtract continued motion to leave gravity and platform travel on the fixed clock.
fn onset_delta(actor: &str, previous: SeatStep, input: SeatStep, rotation: Quat) -> Option<Vec3> {
    let (gravity, dt, mode, _) = core_controller::service_info()?;
    let controller = core_controller::spec_of(actor)?;
    let spec = motor::spec_of(actor)?;
    if !controller.enabled || !spec.enabled {
        return None;
    }
    let state = motor::state_of(actor)?;
    let env = motor::MotorEnv {
        mode,
        up: controller.up_unit(mode),
        gravity,
        dt,
        yaw: motor_yaw(spec.space, rotation, input.yaw),
        carry: [0.; 3],
        support_sample: None,
        headroom: !state.crouching,
        slope_limit: controller.slope_limit,
    };
    let plan = |step: SeatStep| {
        let intent = motor::MovementIntent {
            direction: step.direction(mode),
            jump_pressed: step.jump_held && !previous.jump_held,
            jump_held: step.jump_held,
            sprint: step.sprint,
            crouch: step.crouch,
        };
        state.clone().plan(&spec, &intent, &env)
    };
    let fresh = plan(input);
    let mut delta = Vec3::from(fresh.displacement) - Vec3::from(plan(previous).displacement);
    if fresh.events.contains(&motor::MotorEvent::Jump) {
        // Takeoff replaces the fall speed. Don't add the avoided fall to the jump.
        let up = Vec3::from(env.up);
        delta += up * up.dot(Vec3::from(fresh.displacement) - delta);
    }
    if !delta.is_finite() || delta == Vec3::ZERO {
        return None;
    }
    core_controller::probe_move(actor, delta.to_array()).map(Vec3::from)
}

/// Draw a fresh press before the camera follows. Only sample_tick numbers and sends it.
pub fn preview_guest(
    mut following: ResMut<Following>,
    engine: NonSend<Engine>,
    time: Res<Time>,
    fixed: Res<Time<Fixed>>,
    cameras: Query<&GlobalTransform, With<crate::world::WorldCamera>>,
    mut sets: ParamSet<(ControllerAccess, Query<(&mut Transform, &PhysicsPose)>)>,
) {
    let p = &mut following.prediction;
    if !engine.running || engine.paused || engine.rebuild || p.snapped {
        p.onset = None;
        return;
    }
    let (Some(actor), Some(last)) = (p.actor.as_deref(), p.steps.back()) else {
        return;
    };
    let Some(&entity) = engine.entities.get(actor) else {
        return;
    };
    let mut transforms = sets.p1();
    let Ok((mut draw, settled)) = transforms.get_mut(entity) else {
        return;
    };
    // At high refresh the first sampled tick can still be blending from rest.
    if let Some(onset) = &p.onset
        && onset.tick == last.tick
    {
        let left = settled.0.translation + p.offset - draw.translation;
        draw.translation += onset.direction * left.dot(onset.direction).max(0.) * onset.fraction;
    }
    let input =
        blockloom_core::sense::read(|s| guest_input(s, crate::server::camera_yaw(&cameras)));
    let start = last.input.stick == [0.; 2] && input.stick != [0.; 2];
    let jump = input.jump_held && !last.input.jump_held;
    if !start && !jump {
        if p.onset.as_ref().is_some_and(|o| o.tick != last.tick) {
            p.onset = None;
        }
        return;
    }
    let pose = *draw;
    let tick = last.tick + 1;
    let Some(delta) = sets.p0().predict_at(tick, pose.translation, || {
        onset_delta(actor, last.input, input, pose.rotation)
    }) else {
        return;
    };
    let Some(direction) = delta.try_normalize() else {
        return;
    };
    // Keep part of the first step for the tick that consumes the press.
    let progress = p
        .onset
        .as_ref()
        .filter(|onset| onset.tick == tick && onset.direction.dot(direction) > 0.)
        .map_or(0., |onset| onset.fraction);
    let fraction = (progress + time.delta_secs() / fixed.timestep().as_secs_f32()).min(0.75);
    p.onset = Some(Onset {
        tick,
        direction,
        fraction,
    });
    sets.p1().get_mut(entity).unwrap().0.translation += delta * fraction;
}

/// Runs the predicted motor: every unacknowledged tick again after a rewind,
/// else just this one.
pub fn drive(
    mut following: ResMut<Following>,
    engine: NonSend<Engine>,
    access: ControllerAccess,
    mut commands: Commands,
    transforms: Query<&Transform>,
    poses: Query<&PhysicsPose>,
    time: Res<Time<Fixed>>,
) {
    let following = &mut *following;
    let p = &mut following.prediction;
    let Some(actor) = p.actor.clone() else {
        return;
    };
    let (Some(spec), Some(&entity)) = (motor::spec_of(&actor), engine.entities.get(&actor)) else {
        return;
    };
    let Ok(transform) = transforms.get(entity) else {
        return;
    };
    let mode = access.mode();
    let dt = time.timestep().as_secs_f32();
    let link = following.server.lock().expect("server link");
    let playback = link.playback();
    let run = |step: &Step, position: Vec3| {
        let input = &step.input;
        motor::submit_input(
            &actor,
            input.direction(mode),
            step.jump_pressed,
            input.jump_held,
            input.sprint,
            input.crouch,
        );
        let yaw = motor_yaw(spec.space, transform.rotation, input.yaw);
        let (carry, sample) = step
            .ride
            .as_ref()
            .filter(|r| link.support_reset(&r.actor) == Some(r.reset))
            .and_then(|r| r.carry(&actor, position, &engine, dt, step.tick))
            .map_or(([0.; 3], None), |(delta, sample)| (delta, Some(sample)));
        let _ = access.predict_at(step.tick, position, || {
            motor::drive(&actor, yaw, carry, sample)
        });
    };
    p.previous = p.rewound_from.unwrap_or(transform.translation);
    let Some((newest, earlier)) = p.steps.make_contiguous().split_last_mut() else {
        return;
    };
    let mut replayed = transform.translation;
    if let Some(before) = p.rewound_from {
        // The reliable rider and deck are a pair. Restore their relative
        // position at the start of local playback before replaying input.
        if let Some(ride) = earlier.first().and_then(|s| s.ride.as_ref())
            && motor::support_of(&actor).as_ref() == Some(&ride.actor)
            && link.support_reset(&ride.actor) == Some(ride.reset)
            && let Some(deck) = following.poses.get(&ride.actor)
        {
            replayed += Ride::delta(deck.transform, ride.before, replayed);
        } else if let Some((tick, _)) = playback
            && let Some(draw) = earlier.first().and_then(|step| step.playback)
            && let Some(state) = motor::state_of(&actor)
            && !state.grounded
        {
            // After takeoff only the inherited velocity spans the clock gap.
            // A deck that turns or stops cannot pull a rider through the air.
            let seconds = (draw - 1. - tick as f64) as f32 * dt;
            let shift = Vec3::from(state.carrier) * seconds;
            if shift.length() < crate::lan::snap_distance(mode) {
                replayed += shift;
            }
        }
        for step in earlier.iter() {
            run(step, replayed);
            replayed += Vec3::from(core_controller::take_pending_of(&actor));
        }
        // Where the replay puts last tick's player, against where it was drawn.
        if !earlier.is_empty() {
            crate::controller::commit_replay(&mut commands, entity, replayed);
        }
        let error = before - replayed;
        #[cfg(test)]
        {
            p.correction = Some(error.length());
        }
        p.offset = if (p.offset + error).length() < crate::lan::snap_distance(mode) {
            p.offset + error
        } else {
            Vec3::ZERO
        };
    }
    newest.playback = playback.map(|(_, draw)| draw);
    newest.ride = Ride::read(&actor, &engine, &poses, link.as_ref(), dt);
    run(newest, replayed);
    // Keep the fading correction on the reachable side of a blocker.
    if p.offset.length_squared() > 1e-6
        && let Some(allowed) = access.predict_at(newest.tick, replayed, || {
            core_controller::probe_move(&actor, p.offset.to_array())
        })
    {
        p.offset = Vec3::from(allowed);
    }
    // The host announces what the motor met and did.
    let _ = motor::take_events();
    let _ = core_controller::take_hits();
    let _ = core_controller::take_moved();
}

/// Moves the predicted player by what its motor did this tick.
pub fn apply(
    // Core keeps controllers in thread-local state: stay on the main thread.
    _engine: NonSend<Engine>,
    following: Res<Following>,
    time: Res<Time>,
    fixed: Res<Time<Fixed>>,
    entities: Option<Res<ControllerEntities>>,
    mut transforms: Query<(&mut Transform, &mut GlobalTransform)>,
) {
    let pending = core_controller::take_pending();
    let (Some(actor), Some(entities)) = (following.prediction.predicted(), entities) else {
        return;
    };
    for (who, delta) in pending {
        if who != actor {
            continue;
        }
        let Some(&entity) = entities.actors.get(&who) else {
            continue;
        };
        if let Ok((mut transform, mut global)) = transforms.get_mut(entity) {
            let mut step = Vec3::from(delta);
            // A new press can arrive anywhere in the frame. Draw from its
            // midpoint so the first preview and the next reply don't stutter.
            if let Some(elapsed) = following.prediction.moving_for {
                let alpha = ((elapsed - time.delta_secs() * 0.5) / fixed.timestep().as_secs_f32())
                    .clamp(0., 1.);
                step.x *= alpha;
                if _engine.project.world.mode == blockloom_core::scene::Mode::ThreeD {
                    step.z *= alpha;
                } else if motor::spec_of(actor).is_some_and(|s| s.top_down) {
                    step.y *= alpha;
                }
            }
            transform.translation += step;
            *global = GlobalTransform::from(*transform);
        }
    }
}

/// Draws the predicted player where the last corrections left it, the
/// offset fading so a misprediction glides rather than jumps.
pub fn show_offset(
    mut following: ResMut<Following>,
    engine: NonSend<Engine>,
    time: Res<Time>,
    mut transforms: Query<&mut Transform>,
) {
    let p = &mut following.prediction;
    if p.offset == Vec3::ZERO {
        return;
    }
    p.offset *= (-FADE * time.delta_secs()).exp();
    if p.offset.length() < 1e-3 {
        p.offset = Vec3::ZERO;
    }
    let Some(entity) = p.predicted().and_then(|a| engine.entities.get(a)) else {
        return;
    };
    if let Ok(mut transform) = transforms.get_mut(*entity) {
        transform.translation += p.offset;
    }
}

/// Rapier only refreshes what queries see when it steps, which a guest's
/// physics never does: refresh it before each tick, so the predicted player
/// sweeps through the level as it stands.
pub mod refresh {
    use super::*;

    macro_rules! refresh {
        ($name:ident, $rapier:ident, $pose:expr) => {
            pub fn $name(
                following: Res<Following>,
                fixed: Res<Time<Fixed>>,
                actors: Query<(
                    &crate::engine::ActorId,
                    &$rapier::prelude::RapierRigidBodyHandle,
                )>,
                mut contexts: Query<(
                    &mut $rapier::plugin::context::RapierContextSimulation,
                    &mut $rapier::plugin::context::RapierContextColliders,
                    &mut $rapier::plugin::context::RapierRigidBodySet,
                )>,
            ) {
                // Keep solo queries ready even on frames the server already saw.
                let prediction = &following.prediction;
                if prediction.predicted().is_none() && prediction.ack.is_none() {
                    return;
                }
                let link = following.server.lock().expect("server link");
                let dt = fixed.timestep().as_secs_f32();
                for (mut simulation, mut colliders, mut bodies) in &mut contexts {
                    // A follower never integrates the kinematic target. Move
                    // the collider to the same sample the camera will see.
                    for (id, handle) in &actors {
                        let Some(body) = bodies.bodies.get(handle.0) else {
                            continue;
                        };
                        if !body.is_kinematic() {
                            continue;
                        }
                        let next = link
                            .remote_pose(&id.0, dt)
                            .map($pose)
                            .unwrap_or(*body.next_position());
                        if *body.position() != next {
                            bodies.bodies[handle.0].set_position(next, false);
                        }
                    }
                    bodies
                        .bodies
                        .propagate_modified_body_positions_to_colliders(&mut colliders.colliders);
                    let simulation = &mut *simulation;
                    let distance = simulation.integration_parameters.prediction_distance();
                    simulation.collision_pipeline.step(
                        distance,
                        &mut simulation.islands,
                        &mut simulation.broad_phase,
                        &mut simulation.narrow_phase,
                        &mut bodies.bodies,
                        &mut colliders.colliders,
                        &(),
                        &(),
                    );
                }
            }
        };
    }

    refresh!(two, bevy_rapier2d, |t: Transform| {
        bevy_rapier2d::rapier::math::Pose::new(
            t.translation.truncate(),
            t.rotation.to_scaled_axis().z,
        )
    });
    refresh!(three, bevy_rapier3d, |t: Transform| {
        bevy_rapier3d::rapier::math::Pose::from_parts(t.translation, t.rotation)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_actor_in_the_same_epoch_keeps_replay_and_smoothing() {
        let ack = SeatAck {
            actor: "runner".into(),
            epoch: 1,
            reset_tick: 10,
            motor: vec![1],
            ..Default::default()
        };
        for change in ["none", "teleport", "epoch", "motor", "seat", "missing"] {
            let mut p = Prediction {
                actor: Some(ack.actor.clone()),
                seat: 1,
                remote: true,
                epoch: ack.epoch,
                reset_tick: ack.reset_tick,
                onset: Some(Onset {
                    tick: 5,
                    direction: Vec3::X,
                    fraction: 0.5,
                }),
                offset: Vec3::X,
                rewound_from: Some(Vec3::Y),
                ..Default::default()
            };
            p.record(4, &Sensors::default(), None);
            p.jump_held = true;
            let mut next = ack.clone();
            match change {
                "teleport" => next.reset_tick += 1,
                "epoch" => next.epoch += 1,
                "motor" => next.actor = "other".into(),
                "missing" => next.motor.clear(),
                _ => {}
            }
            p.acknowledge(next);
            p.set_seat(if change == "seat" { 2 } else { 1 }, true);
            let keep = change == "none";
            assert_eq!(p.steps.len(), usize::from(keep));
            assert_eq!(p.offset != Vec3::ZERO, keep);
            assert_eq!(p.onset.is_some(), keep);
            assert_eq!(p.rewound_from.is_some(), keep);
            assert_eq!(p.predicted().is_some(), keep);
            assert_eq!(p.jump_held, change != "seat");
            assert_eq!(p.ack.is_none(), matches!(change, "seat" | "missing"));
        }
    }
}

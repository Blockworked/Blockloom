//! The CharacterMotor: the reusable gameplay layer over a CharacterController.
//!
//! Input, AI, blocks and scripts all submit the same [`MovementIntent`]; the
//! motor owns velocity, jumping, crouching and grounding state and moves the
//! controller by a displacement each fixed tick. Core decides everything here
//! (`plan` and `settle` are pure); the runtime only supplies the world through
//! the controller service and reads the answers back.

use super::controller::{
    self, CollisionFlags, ControllerProperty, Field, MoveMode, MoveResult, Surface,
};
use super::ids::ComponentId;
use crate::scene::Mode;
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;

/// Whose hands are on the motor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum MotorOwner {
    /// The runtime fills the intent from the project's actions each tick.
    #[default]
    Player,
    /// A brain or another system submits intents.
    Ai,
    /// Blocks and scripts submit intents.
    Script,
}

/// What a direction intent is measured against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum MoveSpace {
    World,
    /// Turned by the actor's own facing.
    Actor,
    /// Turned by the world camera's yaw.
    #[default]
    Camera,
}

/// What a motor statement does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum MotorAction {
    /// Steer: the vector is the direction wanted (length 1 is full speed).
    #[default]
    Intent,
    Jump,
    JumpRelease,
    SprintOn,
    SprintOff,
    CrouchOn,
    CrouchOff,
    /// Knockback: the vector is added and fades by the external drag.
    Push,
    Stop,
}

impl MotorAction {
    pub const ALL: [MotorAction; 9] = [
        Self::Intent,
        Self::Jump,
        Self::JumpRelease,
        Self::SprintOn,
        Self::SprintOff,
        Self::CrouchOn,
        Self::CrouchOff,
        Self::Push,
        Self::Stop,
    ];

    /// The op `run_op` takes.
    pub fn op(self) -> &'static str {
        match self {
            Self::Intent => "intent",
            Self::Jump => "jump",
            Self::JumpRelease => "jump release",
            Self::SprintOn => "sprint on",
            Self::SprintOff => "sprint off",
            Self::CrouchOn => "crouch on",
            Self::CrouchOff => "crouch off",
            Self::Push => "push",
            Self::Stop => "stop",
        }
    }
}

/// A motor setting a block can change during a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum MotorProperty {
    Enabled,
    #[default]
    WalkSpeed,
    SprintSpeed,
    CrouchSpeed,
    Acceleration,
    Braking,
    AirAcceleration,
    AirControl,
    TurnSpeed,
    GravityScale,
    TerminalSpeed,
    JumpHeight,
    MaxJumps,
    CoyoteTime,
    JumpBuffer,
    SlideOnSteep,
}

impl MotorProperty {
    pub const ALL: [MotorProperty; 16] = [
        Self::Enabled,
        Self::WalkSpeed,
        Self::SprintSpeed,
        Self::CrouchSpeed,
        Self::Acceleration,
        Self::Braking,
        Self::AirAcceleration,
        Self::AirControl,
        Self::TurnSpeed,
        Self::GravityScale,
        Self::TerminalSpeed,
        Self::JumpHeight,
        Self::MaxJumps,
        Self::CoyoteTime,
        Self::JumpBuffer,
        Self::SlideOnSteep,
    ];

    /// The name `set` takes; the same order as [`PROPERTIES`].
    pub fn name(self) -> &'static str {
        PROPERTIES[Self::ALL.iter().position(|p| *p == self).unwrap_or(0)]
    }
}

/// A CharacterMotor component. Speeds are world units a second and sizes
/// world units: metres in 3D, pixels in 2D (see [`CharacterMotorSpec::for_mode`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct CharacterMotorSpec {
    #[schema(skip)]
    pub id: ComponentId,
    pub enabled: bool,
    #[schema(label = "Driven by")]
    pub owner: MotorOwner,
    /// Which local player's actions drive it (0 is the first), when owned
    /// by the player.
    #[schema(min = 0, max = 16, show_if = "owner = Player")]
    pub player: u8,
    #[schema(label = "Move space", only_3d)]
    pub space: MoveSpace,
    /// Move across the whole plane with no up, gravity or jump.
    #[schema(only_2d)]
    pub top_down: bool,
    #[schema(min = 0)]
    pub walk_speed: f32,
    #[schema(min = 0)]
    pub sprint_speed: f32,
    #[schema(min = 0)]
    pub crouch_speed: f32,
    /// Speeding up on the ground, units a second squared.
    #[schema(label = "Acceleration", min = 0)]
    pub ground_acceleration: f32,
    /// Slowing down on the ground when nothing is asked.
    #[schema(label = "Braking", min = 0)]
    pub ground_braking: f32,
    #[schema(min = 0)]
    pub air_acceleration: f32,
    /// How much of the steering the air keeps (0 none, 1 all of it).
    #[schema(min = 0, max = 1)]
    pub air_control: f32,
    /// Turn the actor towards where it moves, degrees a second (0 = never).
    #[schema(unit = "°/s", min = 0, only_3d)]
    pub turn_speed: f32,
    /// Scale a diagonal intent back to unit length.
    pub normalize_input: bool,
    #[schema(min = 0)]
    pub gravity_scale: f32,
    /// The fastest it falls, along up.
    #[schema(label = "Terminal speed", min = 0.001)]
    pub terminal_fall_speed: f32,
    /// After a move that leaves the ground, reach down this far to stay on it.
    #[schema(label = "Ground snap", min = 0)]
    pub ground_snap_distance: f32,
    /// Slide down slopes past the controller's limit.
    pub slide_on_steep: bool,
    #[schema(min = 0, show_if = "slide_on_steep")]
    pub slide_speed: f32,
    #[schema(min = 0)]
    pub jump_height: f32,
    #[schema(min = 0)]
    pub max_jumps: u32,
    /// Letting go of jump while rising scales the rise by this (1 = no cut).
    #[schema(min = 0, max = 1)]
    pub jump_cut: f32,
    #[schema(unit = "s", min = 0)]
    pub coyote_time: f32,
    #[schema(unit = "s", min = 0)]
    pub jump_buffer: f32,
    /// The controller's height while crouching (0 = cannot crouch).
    #[schema(min = 0)]
    pub crouch_height: f32,
    /// How fast knockback and impulses fade, units a second squared.
    #[schema(label = "Knockback drag", min = 0)]
    pub external_drag: f32,
}

impl Default for CharacterMotorSpec {
    fn default() -> Self {
        Self::for_mode(Mode::ThreeD)
    }
}

impl CharacterMotorSpec {
    pub fn for_mode(mode: Mode) -> Self {
        let scale = match mode {
            Mode::ThreeD => 1.0,
            // About 48 pixels to the metre.
            Mode::TwoD => 48.0,
        };
        Self {
            id: ComponentId::generate(),
            enabled: true,
            owner: MotorOwner::Player,
            player: 0,
            space: if mode == Mode::ThreeD {
                MoveSpace::Camera
            } else {
                MoveSpace::World
            },
            top_down: false,
            walk_speed: 5.0 * scale,
            sprint_speed: 8.0 * scale,
            crouch_speed: 2.5 * scale,
            ground_acceleration: 50.0 * scale,
            ground_braking: 60.0 * scale,
            air_acceleration: 15.0 * scale,
            air_control: 1.0,
            turn_speed: if mode == Mode::ThreeD { 720.0 } else { 0.0 },
            normalize_input: true,
            gravity_scale: 1.0,
            terminal_fall_speed: 50.0 * scale,
            ground_snap_distance: 0.3 * scale,
            slide_on_steep: false,
            slide_speed: 6.0 * scale,
            jump_height: 1.2 * scale,
            max_jumps: 1,
            jump_cut: 0.5,
            coyote_time: 0.1,
            jump_buffer: 0.1,
            crouch_height: if mode == Mode::ThreeD { 1.0 } else { 32.0 },
            external_drag: 20.0 * scale,
        }
    }

    /// What is wrong with the numbers, by field.
    pub fn validate(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut bad = |field: &str, message: &str| out.push((field.to_string(), message.into()));
        let positive = |v: f32| v.is_finite() && v > 0.0;
        let non_negative = |v: f32| v.is_finite() && v >= 0.0;
        if !positive(self.walk_speed) {
            bad("walk_speed", "The walk speed must be above zero");
        }
        if !positive(self.sprint_speed) {
            bad("sprint_speed", "The sprint speed must be above zero");
        }
        if !non_negative(self.crouch_speed) {
            bad("crouch_speed", "The crouch speed cannot be negative");
        }
        if !positive(self.ground_acceleration) {
            bad("ground_acceleration", "The acceleration must be above zero");
        }
        if !positive(self.ground_braking) {
            bad("ground_braking", "The braking must be above zero");
        }
        if !non_negative(self.air_acceleration) {
            bad(
                "air_acceleration",
                "The air acceleration cannot be negative",
            );
        }
        if !(self.air_control.is_finite() && (0.0..=1.0).contains(&self.air_control)) {
            bad("air_control", "The air control must be 0 to 1");
        }
        if !non_negative(self.turn_speed) {
            bad("turn_speed", "The turn speed cannot be negative");
        }
        if !non_negative(self.gravity_scale) {
            bad("gravity_scale", "The gravity scale cannot be negative");
        }
        if !positive(self.terminal_fall_speed) {
            bad(
                "terminal_fall_speed",
                "The terminal speed must be above zero",
            );
        }
        if !non_negative(self.ground_snap_distance) {
            bad(
                "ground_snap_distance",
                "The snap distance cannot be negative",
            );
        }
        if !non_negative(self.slide_speed) {
            bad("slide_speed", "The slide speed cannot be negative");
        }
        if !non_negative(self.jump_height) {
            bad("jump_height", "The jump height cannot be negative");
        }
        if self.max_jumps > 8 {
            bad("max_jumps", "At most 8 jumps");
        }
        if !(self.jump_cut.is_finite() && (0.0..=1.0).contains(&self.jump_cut)) {
            bad("jump_cut", "The jump cut must be 0 to 1");
        }
        if !non_negative(self.coyote_time) {
            bad("coyote_time", "The coyote time cannot be negative");
        }
        if !non_negative(self.jump_buffer) {
            bad("jump_buffer", "The jump buffer cannot be negative");
        }
        if !non_negative(self.crouch_height) {
            bad("crouch_height", "The crouch height cannot be negative");
        }
        if !non_negative(self.external_drag) {
            bad("external_drag", "The drag cannot be negative");
        }
        out
    }

    /// The speed straight up a jump of `jump_height` needs under `gravity`
    /// (a positive pull along down), or `None` when nothing pulls back.
    pub fn jump_speed(&self, gravity: f32) -> Option<f32> {
        let pull = gravity * self.gravity_scale;
        (pull > 1e-6 && self.jump_height > 0.0).then(|| (2.0 * pull * self.jump_height).sqrt())
    }
}

/// What the owner asks for this tick. Held values persist until changed; a
/// jump press is an edge that one tick consumes.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct MovementIntent {
    /// Where to go, each axis -1 to 1, in the spec's [`MoveSpace`]: x right,
    /// z back in 3D; x and y in a top-down 2D game.
    pub direction: [f32; 3],
    pub jump_pressed: bool,
    pub jump_held: bool,
    pub sprint: bool,
    pub crouch: bool,
}

/// What the motor tells the game about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum MotorEvent {
    Jump,
    #[default]
    Land,
    LeftGround,
    HeadHit,
    StanceChanged,
}

impl MotorEvent {
    pub const ALL: [MotorEvent; 5] = [
        Self::Jump,
        Self::Land,
        Self::LeftGround,
        Self::HeadHit,
        Self::StanceChanged,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Jump => "jump",
            Self::Land => "land",
            Self::LeftGround => "leave ground",
            Self::HeadHit => "head hit",
            Self::StanceChanged => "stance change",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        let word = word.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|e| e.name() == word)
    }
}

/// One continuous sample of the support a rider stands on this fixed tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SupportSample {
    /// Episode token; changes on support change, replacement, teleport or stale poses.
    pub episode: u64,
    /// Fixed tick this sample ends on.
    pub tick: u64,
    /// World velocity of the carried point, units a second.
    pub velocity: [f32; 3],
}

/// What the world gives the motor each tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotorEnv {
    pub mode: Mode,
    /// Unit up.
    pub up: [f32; 3],
    /// The world's gravity, units a second squared.
    pub gravity: [f32; 3],
    pub dt: f32,
    /// Radians about up that the spec's space turns an intent by.
    pub yaw: f32,
    /// How far the support moved since the last tick (platform carry).
    pub carry: [f32; 3],
    /// Continuous support point velocity for this tick, when known.
    pub support_sample: Option<SupportSample>,
    /// Whether standing up would clear what is overhead.
    pub headroom: bool,
    pub slope_limit: f32,
}

/// The motor's own memory between ticks.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MotorState {
    /// Velocity the motor controls, world units a second.
    pub velocity: [f32; 3],
    /// Inherited support velocity while airborne, separate from steering.
    pub carrier: [f32; 3],
    /// The part of it along up, last tick.
    pub vertical: f32,
    /// Knockback and impulses, fading by the spec's drag.
    pub external: [f32; 3],
    pub grounded: bool,
    pub coyote: f32,
    pub buffer: f32,
    pub jumps_used: u32,
    /// A jump is rising and has not been cut or topped out.
    pub jumping: bool,
    pub crouching: bool,
    /// Horizontal speed actually made last tick.
    pub speed: f32,
    pub desired_speed: f32,
    pub slope: f32,
    pub support: Option<String>,
    /// Continuous support episode seen while grounded, zero when none.
    pub support_episode: u64,
    /// Last accepted fixed tick of that episode.
    pub support_tick: Option<u64>,
    /// Whether this tick's sample can seed a departure.
    pub support_continuous: bool,
    pub ground_normal: [f32; 3],
    /// Set the tick it landed, for reporters.
    pub landed: bool,
    pub fall_speed: f32,
    /// A steep slope it stands against, for sliding.
    pub steep: Option<[f32; 3]>,
    /// The normal of a wall it pressed against last tick.
    pub wall: Option<[f32; 3]>,
    /// Which way the motor wants the actor to face (radians about up).
    pub face: Option<f32>,
    pub warning: Option<String>,
    /// What happened on the last driven tick, for reporters.
    pub last_events: Vec<MotorEvent>,
}

/// What `plan` decided.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MotorPlan {
    pub displacement: [f32; 3],
    /// The controller height to move to, if the stance changed.
    pub height: Option<f32>,
    pub events: Vec<MotorEvent>,
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn length(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}
fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: [f32; 3], k: f32) -> [f32; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    add(a, scale(b, -1.0))
}

/// Moves `from` towards `to` by at most `step`.
fn approach(from: [f32; 3], to: [f32; 3], step: f32) -> [f32; 3] {
    let delta = sub(to, from);
    let distance = length(delta);
    if distance <= step || distance < 1e-9 {
        to
    } else {
        add(from, scale(delta, step / distance))
    }
}

impl MotorState {
    /// Vertical (along up) and horizontal parts of a vector.
    fn split(&self, v: [f32; 3], up: [f32; 3], top_down: bool) -> (f32, [f32; 3]) {
        if top_down {
            return (0.0, [v[0], v[1], 0.0]);
        }
        let vertical = dot(v, up);
        (vertical, sub(v, scale(up, vertical)))
    }

    /// Decides this tick's displacement. Pure: the move itself is the
    /// caller's, and its result comes back through [`MotorState::settle`].
    pub fn plan(
        &mut self,
        spec: &CharacterMotorSpec,
        intent: &MovementIntent,
        env: &MotorEnv,
    ) -> MotorPlan {
        self.plan_from(spec, intent, env, None)
    }

    fn plan_from(
        &mut self,
        spec: &CharacterMotorSpec,
        intent: &MovementIntent,
        env: &MotorEnv,
        takeoff: Option<[f32; 3]>,
    ) -> MotorPlan {
        let dt = env.dt;
        let mut carry = env.carry;
        let up = env.up;
        let top_down = spec.top_down && env.mode == Mode::TwoD;
        let mut plan = MotorPlan::default();
        self.landed = false;
        self.warning = None;
        let started_grounded = self.grounded;
        let mut support_velocity = None;
        self.support_continuous = false;
        if self.grounded {
            match env.support_sample {
                Some(sample)
                    if sample.episode != 0 && sample.velocity.iter().all(|v| v.is_finite()) =>
                {
                    let continuous = if self.support_episode == 0 {
                        self.support_episode = sample.episode;
                        self.support_tick = Some(sample.tick);
                        true
                    } else if sample.episode != self.support_episode {
                        // A replacement or teleport starts a new episode and
                        // cannot seed a departure on the tick it happens.
                        self.support_episode = sample.episode;
                        self.support_tick = Some(sample.tick);
                        false
                    } else if self
                        .support_tick
                        .is_none_or(|last| sample.tick == last.wrapping_add(1))
                    {
                        self.support_tick = Some(sample.tick);
                        true
                    } else {
                        self.support_episode = 0;
                        self.support_tick = None;
                        false
                    };
                    self.support_continuous = continuous;
                    if continuous {
                        support_velocity = Some(sample.velocity);
                    }
                }
                _ => {
                    self.support_episode = 0;
                    self.support_tick = None;
                }
            }
            if self.carrier != [0.0; 3] {
                // Landing rebases the preserved world velocity onto the new floor.
                let floor = support_velocity.unwrap_or([0.0; 3]);
                self.velocity = add(self.velocity, sub(self.carrier, floor));
                self.carrier = [0.0; 3];
                let down = dot(self.velocity, up);
                if down < 0.0 {
                    self.velocity = sub(self.velocity, scale(up, down));
                }
            }
        } else {
            self.support_episode = 0;
            self.support_tick = None;
        }

        // Clocks run in simulation time: coyote while it recently stood,
        // the buffer after a press.
        if self.grounded {
            self.coyote = spec.coyote_time;
            self.jumps_used = if self.jumping { self.jumps_used } else { 0 };
        } else if self.coyote > 0.0 {
            self.coyote = (self.coyote - dt).max(0.0);
            if self.coyote == 0.0 && self.jumps_used == 0 {
                // Walked off a ledge: the first jump is gone.
                self.jumps_used = 1;
            }
        }
        self.buffer = if intent.jump_pressed {
            spec.jump_buffer
        } else {
            (self.buffer - dt).max(0.0)
        };

        // Stance: crouch at once, stand only with the headroom for it.
        let wants_crouch = intent.crouch && spec.crouch_height > 0.0;
        if wants_crouch != self.crouching && (wants_crouch || env.headroom) {
            self.crouching = wants_crouch;
            plan.events.push(MotorEvent::StanceChanged);
            plan.height = Some(if wants_crouch {
                spec.crouch_height
            } else {
                0.0
            });
        }

        // Where it wants to go, turned into the world.
        let mut wish = intent.direction;
        if env.mode == Mode::ThreeD && spec.space != MoveSpace::World && env.yaw != 0.0 {
            let (s, c) = env.yaw.sin_cos();
            wish = [
                wish[0] * c + wish[2] * s,
                wish[1],
                -wish[0] * s + wish[2] * c,
            ];
        }
        if !top_down {
            wish = sub(wish, scale(up, dot(wish, up)));
        } else {
            wish[2] = 0.0;
        }
        let magnitude = length(wish);
        let clamped = if magnitude > 1.0 && spec.normalize_input {
            1.0
        } else {
            magnitude.min(1.0)
        };
        let top_speed = if self.crouching {
            spec.crouch_speed
        } else if intent.sprint {
            spec.sprint_speed
        } else {
            spec.walk_speed
        };
        let target_speed = if spec.enabled {
            top_speed * clamped
        } else {
            0.0
        };
        let target = if magnitude > 1e-6 {
            scale(wish, target_speed / magnitude)
        } else {
            [0.0; 3]
        };
        self.desired_speed = target_speed;

        let (mut vertical, horizontal) = self.split(self.velocity, up, top_down);
        // A top-down actor moves on a plane with no floor contact to brake it.
        let rate = if top_down || self.grounded {
            if clamped > 1e-3 {
                spec.ground_acceleration
            } else {
                spec.ground_braking
            }
        } else if clamped > 1e-3 {
            spec.air_acceleration * spec.air_control
        } else {
            // The air does not brake what it carries.
            0.0
        };
        let mut horizontal = approach(horizontal, target, rate * dt);

        // Slide down what is too steep to stand on.
        if spec.slide_on_steep
            && !top_down
            && let Some(normal) = self.steep
        {
            let flat = sub(normal, scale(up, dot(normal, up)));
            let flat_length = length(flat);
            if flat_length > 1e-6 {
                let downhill = scale(flat, spec.slide_speed / flat_length);
                horizontal = approach(horizontal, downhill, spec.ground_acceleration * dt);
            }
        }

        // Gravity, jumping and falling.
        let pull = -dot(env.gravity, up);
        let mut jumped = false;
        if !top_down {
            let can_ground_jump = self.grounded || self.coyote > 0.0;
            let can_air_jump = !can_ground_jump && self.jumps_used < spec.max_jumps;
            if self.buffer > 0.0 && spec.enabled && (can_ground_jump || can_air_jump) {
                match spec.jump_speed(pull) {
                    Some(speed) => {
                        vertical = speed;
                        self.jumps_used += 1;
                        self.jumping = true;
                        self.grounded = false;
                        self.coyote = 0.0;
                        self.buffer = 0.0;
                        jumped = true;
                        if started_grounded {
                            // Spend the continuous support episode once.
                            self.carrier = support_velocity.unwrap_or([0.0; 3]);
                            if support_velocity.is_some()
                                && let Some(v) = takeoff
                            {
                                // Release precedes this tick's deck arc. Use the starting tangent.
                                self.carrier = v;
                                carry = scale(v, dt);
                            }
                            self.support_episode = 0;
                            self.support_tick = None;
                            self.support_continuous = false;
                        }
                        plan.events.push(MotorEvent::Jump);
                    }
                    None => {
                        self.buffer = 0.0;
                        self.warning = Some(
                            "a jump needs gravity to bring it back down; there is none here"
                                .to_string(),
                        );
                    }
                }
            }
            if !jumped {
                if self.grounded && self.support.is_none() {
                    // Grounded within reach of a floor it never touched: a small
                    // push meets it, so the support has a name to carry by.
                    vertical = vertical.min(-pull * spec.gravity_scale * dt);
                } else if self.grounded {
                    vertical = vertical.min(0.0);
                } else {
                    vertical -= pull * spec.gravity_scale * dt;
                }
            }
            if self.jumping && !intent.jump_held && vertical > 0.0 && !jumped {
                vertical *= spec.jump_cut;
                self.jumping = false;
            }
            if vertical <= 0.0 {
                self.jumping = false;
            }
            let carrier_up = dot(self.carrier, up);
            vertical = vertical.max(-spec.terminal_fall_speed - carrier_up);
        }

        self.vertical = vertical;
        self.velocity = add(horizontal, scale(up, vertical));
        // Knockback fades; it never carries the motor's own velocity.
        let drag = spec.external_drag * dt;
        self.external = approach(self.external, [0.0; 3], drag);
        // A freshly seeded carrier starts on the next interval; this one was
        // already carried by env.carry.
        let active_carrier = if started_grounded {
            [0.0; 3]
        } else {
            self.carrier
        };
        let total = add(add(self.velocity, active_carrier), self.external);
        let mut step = scale(total, dt);
        step = add(step, carry);
        plan.displacement = step;
        self.face = (spec.turn_speed > 0.0 && length(horizontal) > 0.1 && env.mode == Mode::ThreeD)
            .then(|| (-horizontal[0]).atan2(-horizontal[2]));
        plan
    }

    /// Takes the move's result: what blocked it, where it stands now, what
    /// happened. Returns the events and, when the motor left the ground
    /// without jumping, how far to reach down to stay on it.
    pub fn settle(
        &mut self,
        spec: &CharacterMotorSpec,
        result: &MoveResult,
        env: &MotorEnv,
        dt: f32,
    ) -> (Vec<MotorEvent>, Option<f32>) {
        let up = env.up;
        let top_down = spec.top_down && env.mode == Mode::TwoD;
        let mut events = Vec::new();
        let was_grounded = self.grounded;
        let previous_support = self.support.clone();
        self.steep = None;
        self.wall = None;
        let rising = dot(add(add(self.velocity, self.carrier), self.external), up);
        let mut floor: Option<(&controller::ControllerHit, f32)> = None;
        for (index, hit) in result.hits.iter().enumerate() {
            // The normal points at the controller: moving into the surface
            // is a negative dot, which is the part to cancel.
            let surface = match CollisionFlags::classify(hit.normal, up, env.slope_limit) {
                // Seen from above, what it touches stands beside it.
                _ if top_down => Surface::Wall,
                surface => surface,
            };
            // A floor only stops the fall (below); walking up a slope keeps
            // its speed, since the controller already slid along it.
            if surface != Surface::Floor {
                let target = result.surface_velocities.get(index).map(|&v| {
                    let base = if self.grounded {
                        env.support_sample.map_or([0.; 3], |s| s.velocity)
                    } else {
                        [0.; 3]
                    };
                    let total = add(add(self.velocity, self.carrier), self.external);
                    dot(total, hit.normal).max(dot(sub(v, base), hit.normal))
                });
                for velocity in [&mut self.velocity, &mut self.carrier, &mut self.external] {
                    let into = dot(*velocity, hit.normal);
                    if into < 0.0 {
                        *velocity = sub(*velocity, scale(hit.normal, into));
                    }
                }
                if let Some(target) = target {
                    // A moving image cancels only inward speed relative to its surface.
                    let clipped = add(add(self.velocity, self.carrier), self.external);
                    let correction = scale(hit.normal, target - dot(clipped, hit.normal));
                    if self.grounded {
                        self.velocity = add(self.velocity, correction);
                    } else {
                        self.carrier = add(self.carrier, correction);
                    }
                }
            }
            match surface {
                Surface::Floor => {
                    let cosine = dot(hit.normal, up).clamp(-1.0, 1.0);
                    if floor.is_none_or(|(_, best)| cosine > best) {
                        floor = Some((hit, cosine));
                    }
                }
                Surface::Wall => {
                    let tilt = dot(hit.normal, up);
                    if top_down || tilt.abs() <= 0.05 {
                        self.wall = Some(hit.normal);
                    }
                    if !top_down && tilt > 0.05 {
                        self.steep = Some(hit.normal);
                    }
                }
                Surface::Ceiling => {}
            }
        }
        if result.flags.above && !top_down {
            if rising > 0.0 {
                for channel in [&mut self.velocity, &mut self.carrier, &mut self.external] {
                    let now = dot(*channel, up);
                    if now > 0.0 {
                        *channel = sub(*channel, scale(up, now));
                    }
                }
                events.push(MotorEvent::HeadHit);
            }
            self.jumping = false;
        }
        let grounded = result.grounded && !self.jumping && !top_down;
        match floor {
            Some((hit, cosine)) => {
                self.slope = cosine.acos().to_degrees();
                // Fixed plugin terrain has no actor to carry a rider.
                self.support = (!hit.actor.is_empty()).then(|| hit.actor.clone());
                self.ground_normal = hit.normal;
            }
            None if !grounded => {
                self.slope = 0.0;
                self.support = None;
                self.ground_normal = up;
            }
            None => {}
        }
        if grounded && (!was_grounded || self.support != previous_support) {
            self.support_episode = 0;
            self.support_tick = None;
            self.support_continuous = false;
        }
        let fall = -dot(self.velocity, up);
        if grounded {
            if !was_grounded {
                self.landed = true;
                self.fall_speed = fall.max(0.0);
                events.push(MotorEvent::Land);
            }
            let down = dot(self.velocity, up);
            if down < 0.0 {
                self.velocity = sub(self.velocity, scale(up, down));
            }
            self.vertical = self.vertical.max(0.0);
            self.jumping = false;
            self.jumps_used = 0;
        } else if was_grounded {
            if !self.jumping {
                // Final separation after snapping: spend the episode once.
                self.carrier = if self.support_continuous {
                    env.support_sample
                        .map_or([0.0; 3], |sample| sample.velocity)
                } else {
                    [0.0; 3]
                };
            }
            self.support_episode = 0;
            self.support_tick = None;
            self.support_continuous = false;
            events.push(MotorEvent::LeftGround);
        }
        self.grounded = grounded;
        if dt > 0.0 {
            let (_, flat) = self.split(
                [
                    result.effective[0] / dt,
                    result.effective[1] / dt,
                    result.effective[2] / dt,
                ],
                up,
                top_down,
            );
            self.speed = length(flat);
        }
        // Leaving the ground without a jump or a push up reaches down to hold on.
        let snap = (was_grounded
            && !grounded
            && !self.jumping
            && rising <= 1e-3
            && spec.ground_snap_distance > 0.0)
            .then_some(spec.ground_snap_distance);
        (events, snap)
    }
}

/// The motor of one actor as core holds it.
#[derive(Debug, Clone)]
struct Tracked {
    spec: CharacterMotorSpec,
    state: MotorState,
    /// World up after a tilted crossing, for camera and actor-relative intent.
    tilt: Option<glam::Quat>,
    intent: MovementIntent,
    /// The controller's standing height, to come back to from a crouch.
    standing_height: Option<f32>,
    stature: Option<Stature>,
    /// The capsule was last fitted to a real body's height.
    fitted: bool,
    /// The velocity a route asks for on the next tick, in place of the intent.
    walk: Option<[f32; 3]>,
}

/// How tall the player's own body is right now, when a headset tells: the
/// capsule is no taller, and a player who ducks has crouched.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stature {
    pub height: f32,
    pub crouched: bool,
}

#[derive(Default)]
pub(super) struct Registry {
    motors: HashMap<String, Tracked>,
    /// Events since the engine last collected them.
    outbox: Vec<(String, MotorEvent)>,
}

thread_local! {
    static REGISTRY: RefCell<Registry> = RefCell::new(Registry::default());
}

pub(super) fn swap_registry(other: &mut Registry) {
    REGISTRY.with(|slot| std::mem::swap(&mut *slot.borrow_mut(), other));
}

/// Forgets every motor: a world is being rebuilt or a run ended.
pub fn reset() {
    REGISTRY.with(|registry| *registry.borrow_mut() = Registry::default());
}

pub fn register(actor: &str, spec: CharacterMotorSpec) {
    REGISTRY.with(|registry| {
        registry.borrow_mut().motors.insert(
            actor.to_string(),
            Tracked {
                spec,
                state: MotorState::default(),
                tilt: None,
                intent: MovementIntent::default(),
                standing_height: None,
                stature: None,
                fitted: false,
                walk: None,
            },
        );
    });
}

/// Forgets the motor of an actor that is leaving a run.
pub fn unregister(actor: &str) {
    REGISTRY.with(|registry| {
        registry.borrow_mut().motors.remove(actor);
    });
}

/// Steers `actor`'s motor along a route for its next tick, at a world
/// velocity up to its own top speed. Says whether it has a motor.
pub fn walk(actor: &str, velocity: [f32; 3]) -> bool {
    REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        let Some(t) = registry.motors.get_mut(actor) else {
            return false;
        };
        t.walk = Some(velocity);
        true
    })
}

pub fn has(actor: &str) -> bool {
    REGISTRY.with(|registry| registry.borrow().motors.contains_key(actor))
}

pub fn spec_of(actor: &str) -> Option<CharacterMotorSpec> {
    REGISTRY.with(|registry| registry.borrow().motors.get(actor).map(|t| t.spec.clone()))
}

pub fn owner_of(actor: &str) -> Option<MotorOwner> {
    REGISTRY.with(|registry| registry.borrow().motors.get(actor).map(|t| t.spec.owner))
}

/// Every actor with a motor.
pub fn actors() -> Vec<String> {
    REGISTRY.with(|registry| registry.borrow().motors.keys().cloned().collect())
}

/// Events raised since the last call, by actor.
pub fn take_events() -> Vec<(String, MotorEvent)> {
    REGISTRY.with(|registry| std::mem::take(&mut registry.borrow_mut().outbox))
}

// A stationary rider shares the lift's vertical motion. Sweeping against
// its old position would snap the rider back or block the descent.
fn lift_for(state: &MotorState, carry: [f32; 3], up: [f32; 3]) -> Option<&str> {
    let vertical = dot(carry, up);
    if state.grounded && vertical != 0. && length(sub(carry, scale(up, vertical))) < 1e-6 {
        state.support.as_deref()
    } else {
        None
    }
}

/// Carry a seated rider while waiting for the next input tick.
pub fn carry_idle(actor: &str, carry: [f32; 3]) {
    let Some((_, _, mode, _)) = controller::service_info() else {
        return;
    };
    let Some(spec) = controller::spec_of(actor) else {
        return;
    };
    let state = state_of(actor);
    let lift = state
        .as_ref()
        .and_then(|m| lift_for(m, carry, spec.up_unit(mode)));
    controller::sweep(actor, controller::MoveMode::Move, carry, lift, None);
}

/// The actor that holds the motor up, for platform carry.
pub fn support_of(actor: &str) -> Option<String> {
    REGISTRY.with(|registry| registry.borrow().motors.get(actor)?.state.support.clone())
}

/// The tangent basis used by the camera and actor after a tilted crossing.
pub fn tilt_of(actor: &str) -> Option<[f32; 4]> {
    REGISTRY.with(|registry| Some(registry.borrow().motors.get(actor)?.tilt?.to_array()))
}

/// Gives a motor its first footing on a planet: upright, and facing the way
/// its actor was put there. Later ones come from walking.
pub fn place_on(actor: &str, rotation: [f32; 4], pull: [f32; 3]) {
    use glam::{Quat, Vec3};
    let Some(up) = (-Vec3::from(pull)).try_normalize() else {
        return;
    };
    let turn = Quat::from_array(rotation).normalize();
    REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        let Some(t) = registry.motors.get_mut(actor).filter(|t| t.tilt.is_none()) else {
            return;
        };
        // The heading stays in the actor's own turn about up.
        let yaw = turn.to_euler(glam::EulerRot::YXZ).0;
        let level = (turn * Quat::from_rotation_y(-yaw)).normalize();
        t.tilt = Some((lean(level * Vec3::Y, up) * level).normalize());
        controller::set_up(actor, up.to_array());
    });
}

/// The shortest turn between two ups. Opposite ones turn about a fixed side.
fn lean(from: glam::Vec3, to: glam::Vec3) -> glam::Quat {
    blockloom_planet::gravity::lean_single(from.to_array(), to.to_array()).map_or_else(
        || glam::Quat::from_axis_angle(from.any_orthonormal_vector(), std::f32::consts::PI),
        glam::Quat::from_array,
    )
}

/// Fastest a capsule comes upright when up changes at once, degrees a second.
const RIGHTING: f32 = 240.0;

/// Keeps a motor upright where it is pulled. Its basis is carried along, so
/// it faces the same way over a pole as anywhere. Only directions turn: how
/// fast it goes through the world stays what it was.
fn stand(actor: &str, pull: [f32; 3], dt: f32) {
    use glam::{Quat, Vec3};
    let Some(want) = (-Vec3::from(pull)).try_normalize() else {
        return;
    };
    REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        let Some(t) = registry.motors.get_mut(actor) else {
            return;
        };
        let basis = t.tilt.unwrap_or(Quat::IDENTITY);
        let was = basis * Vec3::Y;
        let turn = lean(was, want);
        let most = RIGHTING.to_radians() * dt;
        let turn = if was.angle_between(want) > most {
            Quat::from_axis_angle(turn.to_axis_angle().0, most)
        } else {
            turn
        };
        let basis = (turn * basis).normalize();
        let up = basis * Vec3::Y;
        t.tilt = Some(basis);
        controller::set_up(actor, up.to_array());
        let s = &mut t.state;
        let up = up.to_array();
        s.vertical = dot(s.velocity, up);
        if s.grounded {
            s.slope = dot(s.ground_normal, up).clamp(-1., 1.).acos().to_degrees();
        }
    });
}

pub(super) fn cross_portal(
    actor: &str,
    map: super::doorway3::Frame3,
    bias: [f32; 3],
    before: [f32; 3],
    up: [f32; 3],
    flight_up: Option<[f32; 3]>,
) {
    use glam::{Quat, Vec3};
    let turn = |v: [f32; 3]| (map.rotation * Vec3::from(v)).to_array();
    REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        let Some(t) = registry.motors.get_mut(actor) else {
            return;
        };
        let from = Quat::from_rotation_arc(Vec3::Y, before.into());
        let to = Quat::from_rotation_arc(Vec3::Y, up.into());
        t.tilt = (up != [0., 1., 0.]).then_some(to);
        let s = &mut t.state;
        s.velocity = turn(s.velocity);
        s.external = turn(s.external);
        s.carrier = turn(s.carrier);
        // Grounded transport is already in the support's pose delta.
        if !s.grounded {
            s.carrier = add(s.carrier, bias);
        }
        s.vertical = dot(s.velocity, flight_up.unwrap_or(up));
        if s.grounded {
            s.ground_normal = turn(s.ground_normal);
            if let Some(world_up) = flight_up {
                s.slope = dot(s.ground_normal, world_up)
                    .clamp(-1., 1.)
                    .acos()
                    .to_degrees();
            }
        } else {
            s.ground_normal = flight_up.unwrap_or_else(|| turn(s.ground_normal));
        }
        s.steep = s.steep.map(turn);
        s.wall = s.wall.map(turn);
        s.face = s.face.map(|yaw| {
            let old = from * Quat::from_rotation_y(yaw) * Vec3::NEG_Z;
            let look = to.inverse() * (map.rotation * old);
            (-look.x).atan2(-look.z)
        });
    });
}

/// Adopt the verified endpoint floor without emitting another move or landing event.
pub fn settle_support(
    actor: &str,
    previous: Option<&str>,
    previous_velocity: [f32; 3],
    floor: &str,
    velocity: [f32; 3],
    normal: [f32; 3],
    up: [f32; 3],
) {
    REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        let Some(t) = registry.motors.get_mut(actor) else {
            return;
        };
        let s = &mut t.state;
        if !s.grounded {
            return;
        }
        let support = (!floor.is_empty()).then_some(floor);
        if s.landed || previous != support {
            // Inward speed is relative to the contact point of the new floor.
            let carrier = if s.landed {
                s.carrier
            } else {
                previous_velocity
            };
            // Settle removed the downward steering speed using the stationary-floor rule.
            let incoming = if s.landed {
                sub(s.velocity, scale(up, s.fall_speed))
            } else {
                s.velocity
            };
            let relative = add(add(incoming, s.external), sub(carrier, velocity));
            let into = dot(relative, normal).min(0.);
            if s.landed {
                s.fall_speed = -into;
            }
            let clipped = sub(relative, scale(normal, into));
            // A later jump replaces steering. It must not uncover a spent normal push.
            if into < 0. {
                s.external = sub(s.external, scale(normal, dot(s.external, normal)));
            }
            s.velocity = sub(clipped, s.external);
            s.vertical = dot(s.velocity, up);
            s.carrier = [0.; 3];
            s.support_episode = 0;
            s.support_tick = None;
            s.support_continuous = false;
        }
        s.support = support.map(str::to_owned);
        s.ground_normal = normal;
        s.slope = dot(normal, up).clamp(-1., 1.).acos().to_degrees();
    });
}

/// A contact earlier in the slide cannot carry the rider after the edge.
pub fn lost_support(actor: &str, sample: Option<SupportSample>, up: [f32; 3]) {
    REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        let Some(t) = registry.motors.get_mut(actor) else {
            return;
        };
        let s = &mut t.state;
        if !s.grounded {
            return;
        }
        controller::lost_ground(actor);
        s.grounded = false;
        s.support = None;
        s.ground_normal = up;
        s.slope = 0.;
        s.support_episode = 0;
        s.support_tick = None;
        if s.landed {
            // Rapier predicts grounding slightly beyond the skin.
            s.landed = false;
            s.velocity = sub(s.velocity, scale(up, s.fall_speed));
            s.vertical = dot(s.velocity, up);
            s.fall_speed = 0.;
            s.last_events.retain(|event| *event != MotorEvent::Land);
            if let Some(i) = registry
                .outbox
                .iter()
                .rposition(|(a, e)| a == actor && *e == MotorEvent::Land)
            {
                registry.outbox.remove(i);
            }
        } else {
            s.carrier = sample
                .filter(|_| s.support_continuous)
                .map_or([0.; 3], |s| s.velocity);
            s.support_continuous = false;
            s.last_events.push(MotorEvent::LeftGround);
            registry
                .outbox
                .push((actor.to_owned(), MotorEvent::LeftGround));
        }
    });
}

/// One motor statement, the way every adapter (blocks, compiled logic,
/// scripts) states it. `op` is one of `intent` (the vector is the direction),
/// `jump`, `jump hold` / `jump release`, `sprint on|off`, `crouch on|off`,
/// `push` (the vector is added to its knockback), `set <property>` (value in
/// the first slot) or `stop`.
pub fn run_op(actor: &str, op: &str, vector: [f32; 3]) -> Result<(), String> {
    if vector.iter().any(|v| !v.is_finite()) {
        return Err("a motor statement needs finite numbers".to_string());
    }
    let words = op.trim().to_ascii_lowercase();
    REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        let Some(t) = registry.motors.get_mut(actor) else {
            return Err("this actor has no CharacterMotor".to_string());
        };
        match words.as_str() {
            "intent" => t.intent.direction = vector,
            "jump" => {
                t.intent.jump_pressed = true;
                t.intent.jump_held = true;
            }
            "jump hold" => t.intent.jump_held = true,
            "jump release" => t.intent.jump_held = false,
            "sprint on" => t.intent.sprint = true,
            "sprint off" => t.intent.sprint = false,
            "crouch on" => t.intent.crouch = true,
            "crouch off" => t.intent.crouch = false,
            "push" => t.state.external = add(t.state.external, vector),
            "stop" => {
                t.intent = MovementIntent::default();
                t.state.velocity = [0.0; 3];
                t.state.carrier = [0.0; 3];
                t.state.external = [0.0; 3];
            }
            other => {
                let Some(name) = other.strip_prefix("set ") else {
                    return Err(format!("a motor has no statement called \"{op}\""));
                };
                set_property(&mut t.spec, name, vector[0])?;
            }
        }
        Ok(())
    })
}

/// Changes one motor setting for the rest of the run.
fn set_property(spec: &mut CharacterMotorSpec, name: &str, value: f32) -> Result<(), String> {
    let mut next = spec.clone();
    match name.trim() {
        "enabled" => next.enabled = value != 0.0,
        "walk speed" => next.walk_speed = value,
        "sprint speed" => next.sprint_speed = value,
        "crouch speed" => next.crouch_speed = value,
        "acceleration" => next.ground_acceleration = value,
        "braking" => next.ground_braking = value,
        "air acceleration" => next.air_acceleration = value,
        "air control" => next.air_control = value,
        "turn speed" => next.turn_speed = value,
        "gravity scale" => next.gravity_scale = value,
        "terminal speed" => next.terminal_fall_speed = value,
        "jump height" => next.jump_height = value,
        "max jumps" => next.max_jumps = value.max(0.0) as u32,
        "coyote time" => next.coyote_time = value,
        "jump buffer" => next.jump_buffer = value,
        "slide on steep" => next.slide_on_steep = value != 0.0,
        other => return Err(format!("a motor has no setting called \"{other}\"")),
    }
    if let Some((field, why)) = next.validate().into_iter().next() {
        return Err(format!("{field}: {why}"));
    }
    *spec = next;
    Ok(())
}

/// Properties `set` accepts, for dropdowns.
pub const PROPERTIES: [&str; 16] = [
    "enabled",
    "walk speed",
    "sprint speed",
    "crouch speed",
    "acceleration",
    "braking",
    "air acceleration",
    "air control",
    "turn speed",
    "gravity scale",
    "terminal speed",
    "jump height",
    "max jumps",
    "coyote time",
    "jump buffer",
    "slide on steep",
];

/// Whether `actor` has a motor that answers `field`, so a blend space input
/// by that name reads the motor rather than a variable.
pub fn has_reading(actor: &str, field: &str) -> bool {
    let field = field.trim().to_ascii_lowercase();
    READINGS.contains(&field.as_str()) && read_number(actor, "exists") > 0.5
}

/// Every name `read_number` answers.
pub const READINGS: [&str; 27] = [
    "grounded",
    "rising",
    "falling",
    "landed",
    "jumped",
    "left ground",
    "hit head",
    "changed stance",
    "crouching",
    "on wall",
    "wall normal x",
    "wall normal y",
    "speed",
    "desired speed",
    "vertical speed",
    "can jump",
    "jumps used",
    "jumps left",
    "slope",
    "ground normal x",
    "ground normal y",
    "ground normal z",
    "knockback",
    "walk speed",
    "jump height",
    "enabled",
    "exists",
];

/// A number from `actor`'s motor, by the name a reporter gives it.
pub fn read_number(actor: &str, field: &str) -> f64 {
    REGISTRY.with(|registry| {
        let registry = registry.borrow();
        let Some(t) = registry.motors.get(actor) else {
            return 0.0;
        };
        let up = |v: [f32; 3]| f64::from(length(v));
        let n = |b: bool| f64::from(b);
        match field.trim().to_ascii_lowercase().as_str() {
            "exists" => 1.0,
            "grounded" => n(t.state.grounded),
            "rising" => n(!t.state.grounded && t.state.vertical > 0.01),
            "falling" => n(!t.state.grounded && t.state.vertical < -0.01),
            "landed" => n(t.state.landed),
            "jumped" => n(t.state.last_events.contains(&MotorEvent::Jump)),
            "left ground" => n(t.state.last_events.contains(&MotorEvent::LeftGround)),
            "hit head" => n(t.state.last_events.contains(&MotorEvent::HeadHit)),
            "changed stance" => n(t.state.last_events.contains(&MotorEvent::StanceChanged)),
            "crouching" => n(t.state.crouching),
            "on wall" => n(t.state.wall.is_some()),
            "wall normal x" => f64::from(t.state.wall.map_or(0.0, |w| w[0])),
            "wall normal y" => f64::from(t.state.wall.map_or(0.0, |w| w[1])),
            "speed" => f64::from(t.state.speed),
            "desired speed" => f64::from(t.state.desired_speed),
            "vertical speed" => f64::from(t.state.vertical),
            "can jump" => n(t.state.can_jump(&t.spec)),
            "jumps used" => f64::from(t.state.jumps_used),
            "jumps left" => f64::from(t.spec.max_jumps.saturating_sub(t.state.jumps_used)),
            "slope" => f64::from(t.state.slope),
            "ground normal x" => f64::from(t.state.ground_normal[0]),
            "ground normal y" => f64::from(t.state.ground_normal[1]),
            "ground normal z" => f64::from(t.state.ground_normal[2]),
            "knockback" => up(t.state.external),
            "walk speed" => f64::from(t.spec.walk_speed),
            "jump height" => f64::from(t.spec.jump_height),
            "enabled" => n(t.spec.enabled),
            _ => 0.0,
        }
    })
}

/// Words from `actor`'s motor: the support it stands on, or why it could not.
pub fn read_text(actor: &str, field: &str) -> String {
    REGISTRY.with(|registry| {
        let registry = registry.borrow();
        let Some(t) = registry.motors.get(actor) else {
            return String::new();
        };
        match field.trim().to_ascii_lowercase().as_str() {
            "support" => t.state.support.clone().unwrap_or_default(),
            "owner" => format!("{:?}", t.spec.owner),
            "warning" => t.state.warning.clone().unwrap_or_default(),
            "state" => t.state.label().to_string(),
            _ => String::new(),
        }
    })
}

impl MotorState {
    fn can_jump(&self, spec: &CharacterMotorSpec) -> bool {
        spec.enabled
            && spec.jump_height > 0.0
            && (self.grounded || self.coyote > 0.0 || self.jumps_used < spec.max_jumps)
    }

    /// `grounded`, `jumping`, `falling` or `crouching`, for animation bindings.
    pub fn label(&self) -> &'static str {
        if self.crouching && self.grounded {
            "crouching"
        } else if self.grounded {
            "grounded"
        } else if self.jumping || self.vertical > 0.01 {
            "rising"
        } else {
            "falling"
        }
    }
}

/// Hands the motor of `actor` the player's intent for this tick; used by the
/// runtime for [`MotorOwner::Player`] motors. Held values replace the old
/// ones; a jump press latches until a tick consumes it.
pub fn submit_input(
    actor: &str,
    direction: [f32; 3],
    jump_pressed: bool,
    jump_held: bool,
    sprint: bool,
    crouch: bool,
) {
    REGISTRY.with(|registry| {
        if let Some(t) = registry.borrow_mut().motors.get_mut(actor) {
            t.intent.direction = direction;
            t.intent.jump_pressed |= jump_pressed;
            t.intent.jump_held = jump_held;
            t.intent.sprint = sprint;
            t.intent.crouch = crouch;
        }
    });
}

/// Says how tall the player's own body is, or that nothing does.
pub fn set_stature(actor: &str, stature: Option<Stature>) {
    REGISTRY.with(|registry| {
        if let Some(t) = registry.borrow_mut().motors.get_mut(actor) {
            t.stature = stature;
        }
    });
}

/// Neutralizes a player-owned motor at a mode boundary (e.g. Play -> Create)
/// without synthesizing a jump-release cut or leaving a latched jump press.
pub fn reset_input_boundary(actor: &str) {
    REGISTRY.with(|registry| {
        if let Some(t) = registry.borrow_mut().motors.get_mut(actor) {
            t.intent.direction = [0.0; 3];
            t.intent.jump_pressed = false;
            t.intent.jump_held = false;
            t.intent.sprint = false;
            t.intent.crouch = false;
            t.state.jumping = false;
        }
    });
}

/// What a drive did, for the runtime to apply to the actor.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Driven {
    /// Which way to face, radians about up, if the spec turns the actor.
    pub face: Option<f32>,
    pub turn_speed: f32,
    pub events: Vec<MotorEvent>,
}

/// Reshapes the capsule to a height that changes all the time, as a real
/// body's does: shorter at once, taller only where there is room. Says
/// whether it is that tall now.
fn fit(actor: &str, radius: f32, height: f32, slack: f32, up: [f32; 3], mode: Mode) -> bool {
    let height = height.max(radius * 2.0);
    let Some(now) = controller::spec_of(actor).map(|spec| spec.height) else {
        return true;
    };
    let grow = height - now;
    if grow.abs() < slack {
        return true;
    }
    let room = grow < 0.0
        || controller::probe_move(actor, scale(up, grow))
            .is_none_or(|got| dot(got, up) >= grow - 1e-3);
    room && controller::set_property(actor, ControllerProperty::Height, f64::from(height), mode)
        .is_ok()
}

type Support = (Option<String>, [f32; 3], f32);

fn legacy_snap(actor: &str, distance: f32, env: &MotorEnv, held: Support) -> Option<Support> {
    let up = env.up;
    let down = controller::move_call(actor, MoveMode::Move, scale(up, -distance));
    if !down.grounded || down.error.is_some() {
        return None;
    }
    let hit = down
        .hits
        .into_iter()
        .filter(|h| CollisionFlags::classify(h.normal, up, env.slope_limit) == Surface::Floor)
        .max_by(|a, b| dot(a.normal, up).total_cmp(&dot(b.normal, up)));
    Some(match hit {
        Some(hit) => (
            Some(hit.actor),
            hit.normal,
            dot(hit.normal, up).clamp(-1.0, 1.0).acos().to_degrees(),
        ),
        None if held.0.is_some() => held,
        None => (None, up, 0.0),
    })
}

/// Runs one fixed tick of `actor`'s motor through its controller. Needs the
/// controller service in scope. `yaw` and `carry` come from the world.
pub fn drive(
    actor: &str,
    yaw: f32,
    carry: [f32; 3],
    support_sample: Option<SupportSample>,
) -> Result<Driven, String> {
    drive_inner(actor, yaw, carry, support_sample, false, None)
}

/// A refused portal sweep spends neither a jump nor the support episode.
pub fn drive_continuous(
    actor: &str,
    yaw: f32,
    carry: [f32; 3],
    support_sample: Option<SupportSample>,
    takeoff: Option<[f32; 3]>,
) -> Result<Driven, String> {
    drive_inner(actor, yaw, carry, support_sample, true, takeoff)
}

fn drive_inner(
    actor: &str,
    yaw: f32,
    carry: [f32; 3],
    support_sample: Option<SupportSample>,
    continuous: bool,
    takeoff: Option<[f32; 3]>,
) -> Result<Driven, String> {
    let Some((mut gravity, dt, mode, _)) = controller::service_info() else {
        return Err("a motor only moves while the game is running".to_string());
    };
    match controller::field(actor) {
        None => {}
        Some(Field::Unknown) => return Err(controller::NO_FIELD.to_string()),
        Some(Field::Pull(pull)) => {
            gravity = pull;
            stand(actor, pull, dt);
        }
    }
    let Some(controller_spec) = controller::spec_of(actor) else {
        return Err("a CharacterMotor needs a CharacterController on the same actor".to_string());
    };
    let exterior = continuous.then(|| controller::exterior_up(actor)).flatten();
    let axis = controller_spec.up_unit(mode);
    let up = exterior.unwrap_or(axis);
    // Take the motor out so the controller calls below can borrow the registry.
    let Some(mut t) = REGISTRY.with(|registry| registry.borrow_mut().motors.remove(actor)) else {
        return Err("this actor has no CharacterMotor".to_string());
    };
    let checkpoint = continuous.then(|| (t.clone(), controller::checkpoint(actor)));
    let mut refused = None;
    let walk = t.walk.take();
    let outcome = (|| {
        if !t.spec.enabled || !controller_spec.enabled {
            t.intent.jump_pressed = false;
            return Driven::default();
        }
        let standing = *t.standing_height.get_or_insert(controller_spec.height);
        // Headroom for standing: a sweep up by the height the stance gives back.
        let headroom = if t.state.crouching {
            let extra = (standing - controller_spec.height).max(0.0);
            controller::probe_move(actor, scale(axis, extra))
                .map_or(exterior.is_none(), |got| dot(got, axis) >= extra - 1e-3)
        } else {
            true
        };
        let mut env = MotorEnv {
            mode,
            up,
            gravity,
            dt,
            yaw: if walk.is_some() { 0.0 } else { yaw },
            carry,
            support_sample,
            headroom,
            slope_limit: controller_spec.slope_limit,
        };
        let mut intent = t.intent;
        if let Some(tilt) = t.tilt
            && walk.is_none()
            && t.spec.space != MoveSpace::World
        {
            let basis = tilt * glam::Quat::from_rotation_y(yaw);
            intent.direction = (basis * glam::Vec3::from(intent.direction)).to_array();
            env.yaw = 0.;
        }
        if let Some(velocity) = walk {
            let top = if t.state.crouching {
                t.spec.crouch_speed
            } else if intent.sprint {
                t.spec.sprint_speed
            } else {
                t.spec.walk_speed
            };
            let wanted = length(velocity);
            intent.direction = scale(velocity, 1.0 / top.max(wanted).max(1e-6));
        }
        // Pressing crouch while ducked is still the button's crouch.
        let pressed = intent.crouch;
        intent.crouch |= t.stature.is_some_and(|s| s.crouched);
        t.intent.jump_pressed = false;
        let before_vertical = dot(t.state.velocity, up);
        let cutting = t.state.jumping && !intent.jump_held;
        let mut plan = t.state.plan_from(&t.spec, &intent, &env, takeoff);
        if let Some(tilt) = t.tilt
            && t.spec.turn_speed > 0.
        {
            let v = tilt.inverse() * glam::Vec3::from(t.state.velocity);
            t.state.face = (v.x * v.x + v.z * v.z > 0.01).then(|| (-v.x).atan2(-v.z));
        }
        if let Some(height) = plan.height {
            let target = if height <= 0.0 {
                standing
            } else {
                height.min(standing)
            };
            let _ = controller::set_property(
                actor,
                ControllerProperty::Height,
                f64::from(target),
                mode,
            );
        }
        if t.stature.is_some() || t.fitted {
            let stance = if t.state.crouching && pressed && t.spec.crouch_height > 0.0 {
                t.spec.crouch_height.min(standing)
            } else {
                standing
            };
            let body = t.stature.map_or(stance, |s| s.height.min(stance));
            // Following every tremor would remake the capsule every tick.
            let slack = if t.stature.is_some() { 0.03 } else { 1e-4 };
            let fits = fit(actor, controller_spec.radius, body, slack, axis, mode);
            t.fitted = t.stature.is_some() || !fits;
        }
        let mut events = std::mem::take(&mut plan.events);
        let held_support = (
            t.state.support.clone(),
            t.state.ground_normal,
            t.state.slope,
        );
        let lift = if plan.displacement == carry {
            lift_for(&t.state, carry, up)
        } else {
            None
        };
        let carrier = if t.state.grounded {
            support_sample.map_or([0.; 3], |s| s.velocity)
        } else {
            t.state.carrier
        };
        let flight = exterior.and_then(|_| {
            if plan.height.is_some()
                || t.fitted
                || t.stature.is_some()
                || t.state.grounded && !t.state.support_continuous
            {
                return None;
            }
            // Spend control and drag once. The cast integrates gravity over the
            // actual free intervals, starting with the launch or pre-fall speed.
            let mut initial = t.state.velocity;
            if !t.state.grounded && !events.contains(&MotorEvent::Jump) {
                let vertical = if cutting && t.state.vertical > 0. {
                    before_vertical * t.spec.jump_cut
                } else {
                    before_vertical
                };
                initial = add(initial, scale(up, vertical - dot(initial, up)));
            }
            let velocity = add(add(initial, t.state.external), carrier);
            let acceleration = scale(gravity, t.spec.gravity_scale);
            if dot(add(velocity, scale(acceleration, dt)), up) < -t.spec.terminal_fall_speed {
                return None;
            }
            Some(controller::Flight {
                velocity,
                gravity: acceleration,
                support_normal: t.state.grounded.then_some(t.state.ground_normal),
            })
        });
        let result = controller::sweep(actor, MoveMode::Move, plan.displacement, lift, flight);
        if result.error.is_none() {
            if result.flight_up.is_some() {
                t.state.velocity = sub(sub(result.velocity, carrier), t.state.external);
                t.state.vertical = dot(t.state.velocity, up);
            }
            let (more, snap) = t.state.settle(&t.spec, &result, &env, dt);
            events.extend(more);
            // Rapier can report grounded inside the skin without naming the floor.
            // Find it before the next tick rebases the rider's departure velocity,
            // and after every step: it may have walked off a deck onto a landing.
            if t.state.grounded
                && (t.state.support.is_none() || plan.displacement != carry)
                && !result.flags.below
                && let Some(probe) =
                    controller::probe(actor, scale(up, -2. * controller_spec.skin_width))
                && let Some(floor) = probe
                    .hits
                    .iter()
                    .filter(|h| {
                        CollisionFlags::classify(h.normal, up, controller_spec.slope_limit)
                            == Surface::Floor
                    })
                    .max_by(|a, b| dot(a.normal, up).total_cmp(&dot(b.normal, up)))
            {
                t.state.support = (!floor.actor.is_empty()).then(|| floor.actor.clone());
                t.state.ground_normal = floor.normal;
                t.state.slope = dot(floor.normal, up).clamp(-1., 1.).acos().to_degrees();
            }
            if let Some(distance) = snap.filter(|_| result.flight_up.is_none()) {
                use controller::GroundSnap;
                let floor = match controller::ground_snap(actor, &result, distance) {
                    GroundSnap::Floor { actor, normal, .. } => {
                        t.state.vertical = t.state.vertical.max(0.0);
                        Some((
                            actor,
                            normal,
                            dot(normal, up).clamp(-1.0, 1.0).acos().to_degrees(),
                        ))
                    }
                    GroundSnap::Unavailable | GroundSnap::NoFloor => None,
                    GroundSnap::Legacy => legacy_snap(actor, distance, &env, held_support),
                };
                if let Some((support, normal, slope)) = floor {
                    t.state.grounded = true;
                    t.state.jumps_used = 0;
                    t.state.carrier = [0.0; 3];
                    t.state.support_episode = 0;
                    t.state.support_tick = None;
                    t.state.support_continuous = false;
                    // The snap was not a fall: the leave-ground event is retracted.
                    events.retain(|e| *e != MotorEvent::LeftGround);
                    let into = dot(t.state.velocity, up);
                    if into < 0.0 {
                        t.state.velocity = sub(t.state.velocity, scale(up, into));
                    }
                    t.state.support = support;
                    t.state.slope = slope;
                    t.state.ground_normal = normal;
                }
            }
        } else if let Some((before, Some(controller))) = checkpoint {
            t = before;
            controller::restore(actor, controller);
            refused = result.error.clone();
            t.state.warning = result.error;
            events.clear();
        } else {
            t.state.warning = result.error.clone();
        }
        t.state.last_events = events.clone();
        Driven {
            face: t.state.face,
            turn_speed: t.spec.turn_speed,
            events,
        }
    })();
    REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        for event in &outcome.events {
            registry.outbox.push((actor.to_string(), *event));
        }
        registry.motors.insert(actor.to_string(), t);
    });
    match refused {
        Some(reason) => Err(reason),
        None => Ok(outcome),
    }
}

/// The layout [`MotorState::encode`] writes, first byte of every encoding.
const STATE_FORMAT: u8 = 2;
/// The longest support id an encoding carries.
const MAX_SUPPORT: usize = 512;

impl MotorState {
    /// The state as bytes, for a server to hand a client that predicts this
    /// motor. The warning and last tick's events stay behind: they are for
    /// reporters, and a replay makes its own.
    pub fn encode(&self, standing_height: Option<f32>, out: &mut Vec<u8>) {
        let mut flags = 0u16;
        for (bit, on) in [
            self.grounded,
            self.jumping,
            self.crouching,
            self.landed,
            self.support.is_some(),
            self.steep.is_some(),
            self.wall.is_some(),
            self.face.is_some(),
            standing_height.is_some(),
            self.support_tick.is_some(),
            self.support_continuous,
        ]
        .into_iter()
        .enumerate()
        {
            if on {
                flags |= 1 << bit;
            }
        }
        out.push(STATE_FORMAT);
        out.extend(flags.to_le_bytes());
        let mut floats = |values: &[f32]| {
            for v in values {
                out.extend(v.to_le_bytes());
            }
        };
        floats(&self.velocity);
        floats(&self.carrier);
        floats(&[self.vertical]);
        floats(&self.external);
        floats(&[self.coyote, self.buffer]);
        floats(&[self.speed, self.desired_speed, self.slope]);
        floats(&self.ground_normal);
        floats(&[self.fall_speed]);
        for v in [self.steep, self.wall].into_iter().flatten() {
            floats(&v);
        }
        floats(
            &self
                .face
                .into_iter()
                .chain(standing_height)
                .collect::<Vec<_>>(),
        );
        out.extend(self.jumps_used.to_le_bytes());
        out.extend(self.support_episode.to_le_bytes());
        if let Some(tick) = self.support_tick {
            out.extend(tick.to_le_bytes());
        }
        if let Some(support) = &self.support {
            let id = &support.as_bytes()[..support.len().min(MAX_SUPPORT)];
            out.extend((id.len() as u16).to_le_bytes());
            out.extend(id);
        }
    }

    /// Reads [`MotorState::encode`]'s bytes back, with the standing height,
    /// refusing anything short, long, unknown or not finite.
    pub fn decode(bytes: &[u8]) -> Result<(Self, Option<f32>), String> {
        let mut r = bytes;
        let mut take = |n: usize| -> Result<&[u8], String> {
            if r.len() < n {
                return Err("a motor state ends early".to_string());
            }
            let (head, rest) = r.split_at(n);
            r = rest;
            Ok(head)
        };
        if take(1)?[0] != STATE_FORMAT {
            return Err("a motor state in a layout this build can't read".to_string());
        }
        let flags = u16::from_le_bytes(take(2)?.try_into().expect("two bytes"));
        if flags >> 11 != 0 {
            return Err("a motor state with unknown flags".to_string());
        }
        let on = |bit: u16| flags & (1 << bit) != 0;
        let mut float = || -> Result<f32, String> {
            let v = f32::from_le_bytes(take(4)?.try_into().expect("four bytes"));
            if v.is_finite() {
                Ok(v)
            } else {
                Err("a motor state with a number that isn't finite".to_string())
            }
        };
        let mut s = MotorState {
            grounded: on(0),
            jumping: on(1),
            crouching: on(2),
            landed: on(3),
            ..MotorState::default()
        };
        s.velocity = [float()?, float()?, float()?];
        s.carrier = [float()?, float()?, float()?];
        s.vertical = float()?;
        s.external = [float()?, float()?, float()?];
        s.coyote = float()?;
        s.buffer = float()?;
        s.speed = float()?;
        s.desired_speed = float()?;
        s.slope = float()?;
        s.ground_normal = [float()?, float()?, float()?];
        s.fall_speed = float()?;
        if on(5) {
            s.steep = Some([float()?, float()?, float()?]);
        }
        if on(6) {
            s.wall = Some([float()?, float()?, float()?]);
        }
        if on(7) {
            s.face = Some(float()?);
        }
        let standing = if on(8) { Some(float()?) } else { None };
        s.jumps_used = u32::from_le_bytes(take(4)?.try_into().expect("four bytes"));
        s.support_episode = u64::from_le_bytes(take(8)?.try_into().expect("eight bytes"));
        if on(9) {
            s.support_tick = Some(u64::from_le_bytes(
                take(8)?.try_into().expect("eight bytes"),
            ));
        }
        s.support_continuous = on(10);
        if on(4) {
            let n = u16::from_le_bytes(take(2)?.try_into().expect("two bytes")) as usize;
            if n > MAX_SUPPORT {
                return Err("a motor state with an overlong support".to_string());
            }
            let id = std::str::from_utf8(take(n)?)
                .map_err(|_| "a motor state with a support that isn't text".to_string())?;
            s.support = Some(id.to_string());
        }
        if !r.is_empty() {
            return Err("a motor state runs past its end".to_string());
        }
        Ok((s, standing))
    }
}

/// Starts the state of a motor that stands another way than the scene does.
/// No layout has this number.
const LEANS: u8 = 0xff;

/// `actor`'s motor state as [`MotorState::encode`] writes it.
pub fn save_state(actor: &str) -> Option<Vec<u8>> {
    REGISTRY.with(|registry| {
        let registry = registry.borrow();
        let t = registry.motors.get(actor)?;
        // Which way it stands comes first, where it isn't the scene's own
        // way: a replay starts from the same one.
        let mut out = Vec::new();
        if let Some(tilt) = t.tilt {
            out.push(LEANS);
            for v in tilt.to_array() {
                out.extend(v.to_le_bytes());
            }
        }
        t.state.encode(t.standing_height, &mut out);
        Some(out)
    })
}

/// Puts `actor`'s motor back as `bytes` say, for a client to replay its
/// own input from what the server last applied. Drops a latched intent.
pub fn restore_state(actor: &str, bytes: &[u8], mode: Mode) -> Result<(), String> {
    let (tilt, bytes) = match bytes.split_first() {
        Some((&LEANS, rest)) if rest.len() >= 16 => {
            let (turn, rest) = rest.split_at(16);
            let turn = glam::Quat::from_array(std::array::from_fn(|k| {
                f32::from_le_bytes(turn[k * 4..][..4].try_into().expect("four bytes"))
            }));
            if !turn.is_normalized() {
                return Err("a motor state whose tilt is no turn".to_string());
            }
            (Some(turn), rest)
        }
        _ => (None, bytes),
    };
    let (state, standing) = MotorState::decode(bytes)?;
    REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        let Some(t) = registry.motors.get_mut(actor) else {
            return Err("this actor has no CharacterMotor".to_string());
        };
        // The first replayed sweep needs the acknowledged stance, including headroom.
        if t.state.crouching != state.crouching
            && let Some(height) = standing
        {
            let height = if state.crouching {
                t.spec.crouch_height.min(height)
            } else {
                height
            };
            controller::set_property(actor, ControllerProperty::Height, f64::from(height), mode)?;
        }
        if let Some(turn) = tilt {
            t.tilt = tilt;
            controller::set_up(actor, (turn * glam::Vec3::Y).to_array());
        }
        t.state = state;
        t.standing_height = standing;
        t.intent = MovementIntent::default();
        Ok(())
    })
}

/// `actor`'s motor state, for a client to compare a replay with.
pub fn state_of(actor: &str) -> Option<MotorState> {
    REGISTRY.with(|registry| registry.borrow().motors.get(actor).map(|t| t.state.clone()))
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    fn env() -> MotorEnv {
        MotorEnv {
            mode: Mode::ThreeD,
            up: [0.0, 1.0, 0.0],
            gravity: [0.0, -10.0, 0.0],
            dt: 0.1,
            yaw: 0.0,
            carry: [0.0; 3],
            support_sample: None,
            headroom: true,
            slope_limit: 45.0,
        }
    }

    fn spec() -> CharacterMotorSpec {
        let mut spec = CharacterMotorSpec::default();
        spec.ground_acceleration = 100.0;
        spec.ground_braking = 100.0;
        spec
    }

    fn standing() -> MotorState {
        MotorState {
            grounded: true,
            ..MotorState::default()
        }
    }

    fn run_right() -> MovementIntent {
        MovementIntent {
            direction: [1.0, 0.0, 0.0],
            ..MovementIntent::default()
        }
    }

    const DT: f32 = 1.0 / 60.0;

    /// A ball to walk on with nothing else in the world.
    struct Ball {
        at: std::cell::Cell<[f32; 3]>,
        radius: f32,
        field: std::cell::Cell<Option<Field>>,
    }

    impl Ball {
        fn up(&self) -> glam::Vec3 {
            glam::Vec3::from(self.at.get()).normalize()
        }
    }

    impl controller::ControllerService for Ball {
        fn step(&self, r: &controller::StepRequest) -> Result<controller::StepOutcome, String> {
            let from = glam::Vec3::from(self.at.get());
            let to = from + glam::Vec3::from(r.displacement);
            let floor = to.length() <= self.radius;
            let end = if floor {
                to.normalize() * self.radius
            } else {
                to
            };
            Ok(controller::StepOutcome {
                effective: (end - from).to_array(),
                grounded: floor,
                hits: floor
                    .then(|| controller::RawHit {
                        actor: "planet".into(),
                        body: None,
                        collider: super::super::ids::ColliderId::from("planet#body"),
                        point: end.to_array(),
                        normal: to.normalize().to_array(),
                        applied: [0.0; 3],
                    })
                    .into_iter()
                    .collect(),
                ..controller::StepOutcome::default()
            })
        }
        fn gravity(&self) -> [f32; 3] {
            [0.0, -9.81, 0.0]
        }
        fn field(&self, _: &str) -> Option<Field> {
            Some(
                self.field
                    .get()
                    .unwrap_or(Field::Pull((self.up() * -9.81).to_array())),
            )
        }
        fn timestep(&self) -> f32 {
            DT
        }
        fn mode(&self) -> Mode {
            Mode::ThreeD
        }
    }

    fn on_ball(at: glam::Vec3, yaw: f32, mut f: impl FnMut(&Ball, &mut dyn FnMut())) {
        controller::reset();
        reset();
        let ball = Ball {
            at: std::cell::Cell::new(at.to_array()),
            radius: 50.0,
            field: std::cell::Cell::new(None),
        };
        let body = controller::CharacterControllerSpec::for_mode(Mode::ThreeD);
        controller::register("walker", body);
        register("walker", spec());
        let facing = glam::Quat::from_rotation_y(yaw);
        place_on("walker", facing.to_array(), (ball.up() * -9.81).to_array());
        let tick = std::cell::Cell::new(0);
        let mut step = || {
            tick.set(tick.get() + 1);
            controller::with_service(&ball, tick.get(), || {
                let _ = drive("walker", yaw, [0.0; 3], None);
            });
            let by = controller::take_pending_of("walker");
            ball.at.set(add(ball.at.get(), by));
        };
        f(&ball, &mut step);
        controller::reset();
        reset();
    }

    #[test]
    fn walking_over_a_pole_and_round_the_ball_keeps_the_heading() {
        // Start a little past the equator, over the south pole, back round.
        for start in [
            glam::Vec3::X,
            glam::Vec3::new(0.3, -1.0, 0.1),
            glam::Vec3::Y,
        ] {
            on_ball(start.normalize() * 50.0, 0.4, |ball, step| {
                run_op("walker", "intent", [0.0, 0.0, -1.0]).unwrap();
                step();
                let basis = || glam::Quat::from_array(tilt_of("walker").unwrap());
                let ahead = || basis() * glam::Quat::from_rotation_y(0.4) * glam::Vec3::NEG_Z;
                let side = ball.up().cross(ahead()).normalize();
                let mut last = ahead();
                let speed = spec().walk_speed;
                let round = (std::f32::consts::TAU * 50.0 / speed / DT) as usize;
                for k in 0..round {
                    run_op("walker", "intent", [0.0, 0.0, -1.0]).unwrap();
                    step();
                    let state = state_of("walker").unwrap();
                    assert!(state.grounded, "{k}");
                    assert!((basis() * glam::Vec3::Y).dot(ball.up()) > 0.999_99);
                    assert!(ahead().dot(last) > 0.999, "{k}");
                    last = ahead();
                    // Straight on is a great circle: never off to one side.
                    assert!(ball.up().dot(side).abs() < 0.01, "{k}");
                }
                assert!(glam::Vec3::from(ball.at.get()).distance(start.normalize() * 50.0) < 2.5);
            });
        }
    }

    #[test]
    fn a_jump_near_a_pole_comes_down_where_it_should() {
        on_ball(glam::Vec3::new(0.01, -50.0, 0.0), 0.0, |ball, step| {
            for _ in 0..5 {
                step();
            }
            let from = glam::Vec3::from(ball.at.get());
            run_op("walker", "jump", [0.0; 3]).unwrap();
            run_op("walker", "jump hold", [0.0; 3]).unwrap();
            let mut top = 0f32;
            for _ in 0..200 {
                step();
                top = top.max(glam::Vec3::from(ball.at.get()).length() - 50.0);
            }
            assert!((top - spec().jump_height).abs() < 0.15, "{top}");
            assert!(state_of("walker").unwrap().grounded);
            assert!(glam::Vec3::from(ball.at.get()).distance(from) < 0.01);
        });
    }

    #[test]
    fn no_pull_floats_on_and_an_unknown_one_holds_still() {
        on_ball(glam::Vec3::new(0.0, 60.0, 0.0), 0.0, |ball, step| {
            REGISTRY.with(|r| {
                let mut r = r.borrow_mut();
                let t = r.motors.get_mut("walker").unwrap();
                t.spec.air_control = 0.0;
                t.state.velocity = [3.0, 4.0, 0.0];
            });
            ball.field.set(Some(Field::Pull([0.0; 3])));
            for _ in 0..60 {
                step();
            }
            let at = glam::Vec3::from(ball.at.get());
            let went = glam::Vec3::new(3.0, 64.0, 0.0);
            assert!(at.distance(went) < 0.05, "{at}");
            // Nobody knows: nothing moves, and nothing is forgotten.
            let before = state_of("walker").unwrap();
            ball.field.set(Some(Field::Unknown));
            step();
            assert_eq!(glam::Vec3::from(ball.at.get()), at);
            assert_eq!(state_of("walker").unwrap(), before);
            ball.field.set(Some(Field::Pull([0.0; 3])));
            step();
            let on = glam::Vec3::from(ball.at.get()) - at;
            assert!(on.distance(glam::Vec3::new(3.0, 4.0, 0.0) * DT) < 1e-4);
        });
    }

    #[test]
    fn up_changing_at_once_turns_the_body_and_not_its_way() {
        on_ball(glam::Vec3::new(0.0, 60.0, 0.0), 0.0, |ball, step| {
            REGISTRY.with(|r| {
                let mut r = r.borrow_mut();
                let t = r.motors.get_mut("walker").unwrap();
                t.spec.air_control = 0.0;
                t.state.velocity = [5.0, 0.0, 0.0];
            });
            // Another planet takes over from the other side, hardly pulling.
            ball.field.set(Some(Field::Pull([0.0, 1e-3, 0.0])));
            let mut last = glam::Quat::from_array(tilt_of("walker").unwrap());
            for _ in 0..90 {
                step();
                let now = glam::Quat::from_array(tilt_of("walker").unwrap());
                assert!(now.angle_between(last) <= RIGHTING.to_radians() * DT + 1e-3);
                last = now;
                let v = glam::Vec3::from(state_of("walker").unwrap().velocity);
                assert!(v.distance(glam::Vec3::new(5.0, 0.0, 0.0)) < 0.05, "{v}");
            }
            assert!((last * glam::Vec3::Y).y < -0.999);
        });
    }

    #[test]
    fn a_restored_motor_stands_the_way_it_stood() {
        on_ball(glam::Vec3::new(30.0, -40.0, 0.0), 1.0, |_, step| {
            step();
            let bytes = save_state("walker").unwrap();
            let tilt = tilt_of("walker").unwrap();
            for _ in 0..50 {
                run_op("walker", "intent", [0.0, 0.0, -1.0]).unwrap();
                step();
            }
            assert_ne!(tilt_of("walker").unwrap(), tilt);
            restore_state("walker", &bytes, Mode::ThreeD).unwrap();
            assert_eq!(tilt_of("walker").unwrap(), tilt);
            let up = controller::spec_of("walker").unwrap().up;
            assert!(glam::Vec3::from(up).distance(glam::Vec3::new(0.6, -0.8, 0.0)) < 1e-3);
            assert!(restore_state("walker", &bytes[1..], Mode::ThreeD).is_err());
        });
    }

    #[test]
    fn jump_speed_reaches_the_asked_height() {
        let mut s = spec();
        s.jump_height = 1.25;
        let v = s.jump_speed(10.0).unwrap();
        assert!((v * v / 20.0 - 1.25).abs() < 1e-5);
        assert_eq!(s.jump_speed(0.0), None, "zero gravity is explicit");
        s.gravity_scale = 0.0;
        assert_eq!(s.jump_speed(10.0), None);
    }

    #[test]
    fn walking_speeds_up_and_stops_at_the_walk_speed() {
        let s = spec();
        let mut m = standing();
        m.plan(&s, &run_right(), &env());
        assert!(
            (m.velocity[0] - 5.0).abs() < 1e-5,
            "100 a second squared over 0.1 s is capped at the speed"
        );
        let mut slow = spec();
        slow.ground_acceleration = 10.0;
        let mut m = standing();
        m.plan(&slow, &run_right(), &env());
        assert!((m.velocity[0] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn sprint_and_crouch_pick_their_speeds() {
        let s = spec();
        let mut m = standing();
        m.plan(
            &s,
            &MovementIntent {
                sprint: true,
                ..run_right()
            },
            &env(),
        );
        assert!((m.velocity[0] - 8.0).abs() < 1e-5);
        let mut m = standing();
        let plan = m.plan(
            &s,
            &MovementIntent {
                crouch: true,
                ..run_right()
            },
            &env(),
        );
        assert!((m.velocity[0] - 2.5).abs() < 1e-5);
        assert_eq!(plan.height, Some(1.0));
        assert_eq!(plan.events, vec![MotorEvent::StanceChanged]);
    }

    #[test]
    fn a_diagonal_is_not_faster() {
        let s = spec();
        let mut m = standing();
        m.plan(
            &s,
            &MovementIntent {
                direction: [1.0, 0.0, 1.0],
                ..MovementIntent::default()
            },
            &env(),
        );
        let speed = (m.velocity[0].powi(2) + m.velocity[2].powi(2)).sqrt();
        assert!((speed - 5.0).abs() < 1e-4, "{speed}");
    }

    #[test]
    fn analog_input_scales_the_speed() {
        let s = spec();
        let mut m = standing();
        m.plan(
            &s,
            &MovementIntent {
                direction: [0.5, 0.0, 0.0],
                ..MovementIntent::default()
            },
            &env(),
        );
        assert!((m.velocity[0] - 2.5).abs() < 1e-5);
        assert_eq!(m.desired_speed, 2.5);
    }

    #[test]
    fn the_camera_turns_the_intent() {
        let s = spec();
        let mut e = env();
        e.yaw = std::f32::consts::FRAC_PI_2;
        let mut m = standing();
        // Forward is -z: with the camera turned a quarter, it becomes -x.
        m.plan(
            &s,
            &MovementIntent {
                direction: [0.0, 0.0, -1.0],
                ..MovementIntent::default()
            },
            &e,
        );
        assert!((m.velocity[0] + 5.0).abs() < 1e-4, "{:?}", m.velocity);
        assert!(m.velocity[2].abs() < 1e-4);
    }

    #[test]
    fn world_space_ignores_the_camera() {
        let mut s = spec();
        s.space = MoveSpace::World;
        let mut e = env();
        e.yaw = 1.0;
        let mut m = standing();
        m.plan(&s, &run_right(), &e);
        assert!((m.velocity[0] - 5.0).abs() < 1e-5);
    }

    #[test]
    fn a_jump_leaves_at_the_jump_speed_and_events() {
        let s = spec();
        let mut m = standing();
        let plan = m.plan(
            &s,
            &MovementIntent {
                jump_pressed: true,
                jump_held: true,
                ..MovementIntent::default()
            },
            &env(),
        );
        let expected = (2.0f32 * 10.0 * s.jump_height).sqrt();
        assert!((m.velocity[1] - expected).abs() < 1e-4);
        assert!(plan.events.contains(&MotorEvent::Jump));
        assert!(!m.grounded);
        assert_eq!(m.jumps_used, 1);
    }

    #[test]
    fn releasing_jump_cuts_the_rise_once() {
        let s = spec();
        let mut m = standing();
        m.plan(
            &s,
            &MovementIntent {
                jump_pressed: true,
                jump_held: true,
                ..MovementIntent::default()
            },
            &env(),
        );
        let before = m.velocity[1];
        m.plan(&s, &MovementIntent::default(), &env());
        let after = m.velocity[1];
        assert!(after < before * 0.6 && after > 0.0, "{before} {after}");
        assert!(!m.jumping);
    }

    #[test]
    fn holding_jump_rises_the_whole_way() {
        let s = spec();
        let mut m = standing();
        let held = MovementIntent {
            jump_pressed: true,
            jump_held: true,
            ..MovementIntent::default()
        };
        m.plan(&s, &held, &env());
        let first = m.velocity[1];
        m.plan(
            &s,
            &MovementIntent {
                jump_held: true,
                ..MovementIntent::default()
            },
            &env(),
        );
        assert!((m.velocity[1] - (first - 10.0 * 0.1)).abs() < 1e-4);
    }

    #[test]
    fn coyote_time_allows_a_late_jump() {
        let mut s = spec();
        s.coyote_time = 0.25;
        let mut m = standing();
        // Walk off: not grounded, coyote still running.
        m.plan(&s, &MovementIntent::default(), &env());
        m.grounded = false;
        let plan = m.plan(
            &s,
            &MovementIntent {
                jump_pressed: true,
                jump_held: true,
                ..MovementIntent::default()
            },
            &env(),
        );
        assert!(
            plan.events.contains(&MotorEvent::Jump),
            "a jump inside the coyote window works"
        );
        // Past the window it does not.
        let mut late = standing();
        late.plan(&s, &MovementIntent::default(), &env());
        late.grounded = false;
        for _ in 0..3 {
            late.plan(&s, &MovementIntent::default(), &env());
        }
        let plan = late.plan(
            &s,
            &MovementIntent {
                jump_pressed: true,
                ..MovementIntent::default()
            },
            &env(),
        );
        assert!(!plan.events.contains(&MotorEvent::Jump));
    }

    #[test]
    fn a_buffered_press_jumps_on_landing() {
        let mut s = spec();
        s.jump_buffer = 0.25;
        let mut m = MotorState {
            jumps_used: 1,
            ..MotorState::default()
        };
        m.plan(
            &s,
            &MovementIntent {
                jump_pressed: true,
                ..MovementIntent::default()
            },
            &env(),
        );
        assert!(m.buffer > 0.0);
        m.grounded = true;
        let plan = m.plan(&s, &MovementIntent::default(), &env());
        assert!(
            plan.events.contains(&MotorEvent::Jump),
            "the press waited for the floor"
        );
    }

    #[test]
    fn a_double_jump_needs_the_extra_jump() {
        let mut s = spec();
        s.coyote_time = 0.0;
        let press = MovementIntent {
            jump_pressed: true,
            jump_held: true,
            ..MovementIntent::default()
        };
        let mut m = standing();
        m.plan(&s, &press, &env());
        let plan = m.plan(&s, &press, &env());
        assert!(!plan.events.contains(&MotorEvent::Jump), "one jump only");
        s.max_jumps = 2;
        let mut m = standing();
        m.plan(&s, &press, &env());
        let plan = m.plan(&s, &press, &env());
        assert!(plan.events.contains(&MotorEvent::Jump));
        assert_eq!(m.jumps_used, 2);
        let plan = m.plan(&s, &press, &env());
        assert!(!plan.events.contains(&MotorEvent::Jump));
    }

    #[test]
    fn no_gravity_refuses_a_jump_and_says_why() {
        let s = spec();
        let mut e = env();
        e.gravity = [0.0; 3];
        let mut m = standing();
        let plan = m.plan(
            &s,
            &MovementIntent {
                jump_pressed: true,
                ..MovementIntent::default()
            },
            &e,
        );
        assert!(!plan.events.contains(&MotorEvent::Jump));
        assert!(m.warning.as_deref().unwrap().contains("gravity"));
    }

    #[test]
    fn falling_is_capped_at_the_terminal_speed() {
        let mut s = spec();
        s.terminal_fall_speed = 12.0;
        let mut m = MotorState::default();
        for _ in 0..50 {
            m.plan(&s, &MovementIntent::default(), &env());
        }
        assert_eq!(m.velocity[1], -12.0);
    }

    #[test]
    fn the_air_keeps_its_momentum_and_steers_by_air_control() {
        let mut s = spec();
        s.air_control = 0.5;
        s.air_acceleration = 10.0;
        let mut m = MotorState::default();
        m.velocity = [4.0, 0.0, 0.0];
        m.plan(&s, &MovementIntent::default(), &env());
        assert_eq!(m.velocity[0], 4.0, "nothing brakes the air");
        m.plan(
            &s,
            &MovementIntent {
                direction: [-1.0, 0.0, 0.0],
                ..MovementIntent::default()
            },
            &env(),
        );
        assert!(
            (m.velocity[0] - 3.5).abs() < 1e-5,
            "half the 10 a second squared over 0.1 s"
        );
    }

    #[test]
    fn standing_needs_headroom() {
        let s = spec();
        let mut m = standing();
        m.crouching = true;
        let mut low = env();
        low.headroom = false;
        let plan = m.plan(&s, &MovementIntent::default(), &low);
        assert!(m.crouching, "still crouched under a low ceiling");
        assert_eq!(plan.height, None);
        let plan = m.plan(&s, &MovementIntent::default(), &env());
        assert!(!m.crouching);
        assert_eq!(
            plan.height,
            Some(0.0),
            "zero means back to the standing height"
        );
    }

    #[test]
    fn a_floor_hit_lands_and_resets_jumps() {
        let s = spec();
        let mut m = MotorState::default();
        m.velocity = [0.0, -8.0, 0.0];
        m.jumps_used = 1;
        let result = MoveResult {
            grounded: true,
            flags: CollisionFlags {
                below: true,
                ..Default::default()
            },
            hits: vec![hit([0.0, 1.0, 0.0])],
            effective: [0.0, -0.8, 0.0],
            ..MoveResult::default()
        };
        let (events, snap) = m.settle(&s, &result, &env(), 0.1);
        assert_eq!(events, vec![MotorEvent::Land]);
        assert_eq!(snap, None);
        assert!(m.grounded && m.landed);
        assert_eq!(m.velocity[1], 0.0);
        assert_eq!(m.jumps_used, 0);
        assert_eq!(m.fall_speed, 8.0);
        assert_eq!(m.support.as_deref(), Some("floor"));
    }

    #[test]
    fn an_anonymous_floor_checks_for_support_on_the_next_tick() {
        let mut m = MotorState::default();
        let mut floor = hit([0.0, 1.0, 0.0]);
        floor.actor.clear();
        m.settle(
            &spec(),
            &MoveResult {
                grounded: true,
                hits: vec![floor],
                ..Default::default()
            },
            &env(),
            0.1,
        );
        assert!(m.grounded);
        assert_eq!(m.support, None);
        let step = m.plan(&spec(), &MovementIntent::default(), &env());
        assert!((step.displacement[1] + 0.1).abs() < 1e-5);
    }

    fn hit(normal: [f32; 3]) -> controller::ControllerHit {
        controller::ControllerHit {
            actor: "floor".into(),
            body: None,
            collider: "floor".into(),
            point: [0.0; 3],
            normal,
            direction: [0.0; 3],
            move_length: 1.0,
            applied: [0.0; 3],
            tick: 0,
        }
    }

    #[test]
    fn a_ceiling_cancels_the_rise_and_reports_it() {
        let s = spec();
        let mut m = MotorState::default();
        m.velocity = [0.0, 5.0, 0.0];
        let result = MoveResult {
            flags: CollisionFlags {
                above: true,
                ..Default::default()
            },
            hits: vec![hit([0.0, -1.0, 0.0])],
            ..MoveResult::default()
        };
        let (events, _) = m.settle(&s, &result, &env(), 0.1);
        assert!(events.contains(&MotorEvent::HeadHit));
        assert_eq!(m.velocity[1], 0.0);
    }

    #[test]
    fn a_wall_cancels_only_the_blocked_velocity() {
        let s = spec();
        let mut m = MotorState::default();
        m.velocity = [3.0, 0.0, 2.0];
        let result = MoveResult {
            flags: CollisionFlags {
                sides: true,
                ..Default::default()
            },
            hits: vec![hit([-1.0, 0.0, 0.0])],
            ..MoveResult::default()
        };
        m.settle(&s, &result, &env(), 0.1);
        assert_eq!(m.velocity, [0.0, 0.0, 2.0]);
    }

    #[test]
    fn a_vertical_wall_is_remembered_for_one_tick() {
        let s = spec();
        let mut m = MotorState::default();
        let result = MoveResult {
            hits: vec![hit([-1.0, 0.0, 0.0])],
            ..MoveResult::default()
        };
        m.settle(&s, &result, &env(), 0.1);
        assert_eq!(m.wall, Some([-1.0, 0.0, 0.0]));
        m.settle(&s, &MoveResult::default(), &env(), 0.1);
        assert_eq!(m.wall, None);
    }

    #[test]
    fn leaving_a_ledge_reaches_down_to_stay_on_it() {
        let s = spec();
        let mut m = standing();
        let result = MoveResult {
            grounded: false,
            ..MoveResult::default()
        };
        let (events, snap) = m.settle(&s, &result, &env(), 0.1);
        assert_eq!(events, vec![MotorEvent::LeftGround]);
        assert_eq!(snap, Some(s.ground_snap_distance));
    }

    #[test]
    fn a_jump_does_not_snap_back() {
        let s = spec();
        let mut m = standing();
        m.plan(
            &s,
            &MovementIntent {
                jump_pressed: true,
                jump_held: true,
                ..MovementIntent::default()
            },
            &env(),
        );
        let (_, snap) = m.settle(&s, &MoveResult::default(), &env(), 0.1);
        assert_eq!(snap, None);
    }

    #[test]
    fn a_steep_slope_slides_when_asked() {
        let mut s = spec();
        s.slide_on_steep = true;
        s.slide_speed = 6.0;
        let mut m = standing();
        m.grounded = false;
        m.steep = Some([0.8, 0.6, 0.0]);
        m.plan(&s, &MovementIntent::default(), &env());
        assert!(m.velocity[0] > 0.0, "downhill is the way the normal leans");
    }

    #[test]
    fn external_velocity_fades() {
        let s = spec();
        let mut m = standing();
        m.external = [10.0, 0.0, 0.0];
        let first = m.plan(&s, &MovementIntent::default(), &env());
        assert!(first.displacement[0] > 0.0);
        for _ in 0..10 {
            m.plan(&s, &MovementIntent::default(), &env());
        }
        assert_eq!(m.external, [0.0; 3]);
    }

    #[test]
    fn top_down_accelerates_and_brakes_without_a_floor_contact() {
        let mut s = CharacterMotorSpec::for_mode(Mode::TwoD);
        s.top_down = true;
        s.ground_acceleration = 100000.0;
        s.ground_braking = 500.0;
        let mut e = env();
        e.mode = Mode::TwoD;
        e.gravity = [0.0; 3];
        let mut m = MotorState::default();
        m.plan(
            &s,
            &MovementIntent {
                direction: [0.0, 1.0, 0.0],
                ..MovementIntent::default()
            },
            &e,
        );
        assert_eq!(m.velocity[1], s.walk_speed);
        m.plan(&s, &MovementIntent::default(), &e);
        assert_eq!(m.velocity[1], s.walk_speed - s.ground_braking * e.dt);
        for _ in 0..30 {
            m.plan(&s, &MovementIntent::default(), &e);
        }
        assert_eq!(m.velocity, [0.0; 3]);
        assert!(!m.grounded);
        // Someone it touches below it on the page is not a lift to ride.
        let touched = MoveResult {
            grounded: true,
            hits: vec![hit([0.0, 1.0, 0.0])],
            ..MoveResult::default()
        };
        m.settle(&s, &touched, &e, e.dt);
        assert_eq!((m.grounded, m.support.as_deref()), (false, None));
        assert_eq!(m.wall, Some([0.0, 1.0, 0.0]));
    }

    #[test]
    fn validation_names_the_field() {
        let mut s = spec();
        s.air_control = 2.0;
        s.walk_speed = 0.0;
        let fields: Vec<_> = s.validate().into_iter().map(|(f, _)| f).collect();
        assert!(fields.contains(&"air_control".to_string()));
        assert!(fields.contains(&"walk_speed".to_string()));
        assert!(spec().validate().is_empty());
        assert!(
            CharacterMotorSpec::for_mode(Mode::TwoD)
                .validate()
                .is_empty()
        );
    }

    #[test]
    fn statements_edit_the_intent_and_settings() {
        reset();
        register("a", spec());
        run_op("a", "intent", [1.0, 0.0, 0.0]).unwrap();
        run_op("a", "sprint on", [0.0; 3]).unwrap();
        run_op("a", "jump", [0.0; 3]).unwrap();
        run_op("a", "set walk speed", [7.0, 0.0, 0.0]).unwrap();
        assert_eq!(spec_of("a").unwrap().walk_speed, 7.0);
        assert!(run_op("a", "set walk speed", [-1.0, 0.0, 0.0]).is_err());
        assert!(run_op("a", "set mood", [1.0; 3]).is_err());
        assert!(run_op("a", "dance", [0.0; 3]).is_err());
        assert!(run_op("ghost", "jump", [0.0; 3]).is_err());
        assert_eq!(read_number("a", "exists"), 1.0);
        assert_eq!(read_number("ghost", "exists"), 0.0);
    }

    #[test]
    fn events_have_names_that_parse() {
        for event in MotorEvent::ALL {
            assert_eq!(MotorEvent::parse(event.name()), Some(event));
        }
        assert_eq!(MotorEvent::parse("fly"), None);
    }

    fn sample(episode: u64, tick: u64, velocity: [f32; 3]) -> Option<SupportSample> {
        Some(SupportSample {
            episode,
            tick,
            velocity,
        })
    }

    #[test]
    fn jumping_off_a_moving_deck_seeds_the_carrier_once() {
        let mut s = spec();
        s.jump_height = 1.0;
        let dt = 1.0 / 60.0;
        let mut m = standing();
        m.support = Some("deck".into());
        let mut e = env();
        e.dt = dt;
        e.gravity = [0.0, -9.81, 0.0];
        e.carry = [4.0 * dt, 0.0, 0.0];
        e.support_sample = sample(7, 1, [4.0, 0.0, 0.0]);
        let jump = MovementIntent {
            jump_pressed: true,
            jump_held: true,
            ..MovementIntent::default()
        };
        let takeoff = m.plan(&s, &jump, &e);
        assert!((takeoff.displacement[0] - 4.0 * dt).abs() < 1e-5);
        m.settle(
            &s,
            &MoveResult {
                effective: takeoff.displacement,
                ..MoveResult::default()
            },
            &e,
            dt,
        );
        assert!(!m.grounded);
        assert_eq!(m.carrier, [4.0, 0.0, 0.0]);
        e.carry = [0.0; 3];
        e.support_sample = None;
        let idle = MovementIntent {
            jump_held: true,
            ..MovementIntent::default()
        };
        let first = m.plan(&s, &idle, &e);
        assert!(
            (first.displacement[0] - 4.0 * dt).abs() < 1e-4,
            "{:?}",
            first.displacement
        );
        s.max_jumps = 2;
        let press = MovementIntent {
            direction: [-1.0, 0.0, 0.0],
            jump_pressed: true,
            jump_held: true,
            ..MovementIntent::default()
        };
        let second = m.plan(&s, &press, &e);
        assert!(second.events.contains(&MotorEvent::Jump));
        assert_eq!(m.carrier, [4.0, 0.0, 0.0]);
    }

    #[test]
    fn walking_off_a_deck_seeds_after_final_separation_once() {
        let s = spec();
        let dt = 1.0 / 60.0;
        let mut m = standing();
        m.support = Some("deck".into());
        let mut e = env();
        e.dt = dt;
        e.carry = [4.0 * dt, 0.0, 0.0];
        e.support_sample = sample(2, 4, [4.0, 0.0, 0.0]);
        let _ = m.plan(&s, &MovementIntent::default(), &e);
        let (events, snap) = m.settle(&s, &MoveResult::default(), &e, dt);
        assert!(events.contains(&MotorEvent::LeftGround));
        assert_eq!(snap, Some(s.ground_snap_distance));
        assert_eq!(m.carrier, [4.0, 0.0, 0.0]);
        assert!(m.support.is_none());
        e.carry = [0.0; 3];
        e.support_sample = None;
        let press = MovementIntent {
            jump_pressed: true,
            jump_held: true,
            ..MovementIntent::default()
        };
        let coyote = m.plan(&s, &press, &e);
        assert!(coyote.events.contains(&MotorEvent::Jump));
        assert_eq!(m.carrier, [4.0, 0.0, 0.0]);
        assert!((coyote.displacement[0] - 4.0 * dt).abs() < 1e-4);
    }

    fn steering_displacement(boat: f32) -> [f32; 2] {
        let dt = 1.0 / 60.0;
        let spec = CharacterMotorSpec::for_mode(Mode::ThreeD);
        let mut m = MotorState {
            grounded: true,
            support: Some("deck".into()),
            velocity: [0.0, 0.0, -3.1],
            ..MotorState::default()
        };
        let mut e = MotorEnv {
            mode: Mode::ThreeD,
            up: [0.0, 1.0, 0.0],
            gravity: [0.0, -9.81, 0.0],
            dt,
            yaw: 0.0,
            carry: [boat * dt, 0.0, 0.0],
            support_sample: sample(1, 1, [boat, 0.0, 0.0]),
            headroom: true,
            slope_limit: 45.0,
        };
        let mut input = MovementIntent {
            direction: [0.70710677, 0.0, -0.70710677],
            jump_pressed: true,
            jump_held: true,
            ..MovementIntent::default()
        };
        let takeoff = m.plan(&spec, &input, &e);
        m.settle(
            &spec,
            &MoveResult {
                effective: takeoff.displacement,
                ..MoveResult::default()
            },
            &e,
            dt,
        );
        input.jump_pressed = false;
        e.carry = [0.0; 3];
        e.support_sample = None;
        let mut d = [0.0; 2];
        for _ in 0..30 {
            let step = m.plan(&spec, &input, &e).displacement;
            m.settle(
                &spec,
                &MoveResult {
                    effective: step,
                    ..MoveResult::default()
                },
                &e,
                dt,
            );
            d[0] += step[0];
            d[1] += step[2];
        }
        d
    }

    #[test]
    fn air_steering_stays_relative_to_the_carrier() {
        let stationary = steering_displacement(0.0);
        let moving = steering_displacement(4.0);
        let error = [moving[0] - stationary[0] - 2.0, moving[1] - stationary[1]];
        let distance = (error[0] * error[0] + error[1] * error[1]).sqrt();
        assert!(distance < 1e-4, "Galilean error {distance} m");
    }

    #[test]
    fn jump_cut_preserves_the_lifted_deck_component() {
        let mut s = spec();
        s.jump_cut = 0.5;
        let dt = 1.0 / 60.0;
        let mut m = standing();
        m.support = Some("lift".into());
        let mut e = env();
        e.dt = dt;
        e.gravity = [0.0, -10.0, 0.0];
        e.carry = [0.0, 3.0 * dt, 0.0];
        e.support_sample = sample(1, 1, [0.0, 3.0, 0.0]);
        let jump = MovementIntent {
            jump_pressed: true,
            jump_held: true,
            ..MovementIntent::default()
        };
        let takeoff = m.plan(&s, &jump, &e);
        let authored = m.velocity[1];
        assert_eq!(m.carrier, [0.0, 3.0, 0.0]);
        m.settle(
            &s,
            &MoveResult {
                effective: takeoff.displacement,
                ..MoveResult::default()
            },
            &e,
            dt,
        );
        e.carry = [0.0; 3];
        e.support_sample = None;
        let next = m.plan(
            &s,
            &MovementIntent {
                jump_held: false,
                ..MovementIntent::default()
            },
            &e,
        );
        let cut = (authored - 10.0 * dt) * 0.5;
        assert!((m.velocity[1] - cut).abs() < 1e-4);
        let total = next.displacement[1] / dt;
        assert!((total - (cut + 3.0)).abs() < 1e-4, "{total} vs {cut}");
    }

    #[test]
    fn a_wall_clips_the_carrier_without_resurrection() {
        let s = spec();
        let mut m = MotorState {
            carrier: [4.0, 0.0, 0.0],
            ..MotorState::default()
        };
        let e = env();
        let result = MoveResult {
            flags: CollisionFlags {
                sides: true,
                ..Default::default()
            },
            hits: vec![hit([-1.0, 0.0, 0.0])],
            ..MoveResult::default()
        };
        m.settle(&s, &result, &e, 0.1);
        assert_eq!(m.carrier, [0.0; 3]);
        let plan = m.plan(&s, &MovementIntent::default(), &e);
        assert!(plan.displacement[0].abs() < 1e-6, "{:?}", plan.displacement);
    }

    #[test]
    fn landing_rebases_world_velocity_onto_the_new_floor() {
        let mut s = spec();
        s.ground_acceleration = 0.0;
        s.ground_braking = 0.0;
        let dt = 1.0 / 60.0;
        let mut m = MotorState {
            carrier: [4.0, 0.0, 0.0],
            ..MotorState::default()
        };
        let mut e = env();
        e.dt = dt;
        let floor = MoveResult {
            grounded: true,
            flags: CollisionFlags {
                below: true,
                ..Default::default()
            },
            hits: vec![hit([0.0, 1.0, 0.0])],
            ..MoveResult::default()
        };
        let (events, _) = m.settle(&s, &floor, &e, dt);
        assert!(events.contains(&MotorEvent::Land));
        assert_eq!(m.support.as_deref(), Some("floor"));
        e.carry = [-2.0 * dt, 0.0, 0.0];
        e.support_sample = sample(9, 1, [-2.0, 0.0, 0.0]);
        let plan = m.plan(&s, &MovementIntent::default(), &e);
        assert_eq!(m.carrier, [0.0; 3]);
        assert!((m.velocity[0] - 6.0).abs() < 1e-4);
        assert!(
            (plan.displacement[0] - 4.0 * dt).abs() < 1e-5,
            "{:?}",
            plan.displacement
        );
    }

    fn departure_travel(hz: u32, walk: bool) -> (f32, f32) {
        let dt = 1.0 / hz as f32;
        let spec = CharacterMotorSpec::for_mode(Mode::ThreeD);
        let mut m = MotorState {
            grounded: true,
            support: Some("deck".into()),
            ..MotorState::default()
        };
        let mut e = MotorEnv {
            mode: Mode::ThreeD,
            up: [0.0, 1.0, 0.0],
            gravity: [0.0, -9.81, 0.0],
            dt,
            yaw: 0.0,
            carry: [4.0 * dt, 0.0, 0.0],
            support_sample: sample(1, 1, [4.0, 0.0, 0.0]),
            headroom: true,
            slope_limit: 45.0,
        };
        let mut input = MovementIntent {
            jump_pressed: !walk,
            jump_held: !walk,
            ..MovementIntent::default()
        };
        let first = m.plan(&spec, &input, &e).displacement;
        m.settle(
            &spec,
            &MoveResult {
                effective: first,
                ..MoveResult::default()
            },
            &e,
            dt,
        );
        e.carry = [0.0; 3];
        e.support_sample = None;
        input.jump_pressed = false;
        let mut first_air = 0.0;
        let mut travel = 0.0;
        for i in 0..hz / 2 {
            let step = m.plan(&spec, &input, &e).displacement;
            if i == 0 {
                first_air = step[0] / dt;
            }
            travel += step[0];
            m.settle(
                &spec,
                &MoveResult {
                    effective: step,
                    ..MoveResult::default()
                },
                &e,
                dt,
            );
        }
        (first_air, travel)
    }

    #[test]
    fn jump_and_walk_off_keep_velocity_at_every_fixed_rate() {
        for hz in [30, 60, 120] {
            for walk in [false, true] {
                let (velocity, travel) = departure_travel(hz, walk);
                assert!(
                    (velocity - 4.0).abs() < 1e-4,
                    "{hz} Hz walk {walk}: first airborne {velocity}"
                );
                assert!(
                    (travel - 2.0).abs() < 1e-4,
                    "{hz} Hz walk {walk}: half-second drift {travel}"
                );
            }
        }
    }

    #[test]
    fn stale_or_repeated_support_samples_do_not_seed() {
        let s = spec();
        let dt = 1.0 / 60.0;
        let mut m = standing();
        m.support = Some("deck".into());
        let mut e = env();
        e.dt = dt;
        e.carry = [4.0 * dt, 0.0, 0.0];
        e.support_sample = sample(3, 10, [4.0, 0.0, 0.0]);
        let _ = m.plan(&s, &MovementIntent::default(), &e);
        let been_there = MoveResult {
            grounded: true,
            flags: CollisionFlags {
                below: true,
                ..Default::default()
            },
            hits: vec![controller::ControllerHit {
                actor: "deck".into(),
                ..hit([0.0, 1.0, 0.0])
            }],
            ..MoveResult::default()
        };
        m.settle(&s, &been_there, &e, dt);
        e.carry = [9.0 * dt, 0.0, 0.0];
        e.support_sample = sample(3, 10, [9.0, 0.0, 0.0]);
        let jump = MovementIntent {
            jump_pressed: true,
            jump_held: true,
            ..MovementIntent::default()
        };
        let plan = m.plan(&s, &jump, &e);
        assert!(plan.events.contains(&MotorEvent::Jump));
        assert_eq!(m.carrier, [0.0; 3]);
    }

    #[test]
    fn a_state_round_trips_through_its_bytes() {
        let full = MotorState {
            velocity: [1.0, -2.5, 3.0],
            carrier: [0.5, 0.25, 0.0],
            support_episode: 12,
            support_tick: Some(30),
            support_continuous: true,
            vertical: -2.5,
            external: [0.5, 0.0, -0.25],
            grounded: false,
            coyote: 0.05,
            buffer: 0.1,
            jumps_used: 2,
            jumping: true,
            crouching: true,
            speed: 4.0,
            desired_speed: 5.0,
            slope: 12.0,
            support: Some("Lift".into()),
            ground_normal: [0.0, 1.0, 0.0],
            landed: true,
            fall_speed: 9.0,
            steep: Some([0.6, 0.8, 0.0]),
            wall: Some([-1.0, 0.0, 0.0]),
            face: Some(1.5),
            warning: None,
            last_events: Vec::new(),
        };
        for (state, standing) in [(full, Some(2.0)), (MotorState::default(), None)] {
            let mut bytes = Vec::new();
            state.encode(standing, &mut bytes);
            assert_eq!(MotorState::decode(&bytes), Ok((state.clone(), standing)));
            // Every cut and every extra byte is refused.
            for n in 0..bytes.len() {
                assert!(MotorState::decode(&bytes[..n]).is_err(), "cut at {n}");
            }
            let mut long = bytes.clone();
            long.push(0);
            assert!(MotorState::decode(&long).is_err());
        }
        let mut bytes = Vec::new();
        MotorState::default().encode(None, &mut bytes);
        let mut unknown = bytes.clone();
        unknown[2] = 0x80;
        assert!(MotorState::decode(&unknown).is_err(), "an unknown flag");
        let mut format = bytes.clone();
        format[0] = 9;
        assert!(MotorState::decode(&format).is_err(), "an unknown layout");
        let mut nan = bytes;
        nan[3..7].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(
            MotorState::decode(&nan).is_err(),
            "a number that isn't finite"
        );
        // What reporters read stays behind.
        let noisy = MotorState {
            warning: Some("stuck".into()),
            last_events: vec![MotorEvent::Jump],
            ..MotorState::default()
        };
        let mut bytes = Vec::new();
        noisy.encode(None, &mut bytes);
        assert_eq!(
            MotorState::decode(&bytes),
            Ok((MotorState::default(), None))
        );
    }

    /// Flat ground at zero under a capsule whose base is `at` plus what the
    /// tick has moved so far.
    struct Ground {
        at: std::cell::Cell<[f32; 3]>,
    }

    impl controller::ControllerService for Ground {
        fn step(&self, r: &controller::StepRequest) -> Result<controller::StepOutcome, String> {
            let base = self.at.get();
            let foot = base[1] + r.pending[1] + r.spec.center[1] - r.spec.height * 0.5;
            let mut effective = r.displacement;
            let mut hits = Vec::new();
            if foot + effective[1] < 0.0 {
                effective[1] = -foot;
                hits.push(controller::RawHit {
                    actor: "ground".into(),
                    body: None,
                    collider: crate::physics::ids::ColliderId::from("ground"),
                    point: [0.0; 3],
                    normal: [0.0, 1.0, 0.0],
                    applied: effective,
                });
            }
            Ok(controller::StepOutcome {
                grounded: foot + effective[1] <= 1e-4,
                effective,
                hits,
                ..controller::StepOutcome::default()
            })
        }

        fn gravity(&self) -> [f32; 3] {
            [0.0, -10.0, 0.0]
        }

        fn timestep(&self) -> f32 {
            0.1
        }

        fn mode(&self) -> Mode {
            Mode::ThreeD
        }
    }

    #[test]
    fn rewinding_a_stance_restores_the_capsule_before_the_next_sweep() {
        controller::reset();
        reset();
        let mode = Mode::ThreeD;
        let body = controller::CharacterControllerSpec::for_mode(mode);
        controller::register("hero", body.clone());
        register("hero", CharacterMotorSpec::for_mode(mode));
        for crouching in [true, false] {
            let mut bytes = Vec::new();
            MotorState {
                crouching,
                ..Default::default()
            }
            .encode(Some(body.height), &mut bytes);
            restore_state("hero", &bytes, mode).unwrap();
            let capsule = controller::spec_of("hero").unwrap();
            assert_eq!(capsule.height, if crouching { 1.0 } else { body.height });
            assert_eq!(capsule.center[1] - capsule.height * 0.5, -body.height * 0.5);
        }
    }

    #[test]
    fn a_restored_state_replays_the_same_ticks_the_same_way() {
        controller::reset();
        reset();
        let mut body = controller::CharacterControllerSpec::default();
        body.center = [0.0, 1.0, 0.0];
        controller::register("hero", body);
        let mut s = spec();
        s.jump_height = 1.0;
        register("hero", s);
        let ground = Ground {
            at: std::cell::Cell::new([0.0, 3.0, 0.0]),
        };
        // Falls, lands, runs, jumps and turns back: 40 ticks of a guest's input.
        let intent = |tick: u32| {
            let x = if tick < 25 { 1.0 } else { -1.0 };
            (x, tick == 15 || tick == 16, (15..20).contains(&tick))
        };
        let tick = |n: u32| {
            let (x, press, hold) = intent(n);
            submit_input("hero", [x, 0.0, 0.0], press, hold, false, false);
            controller::with_service(&ground, u64::from(n), || drive("hero", 0.0, [0.0; 3], None))
                .unwrap();
            for (_, moved) in controller::take_pending() {
                let at = ground.at.get();
                ground
                    .at
                    .set([at[0] + moved[0], at[1] + moved[1], at[2] + moved[2]]);
            }
            (ground.at.get(), state_of("hero").unwrap())
        };
        let mut saved = None;
        let mut first = Vec::new();
        for n in 0..40 {
            first.push(tick(n));
            if n == 12 {
                saved = Some((ground.at.get(), save_state("hero").unwrap()));
            }
        }
        let (at, bytes) = saved.unwrap();
        // Something else happened in between: a stray jump press, a push.
        submit_input("hero", [0.0; 3], true, true, false, false);
        run_op("hero", "push", [3.0, 0.0, 0.0]).unwrap();
        restore_state("hero", &bytes, Mode::ThreeD).unwrap();
        ground.at.set(at);
        for n in 13..40 {
            let (at, mut state) = tick(n);
            let (want_at, mut want) = first[n as usize].clone();
            state.last_events.clear();
            want.last_events.clear();
            assert_eq!((at, state), (want_at, want), "tick {n}");
        }
        assert!(first[39].0[0] < first[30].0[0], "it turned back");
        assert!(first[18].0[1] > 0.5, "it jumped");
        assert!(restore_state("nobody", &bytes, Mode::ThreeD).is_err());
        assert!(restore_state("hero", &bytes[1..], Mode::ThreeD).is_err());
    }
}

//! Clipless motion for creatures, host-independent: generators that turn a
//! phase and the body's own motion into bone rotations, with no clip.
//! Advanced once per simulation tick, like foot contacts, so how often the
//! frame is drawn changes nothing. Hosts lay the rotations over the bones
//! they name. Gameplay sets intent (how hard to wag, where to walk), never
//! joints.

/// The math types rotations travel in, for hosts on another glam.
pub use glam::{Quat, Vec3};

/// The longest tick a generator takes in one step, in seconds. A longer
/// hitch is cut to this, so a stalled frame can't fling a chain.
pub const MAX_STEP: f32 = 0.25;

/// A damped spring toward a target, stepped exactly for any tick length:
/// one step of `dt` lands where two of `dt / 2` do when the target holds
/// still, so a hitch or a slower tick rate changes the path, not the result.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
}

impl Spring {
    /// Moves toward `target` for `dt` seconds. `frequency` is the spring's
    /// natural frequency in cycles per second and `damping` its ratio: 1 is
    /// critical, below 1 overshoots.
    pub fn step(&mut self, target: f32, frequency: f32, damping: f32, dt: f32) {
        let dt = finite(dt).clamp(0.0, MAX_STEP);
        let w = std::f32::consts::TAU * frequency.max(1e-3);
        let z = damping.max(0.0);
        let (x0, v0) = (self.value - target, self.velocity);
        let (x, v) = if (z - 1.0).abs() < 1e-4 {
            let e = (-w * dt).exp();
            let c = v0 + w * x0;
            (e * (x0 + c * dt), e * (v0 - w * c * dt))
        } else if z < 1.0 {
            let wd = w * (1.0 - z * z).sqrt();
            let e = (-z * w * dt).exp();
            let (s, c) = (wd * dt).sin_cos();
            let b = (v0 + z * w * x0) / wd;
            let x = e * (x0 * c + b * s);
            let v = e * (-z * w * (x0 * c + b * s) + (-x0 * wd * s + b * wd * c));
            (x, v)
        } else {
            let root = (z * z - 1.0).sqrt();
            let (r1, r2) = (-w * (z - root), -w * (z + root));
            let a = (v0 - r2 * x0) / (r1 - r2);
            let b = x0 - a;
            let (e1, e2) = ((r1 * dt).exp(), (r2 * dt).exp());
            (a * e1 + b * e2, a * r1 * e1 + b * r2 * e2)
        };
        if x.is_finite() && v.is_finite() {
            self.value = target + x;
            self.velocity = v;
        } else {
            *self = Spring {
                value: target,
                velocity: 0.0,
            };
        }
    }
}

/// How a tail moves. Angles are in radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TailSettings {
    /// How far the tip swings to each side at a full wag.
    pub sway: f32,
    /// Swings per second.
    pub frequency: f32,
    /// How much of a wave runs along the tail from root to tip: 0 swings it
    /// stiff, 1 has the tip a whole swing behind the root.
    pub wave: f32,
    /// How far the tail swings out per radian per second the body turns.
    pub follow: f32,
    /// How far the tail lifts per metre per second squared the body falls.
    pub lift: f32,
    /// How quickly each joint catches up, in cycles per second.
    pub stiffness: f32,
    /// The joints' damping ratio: 1 settles without bouncing.
    pub damping: f32,
    /// The most any one joint bends.
    pub limit: f32,
}

impl Default for TailSettings {
    fn default() -> Self {
        TailSettings {
            sway: 0.6,
            frequency: 1.2,
            wave: 0.5,
            follow: 0.25,
            lift: 0.03,
            stiffness: 3.0,
            damping: 0.6,
            limit: 0.6,
        }
    }
}

/// What the body did this tick, for a tail to answer.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TailInput {
    /// How fast the body turns about its up axis, radians per second,
    /// positive to its left.
    pub turn_rate: f32,
    /// The body's acceleration along its up axis, metres per second squared.
    pub vertical_accel: f32,
    /// How hard to wag, 0 to 1. Gameplay sets this; 0 lets the tail hang
    /// and only follow the body.
    pub wag: f32,
}

/// One tail joint's bend this tick, in the body's frame: `yaw` about its up
/// axis (the way the body turns when its turn rate is positive) and `pitch`
/// lifting the tail.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Bend {
    pub yaw: f32,
    pub pitch: f32,
}

impl Bend {
    /// The rotation, given the body's up axis and the way the tail points
    /// at rest.
    pub fn rotation(self, up: Vec3, back: Vec3) -> Quat {
        let side = back.cross(up).normalize_or_zero();
        Quat::from_axis_angle(up, self.yaw) * Quat::from_axis_angle(side, self.pitch)
    }
}

/// A segmented tail: a travelling sway along the chain, swinging out from
/// turns and lifting from falls, each joint on its own spring. Holds
/// nothing a render frame changes.
#[derive(Debug, Clone, Default)]
pub struct Tail {
    phase: f64,
    cycles: u64,
    yaw: Vec<Spring>,
    pitch: Vec<Spring>,
    wag: Spring,
}

impl Tail {
    pub fn new(joints: usize) -> Self {
        Tail {
            yaw: vec![Spring::default(); joints],
            pitch: vec![Spring::default(); joints],
            ..Default::default()
        }
    }

    pub fn joints(&self) -> usize {
        self.yaw.len()
    }

    /// Lets the tail hang straight, as after a ragdoll or a new rig.
    pub fn reset(&mut self) {
        let joints = self.joints();
        *self = Tail::new(joints);
    }

    /// The share of a swing done, 0 to 1.
    pub fn phase(&self) -> f32 {
        self.phase as f32
    }

    /// Whole swings since the tail was made or reset.
    pub fn cycles(&self) -> u64 {
        self.cycles
    }

    /// Advances one simulation tick of `dt` seconds.
    pub fn tick(&mut self, settings: &TailSettings, dt: f32, input: &TailInput) -> Vec<Bend> {
        let dt = finite(dt).clamp(0.0, MAX_STEP);
        let n = self.joints();
        if n == 0 {
            return Vec::new();
        }
        // The wag eases in and out rather than snapping with intent.
        self.wag.step(
            finite(input.wag).clamp(0.0, 1.0),
            settings.stiffness,
            1.0,
            dt,
        );
        self.phase += f64::from(settings.frequency.max(0.0)) * f64::from(dt);
        if self.phase >= 1.0 {
            self.cycles += self.phase.floor() as u64;
            self.phase = self.phase.fract();
        }
        // Joint i gets a share growing toward the tip, so the tip's sway is
        // the sum of the joints' and the root bends least.
        let total = (n * (n + 1) / 2) as f32;
        let turn = (-settings.follow * finite(input.turn_rate)) / n as f32;
        let lift = (-settings.lift * finite(input.vertical_accel)) / n as f32;
        let limit = settings.limit.max(0.0);
        for i in 0..n {
            let share = (i + 1) as f32 / total;
            let behind = settings.wave * i as f32 / n as f32;
            let angle = std::f32::consts::TAU * (self.phase as f32 - behind);
            let sway = settings.sway * self.wag.value.max(0.0) * share * angle.sin();
            let yaw = (sway + turn).clamp(-limit, limit);
            let pitch = lift.clamp(-limit, limit);
            self.yaw[i].step(yaw, settings.stiffness, settings.damping, dt);
            self.pitch[i].step(pitch, settings.stiffness, settings.damping, dt);
            for spring in [&mut self.yaw[i], &mut self.pitch[i]] {
                // A bouncing spring may overshoot a little, never past the
                // joint's reach.
                spring.value = spring.value.clamp(-limit * 1.25, limit * 1.25);
            }
        }
        self.pose()
    }

    /// The bends the last tick left, advancing nothing.
    pub fn pose(&self) -> Vec<Bend> {
        self.yaw
            .iter()
            .zip(&self.pitch)
            .map(|(yaw, pitch)| Bend {
                yaw: yaw.value,
                pitch: pitch.value,
            })
            .collect()
    }
}

/// How a many-legged walk steps. Distances are in metres, the body's
/// forward is -Z and its up +Y.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GaitSettings {
    /// The longest step a foot takes, back to front.
    pub stride: f32,
    /// How high a foot lifts mid-step at a full stride.
    pub lift: f32,
    /// The speed a full stride is reached at, metres per second. Slower
    /// shortens the step and slows the cadence.
    pub walk_speed: f32,
    /// The speed legs move in diagonal pairs from.
    pub trot_speed: f32,
    /// The share of a cycle each foot is down at a walk; a trot is half.
    pub duty: f32,
    /// How quickly the gait answers a new speed, in cycles per second.
    pub response: f32,
}

impl Default for GaitSettings {
    fn default() -> Self {
        GaitSettings {
            stride: 0.35,
            lift: 0.08,
            walk_speed: 0.8,
            trot_speed: 1.6,
            duty: 0.65,
            response: 4.0,
        }
    }
}

/// One leg: where its ankle sits at rest in the body's frame, and how far
/// into the cycle it steps after a leg at 0, at a walk and at a trot. A
/// host sets a foot's height from the ground under it plus the step's lift
/// above `rest`, so slopes and steps need no clip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Leg {
    pub rest: Vec3,
    pub walk: f32,
    pub trot: f32,
}

impl Leg {
    /// Four legs in the order left front, right front, left hind, right
    /// hind: a walk steps hind left, front left, hind right, front right,
    /// and a trot moves the diagonals together.
    pub fn quadruped(rests: [Vec3; 4]) -> Vec<Leg> {
        let walk = [0.25, 0.75, 0.0, 0.5];
        let trot = [0.0, 0.5, 0.5, 0.0];
        (0..4)
            .map(|i| Leg {
                rest: rests[i],
                walk: walk[i],
                trot: trot[i],
            })
            .collect()
    }
}

/// What the body is doing this tick, in its own frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GaitInput {
    /// Speed along the body's forward, metres per second; negative backs up.
    pub speed: f32,
    /// How fast it turns about its up axis, radians per second.
    pub turn_rate: f32,
    /// Speed toward the body's right (+X), metres per second: a shove or a
    /// sidestep, so the feet step sideways under it instead of dragging.
    pub side: f32,
}

/// Where a leg's foot goes this tick, as a clip would put it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Step {
    /// The ankle in the body's frame.
    pub foot: Vec3,
    /// Whether the foot is down.
    pub in_stance: bool,
}

/// A gait with no clip: each foot sweeps back under the body while it is
/// down, at the body's own speed so it doesn't skate, and arcs forward
/// while it is up. When the body comes to rest each foot takes one more
/// small step, in the walk's order, back to its rest, so feet held where
/// they last landed stand square again instead of sliding. The output is
/// what an animation would give the foot planter, so contacts and leg IK
/// stay the same ones the clips use.
#[derive(Debug, Clone, Default)]
pub struct Gait {
    legs: Vec<Leg>,
    phase: f64,
    cycles: u64,
    speed: Spring,
    side: Spring,
    turn: Spring,
    /// Whether the body was moving at the last tick.
    moving: bool,
    /// While coming to rest, how far each leg is through its squaring step.
    settling: Option<Vec<Squaring>>,
}

/// Where a leg is in squaring up after the body stops.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Squaring {
    /// Still to take its step.
    Waiting,
    /// Was mid-step when the body stopped: it lands at rest, low.
    Landing,
    /// Standing at rest.
    Done,
}

impl Gait {
    pub fn new(legs: Vec<Leg>) -> Self {
        Gait {
            legs,
            ..Default::default()
        }
    }

    /// Start a constant-speed pass already in stride, without a start-up
    /// slide. As with tick, positive speed is along local -Z.
    pub fn cruising(legs: Vec<Leg>, speed: f32) -> Self {
        let mut gait = Self::new(legs);
        gait.speed.value = finite(speed);
        gait.moving = gait.speed.value.abs() >= 1e-3;
        gait
    }

    pub fn legs(&self) -> &[Leg] {
        &self.legs
    }

    /// Stands still with every foot at rest.
    pub fn reset(&mut self) {
        let legs = std::mem::take(&mut self.legs);
        *self = Gait::new(legs);
    }

    /// Whole cycles since the gait was made or reset.
    pub fn cycles(&self) -> u64 {
        self.cycles
    }

    pub fn phase(&self) -> f32 {
        self.phase as f32
    }

    /// How far a foot travels under the body while it is down (in the
    /// body's frame, the way the body moves), its rotation per stance, the
    /// duty and the cycle rate the smoothed motion asks for.
    fn shape(&self, settings: &GaitSettings) -> (Vec3, f32, f32, f32, f32) {
        let (v, w) = (self.speed.value, self.turn.value);
        let velocity = Vec3::new(self.side.value, 0.0, -v);
        let reach = self
            .legs
            .iter()
            .map(|leg| Vec3::new(leg.rest.x, 0.0, leg.rest.z).length())
            .sum::<f32>()
            / self.legs.len().max(1) as f32;
        // Turning in place still steps: the feet's own sweep is the pace.
        let pace = velocity.length().max(w.abs() * reach);
        let walk = settings.walk_speed.max(1e-3);
        let trot = smoothstep(walk, settings.trot_speed.max(walk + 1e-3), pace);
        let duty = settings.duty.clamp(0.2, 0.9) * (1.0 - trot) + 0.5 * trot;
        let full = settings.stride.max(1e-3);
        let length = full * (pace / walk).min(1.0).sqrt();
        if pace < 1e-3 || length < 1e-4 {
            return (Vec3::ZERO, 0.0, duty, 0.0, trot);
        }
        let rate = pace * duty / length;
        let stance = duty / rate;
        (velocity * stance, w * stance, duty, rate, trot)
    }

    /// Advances one simulation tick of `dt` seconds.
    pub fn tick(&mut self, settings: &GaitSettings, dt: f32, input: &GaitInput) -> Vec<Step> {
        let dt = finite(dt).clamp(0.0, MAX_STEP);
        self.speed
            .step(finite(input.speed), settings.response, 1.0, dt);
        self.side
            .step(finite(input.side), settings.response, 1.0, dt);
        self.turn
            .step(finite(input.turn_rate), settings.response, 1.0, dt);
        let (_, _, duty, rate, trot) = self.shape(settings);
        let rate = if rate > 0.0 {
            self.moving = true;
            self.settling = None;
            rate
        } else {
            if std::mem::take(&mut self.moving) {
                let phase = self.phase as f32;
                let squaring = self
                    .legs
                    .iter()
                    .map(|leg| {
                        let offset = leg.walk + (leg.trot - leg.walk) * trot;
                        if (phase - offset).rem_euclid(1.0) < duty {
                            Squaring::Waiting
                        } else {
                            Squaring::Landing
                        }
                    })
                    .collect();
                self.settling = Some(squaring);
            }
            // Squaring steps go at a walk's cadence at full stride.
            match self.settling {
                Some(_) => settings.walk_speed.max(1e-3) * duty / settings.stride.max(1e-3),
                None => 0.0,
            }
        };
        let before = self.phase;
        self.phase += f64::from(rate) * f64::from(dt);
        if let Some(squaring) = &mut self.settling {
            // A leg has squared up once its step has come down.
            for (leg, state) in self.legs.iter().zip(squaring.iter_mut()) {
                let offset = f64::from(leg.walk + (leg.trot - leg.walk) * trot);
                if (self.phase - offset).floor() > (before - offset).floor() {
                    *state = Squaring::Done;
                }
            }
            if squaring.iter().all(|state| *state == Squaring::Done) {
                self.settling = None;
            }
        }
        if self.phase >= 1.0 {
            self.cycles += self.phase.floor() as u64;
            self.phase = self.phase.fract();
        }
        self.pose(settings)
    }

    /// The feet the last tick left, advancing nothing.
    pub fn pose(&self, settings: &GaitSettings) -> Vec<Step> {
        let (travel, sweep, duty, _, trot) = self.shape(settings);
        let length = travel.length();
        let full = settings.stride.max(1e-3);
        self.legs
            .iter()
            .enumerate()
            .map(|(i, leg)| {
                let offset = leg.walk + (leg.trot - leg.walk) * trot;
                let p = (self.phase as f32 - offset).rem_euclid(1.0);
                if length < 1e-4 && sweep.abs() < 1e-5 {
                    // At rest: square up, one small step a leg, then stand.
                    let state = self
                        .settling
                        .as_ref()
                        .and_then(|squaring| squaring.get(i).copied());
                    let lift = match state {
                        Some(Squaring::Waiting) => settings.lift * 0.5,
                        Some(Squaring::Landing) => 0.0,
                        Some(Squaring::Done) | None => {
                            return Step {
                                foot: leg.rest,
                                in_stance: true,
                            };
                        }
                    };
                    if p < duty {
                        return Step {
                            foot: leg.rest,
                            in_stance: true,
                        };
                    }
                    let q = (p - duty) / (1.0 - duty);
                    return Step {
                        foot: leg.rest + Vec3::Y * (lift * (std::f32::consts::PI * q).sin()),
                        in_stance: false,
                    };
                }
                let (along, up, down) = if p < duty {
                    (0.5 - p / duty, 0.0, true)
                } else {
                    let q = (p - duty) / (1.0 - duty);
                    let height = settings.lift * (length / full).max(sweep.abs()).min(1.0);
                    (
                        -0.5 + q * q * (3.0 - 2.0 * q),
                        height * (std::f32::consts::PI * q).sin(),
                        false,
                    )
                };
                let turned = Quat::from_rotation_y(sweep * along) * leg.rest;
                Step {
                    foot: turned + travel * along + Vec3::Y * up,
                    in_stance: down,
                }
            })
            .collect()
    }
}

/// How a winged creature flies and perches. Angles are in radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlightSettings {
    /// How far the wings swing up and down from their glide at full effort.
    pub flap: f32,
    /// Flaps per second at full effort; an easy flap runs at half.
    pub frequency: f32,
    /// How far the wings stay raised while gliding.
    pub glide: f32,
    /// How far the wingtip swings past the shoulder, as a share of its swing.
    pub tip: f32,
    /// How far behind the shoulder the tip turns, as a share of a flap.
    pub tip_lag: f32,
    /// How far each wing joint sweeps back when the creature perches.
    pub fold: f32,
    /// The most the body banks into a turn.
    pub max_bank: f32,
    /// The most the body pitches to climb or dive.
    pub max_pitch: f32,
    /// How quickly the tips, the body and folding catch up, in cycles per
    /// second.
    pub stiffness: f32,
    /// Their damping ratio: below 1 a tip snaps a little past.
    pub damping: f32,
}

impl Default for FlightSettings {
    fn default() -> Self {
        FlightSettings {
            flap: 0.9,
            frequency: 3.0,
            glide: 0.12,
            tip: 0.5,
            tip_lag: 0.12,
            fold: 1.2,
            max_bank: 0.8,
            max_pitch: 0.5,
            stiffness: 8.0,
            damping: 0.55,
        }
    }
}

/// What the body did this tick, for wings to answer.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FlightInput {
    /// Along its forward, metres per second.
    pub speed: f32,
    /// About its up axis, radians per second, positive to its left.
    pub turn_rate: f32,
    /// Along its up axis, metres per second.
    pub climb: f32,
    /// How hard to flap, 0 (glide) to 1.
    pub effort: f32,
    /// Whether it's off the ground; on it the wings fold and the body levels.
    pub airborne: bool,
}

/// How far a wing joint has turned this tick from where it rests:
/// `raise` lifts it toward the body's up and `sweep` swings it back.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WingBend {
    pub raise: f32,
    pub sweep: f32,
}

impl WingBend {
    /// The rotation, given the body's up and forward and the way the wing
    /// points at rest from this joint, so either wing takes the same bend.
    pub fn rotation(self, up: Vec3, forward: Vec3, out: Vec3) -> Quat {
        let lift = out.cross(up).normalize_or_zero();
        let back = forward.cross(out).normalize_or_zero();
        Quat::from_axis_angle(back, self.sweep) * Quat::from_axis_angle(lift, self.raise)
    }
}

/// The body's lean and both wings' bends after a tick. Both wings flap
/// alike; the body banks into turns as a coordinated turn would.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FlightPose {
    /// Roll into a turn, positive dipping the left side (a turn left).
    pub bank: f32,
    /// Nose up, positive climbing.
    pub pitch: f32,
    /// The wing's root joint.
    pub shoulder: WingBend,
    /// The joint after it, trailing the shoulder.
    pub tip: WingBend,
}

impl FlightPose {
    /// The body's lean as a rotation, given its up and forward.
    pub fn lean(&self, up: Vec3, forward: Vec3) -> Quat {
        let right = forward.cross(up).normalize_or_zero();
        // A left bank tilts the up axis toward the left; nose up turns the
        // forward axis toward the up.
        Quat::from_axis_angle(forward, -self.bank) * Quat::from_axis_angle(right, self.pitch)
    }
}

/// Flapping and perching with no clip: a flap oscillator whose effort and
/// rate follow intent, the tip trailing the shoulder on a spring, the body
/// banking and pitching from its own motion, and wings folding back when
/// it lands. Holds nothing a render frame changes.
#[derive(Debug, Clone, Default)]
pub struct Flight {
    phase: f64,
    cycles: u64,
    effort: Spring,
    folded: Spring,
    bank: Spring,
    pitch: Spring,
    tip_raise: Spring,
    tip_sweep: Spring,
}

impl Flight {
    /// A creature on the ground, wings folded.
    pub fn new() -> Self {
        Flight {
            folded: Spring {
                value: 1.0,
                velocity: 0.0,
            },
            ..Default::default()
        }
    }

    /// Back on the ground with folded wings, as after a ragdoll or a new rig.
    pub fn reset(&mut self) {
        *self = Flight::new();
    }

    /// The share of a flap done, 0 to 1.
    pub fn phase(&self) -> f32 {
        self.phase as f32
    }

    /// Whole flaps since it was made or reset.
    pub fn cycles(&self) -> u64 {
        self.cycles
    }

    /// Advances one simulation tick of `dt` seconds.
    pub fn tick(&mut self, settings: &FlightSettings, dt: f32, input: &FlightInput) -> FlightPose {
        let dt = finite(dt).clamp(0.0, MAX_STEP);
        let k = settings.stiffness;
        let (effort, folded) = if input.airborne {
            (finite(input.effort).clamp(0.0, 1.0), 0.0)
        } else {
            (0.0, 1.0)
        };
        self.effort.step(effort, k, 1.0, dt);
        self.folded.step(folded, k * 0.5, 1.0, dt);
        self.effort.value = self.effort.value.clamp(0.0, 1.0);
        self.folded.value = self.folded.value.clamp(0.0, 1.0);
        let rate = settings.frequency.max(0.0) * (0.5 + 0.5 * self.effort.value);
        self.phase += f64::from(rate) * f64::from(dt);
        if self.phase >= 1.0 {
            self.cycles += self.phase.floor() as u64;
            self.phase = self.phase.fract();
        }
        // A coordinated turn banks by the angle whose tangent is the turn's
        // sideways pull over gravity, so a quicker or faster turn leans more.
        let (bank, pitch) = if input.airborne {
            let pull = finite(input.speed) * finite(input.turn_rate) / 9.81;
            let along = finite(input.speed).abs().max(1.0);
            (
                pull.atan().clamp(-settings.max_bank, settings.max_bank),
                finite(input.climb)
                    .atan2(along)
                    .clamp(-settings.max_pitch, settings.max_pitch),
            )
        } else {
            (0.0, 0.0)
        };
        self.bank.step(bank, k * 0.25, 1.0, dt);
        self.pitch.step(pitch, k * 0.25, 1.0, dt);
        let (raise, sweep) = self.drive(settings, settings.tip_lag);
        self.tip_raise
            .step(raise * settings.tip, k, settings.damping, dt);
        self.tip_sweep.step(sweep, k, 1.0, dt);
        let reach = settings.flap.abs() + settings.glide.abs() + settings.fold.abs();
        for spring in [&mut self.tip_raise, &mut self.tip_sweep] {
            spring.value = spring.value.clamp(-reach, reach);
        }
        self.pose(settings)
    }

    /// Where the flap puts a joint running `lag` of a flap behind the
    /// shoulder: its raise and its sweep.
    fn drive(&self, settings: &FlightSettings, lag: f32) -> (f32, f32) {
        let open = 1.0 - self.folded.value;
        let angle = std::f32::consts::TAU * (self.phase as f32 - lag);
        let raise = open * (settings.glide + settings.flap * self.effort.value * angle.sin());
        (raise, self.folded.value * settings.fold)
    }

    /// The pose the last tick left, advancing nothing.
    pub fn pose(&self, settings: &FlightSettings) -> FlightPose {
        let (raise, sweep) = self.drive(settings, 0.0);
        FlightPose {
            bank: self.bank.value,
            pitch: self.pitch.value,
            shoulder: WingBend { raise, sweep },
            tip: WingBend {
                raise: self.tip_raise.value,
                sweep: self.tip_sweep.value,
            },
        }
    }
}

/// How a body sways when it is shoved or speeds up. Angles in radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeanSettings {
    /// The most the body tips from upright.
    pub max: f32,
    /// How far it tips for a given push: 1 tips like a hanging weight
    /// would (the angle whose tangent is the push over gravity).
    pub gain: f32,
    /// How quickly it swings back, in cycles per second.
    pub frequency: f32,
    /// Below 1 it rocks past upright once or twice before it settles.
    pub damping: f32,
}

impl Default for LeanSettings {
    fn default() -> Self {
        LeanSettings {
            max: 0.3,
            gain: 0.5,
            frequency: 1.5,
            damping: 0.45,
        }
    }
}

/// How far the body's top tips this tick, in radians: toward its right
/// (+X) and toward its forward (-Z).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LeanPose {
    pub right: f32,
    pub forward: f32,
}

impl LeanPose {
    /// The body's tilt in its own frame (forward -Z, up +Y).
    pub fn rotation(self) -> Quat {
        Quat::from_rotation_z(-self.right) * Quat::from_rotation_x(-self.forward)
    }
}

/// A body's sway with no clip: it tips toward the way it is being pushed
/// or sped up, then rocks back upright on a spring while the gait steps
/// under it. The push drives the spring's target in proportion, never
/// clamped, so a sudden shove measured over one short tick kicks it as hard
/// as the same shove over one long one; only the tilt it shows is held to
/// `max`. Pose only, so a shove moves no physics.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Lean {
    right: Spring,
    forward: Spring,
}

impl Lean {
    pub fn reset(&mut self) {
        *self = Lean::default();
    }

    /// Advances one simulation tick of `dt` seconds. `accel` is the body's
    /// horizontal acceleration in its own frame (+X right, -Z forward), in
    /// metres per second squared.
    pub fn tick(&mut self, settings: &LeanSettings, dt: f32, accel: Vec3) -> LeanPose {
        let gain = finite(settings.gain).clamp(0.0, 4.0);
        // Only a teleport pushes this hard; it saturates instead of flinging.
        let tip = |a: f32| (gain * finite(a) / 9.81).clamp(-50.0, 50.0);
        let (f, z) = (settings.frequency, settings.damping);
        self.right.step(tip(accel.x), f, z, dt);
        self.forward.step(tip(-accel.z), f, z, dt);
        self.pose(settings)
    }

    /// The tilt the last tick left, never past `max`.
    pub fn pose(&self, settings: &LeanSettings) -> LeanPose {
        let max = finite(settings.max).clamp(0.0, 1.2);
        LeanPose {
            right: self.right.value.clamp(-max, max),
            forward: self.forward.value.clamp(-max, max),
        }
    }
}

fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: Vec3 = Vec3::Y;
    const BACK: Vec3 = Vec3::Z;

    /// Where each joint and the tip sit, from the root at the origin, for
    /// segments of `length` pointing back (+Z) at rest: an independent
    /// forward-kinematics walk of the bends.
    fn chain(bends: &[Bend], length: f32) -> Vec<Vec3> {
        let mut at = Vec3::ZERO;
        let mut turn = Quat::IDENTITY;
        let mut out = vec![at];
        for bend in bends {
            turn *= bend.rotation(UP, BACK);
            at += turn * Vec3::Z * length;
            out.push(at);
        }
        out
    }

    fn wagging() -> TailInput {
        TailInput {
            wag: 1.0,
            ..Default::default()
        }
    }

    /// Runs `seconds` of ticks of `dt` and returns the widest tip yaw seen
    /// over the last two seconds.
    fn widest(dt: f32, seconds: f32, settings: &TailSettings) -> (f32, Tail) {
        let mut tail = Tail::new(8);
        let steps = (seconds / dt).round() as usize;
        let tail_from = steps.saturating_sub((2.0 / dt) as usize);
        let mut widest = 0.0f32;
        for step in 0..steps {
            let bends = tail.tick(settings, dt, &wagging());
            if step >= tail_from {
                widest = widest.max(bends.iter().map(|b| b.yaw).sum::<f32>().abs());
            }
        }
        (widest, tail)
    }

    #[test]
    fn a_step_lands_where_two_half_steps_do() {
        for damping in [0.3, 1.0, 2.0] {
            let mut once = Spring {
                value: 1.0,
                velocity: -2.0,
            };
            let mut twice = once;
            once.step(0.25, 2.0, damping, 0.2);
            twice.step(0.25, 2.0, damping, 0.1);
            twice.step(0.25, 2.0, damping, 0.1);
            assert!((once.value - twice.value).abs() < 1e-5, "{damping}");
            assert!((once.velocity - twice.velocity).abs() < 1e-4, "{damping}");
        }
        // A huge hitch settles on the target instead of blowing up.
        let mut spring = Spring {
            value: 5.0,
            velocity: 50.0,
        };
        for _ in 0..40 {
            spring.step(0.0, 3.0, 0.6, 1e6);
        }
        assert!(spring.value.abs() < 1e-3 && spring.velocity.abs() < 1e-2);
    }

    #[test]
    fn a_wag_reaches_the_tip_and_runs_down_the_tail() {
        let settings = TailSettings::default();
        let (widest, _) = widest(1.0 / 60.0, 10.0, &settings);
        // The springs lag a little behind the drawn wave, never past it.
        assert!(
            widest > settings.sway * 0.6 && widest < settings.sway * 1.15,
            "tip swings {widest}"
        );
        // The root peaks before the tip: the sway travels down the chain.
        let mut tail = Tail::new(8);
        let dt = 1.0 / 240.0;
        let (mut root_peak, mut tip_peak) = ((0.0f32, 0usize), (0.0f32, 0usize));
        for step in 0..(6.0 / dt) as usize {
            let bends = tail.tick(&settings, dt, &wagging());
            // One swing after things have settled.
            let t = step as f32 * dt;
            if (4.0..4.0 + 1.0 / settings.frequency).contains(&t) {
                if bends[0].yaw > root_peak.0 {
                    root_peak = (bends[0].yaw, step);
                }
                if bends[7].yaw > tip_peak.0 {
                    tip_peak = (bends[7].yaw, step);
                }
            }
        }
        let lag = (tip_peak.1 as f32 - root_peak.1 as f32) * dt * settings.frequency;
        let lag = lag.rem_euclid(1.0);
        assert!(
            lag > 0.15 && lag < 0.85,
            "tip trails the root by {lag} swings"
        );
    }

    #[test]
    fn a_turn_swings_the_tail_out_and_lets_it_settle() {
        let settings = TailSettings::default();
        let mut tail = Tail::new(6);
        let dt = 1.0 / 60.0;
        let turning = TailInput {
            turn_rate: 2.0,
            ..Default::default()
        };
        for _ in 0..60 {
            tail.tick(&settings, dt, &turning);
        }
        let points = chain(&tail.pose(), 0.1);
        // The tip trails the turn, bending against it (-X here).
        assert!(points.last().unwrap().x < -0.05, "tip at {}", points[6]);
        for _ in 0..300 {
            tail.tick(&settings, dt, &TailInput::default());
        }
        let points = chain(&tail.pose(), 0.1);
        assert!(
            points.last().unwrap().x.abs() < 1e-3,
            "tip at {}",
            points[6]
        );
        // A fall lifts it.
        let falling = TailInput {
            vertical_accel: -9.8,
            ..Default::default()
        };
        for _ in 0..30 {
            tail.tick(&settings, dt, &falling);
        }
        assert!(chain(&tail.pose(), 0.1).last().unwrap().y > 0.01);
    }

    #[test]
    fn segments_keep_their_length_whatever_the_bend() {
        let mut tail = Tail::new(8);
        let settings = TailSettings::default();
        for step in 0..600 {
            let input = TailInput {
                turn_rate: (step as f32 * 0.05).sin() * 4.0,
                vertical_accel: (step as f32 * 0.03).cos() * 20.0,
                wag: 1.0,
            };
            let points = chain(&tail.tick(&settings, 1.0 / 60.0, &input), 0.1);
            for pair in points.windows(2) {
                assert!((pair[0].distance(pair[1]) - 0.1).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn the_tick_rate_and_hitches_change_little() {
        let settings = TailSettings::default();
        let (reference, base) = widest(1.0 / 60.0, 12.0, &settings);
        for dt in [1.0 / 30.0, 1.0 / 144.0] {
            let (wide, tail) = widest(dt, 12.0, &settings);
            assert!(
                (wide - reference).abs() <= reference * 0.1,
                "{dt}: {wide} against {reference}"
            );
            // The swing count keeps time with the clock, not the tick.
            let swings = tail.cycles() as f32 + tail.phase();
            let expected = base.cycles() as f32 + base.phase();
            assert!((swings - expected).abs() <= expected * 0.01);
        }
        // A 200 ms hitch: one long tick bends no joint past its reach and
        // leaves nothing that isn't a number.
        let mut tail = Tail::new(8);
        for _ in 0..240 {
            tail.tick(&settings, 1.0 / 60.0, &wagging());
        }
        let bends = tail.tick(&settings, 0.2, &wagging());
        for bend in bends {
            assert!(bend.yaw.is_finite() && bend.yaw.abs() <= settings.limit * 1.25);
        }
    }

    #[test]
    fn an_hour_of_wagging_stays_in_reach() {
        let settings = TailSettings::default();
        let mut tail = Tail::new(8);
        let dt = 1.0 / 60.0;
        for step in 0..216_000u32 {
            let input = TailInput {
                turn_rate: ((step % 600) as f32 / 100.0 - 3.0).signum() * 1.5,
                vertical_accel: if step % 900 < 20 { -9.8 } else { 0.0 },
                wag: if step % 3_000 < 1_500 { 1.0 } else { 0.2 },
            };
            for bend in tail.tick(&settings, dt, &input) {
                assert!(bend.yaw.abs() <= settings.limit * 1.25);
                assert!(bend.pitch.abs() <= settings.limit * 1.25);
            }
        }
        let expected = 3_600.0 * settings.frequency;
        let swings = tail.cycles() as f32 + tail.phase();
        assert!((swings - expected).abs() <= expected * 0.01, "{swings}");
    }

    fn dog() -> Vec<Leg> {
        Leg::quadruped([
            Vec3::new(-0.12, -0.3, -0.25),
            Vec3::new(0.12, -0.3, -0.25),
            Vec3::new(-0.12, -0.3, 0.25),
            Vec3::new(0.12, -0.3, 0.25),
        ])
    }

    /// Walks a body straight ahead (-Z) at `speed` for `seconds` and gives
    /// each foot's world positions per tick, with whether it was down.
    fn walk(speed: f32, turn: f32, seconds: f32, dt: f32) -> (Gait, Vec<Vec<(Vec3, bool)>>) {
        let settings = GaitSettings::default();
        let mut gait = Gait::new(dog());
        let (mut at, mut yaw) = (Vec3::ZERO, 0.0f32);
        let mut feet = vec![Vec::new(); 4];
        for _ in 0..(seconds / dt).round() as usize {
            let steps = gait.tick(
                &settings,
                dt,
                &GaitInput {
                    speed,
                    turn_rate: turn,
                    ..Default::default()
                },
            );
            let facing = Quat::from_rotation_y(yaw);
            for (i, step) in steps.iter().enumerate() {
                feet[i].push((at + facing * step.foot, step.in_stance));
            }
            at += facing * Vec3::NEG_Z * speed * dt;
            yaw += turn * dt;
        }
        (gait, feet)
    }

    /// The most any foot moves in the world during one stretch down,
    /// skipping the first `settle` ticks.
    fn worst_slip(feet: &[Vec<(Vec3, bool)>], settle: usize) -> f32 {
        let mut worst = 0.0f32;
        for foot in feet {
            let mut start: Option<Vec3> = None;
            for &(at, down) in &foot[settle..] {
                match (down, start) {
                    (true, None) => start = Some(at),
                    (true, Some(from)) => worst = worst.max(at.distance(from)),
                    (false, _) => start = None,
                }
            }
        }
        worst
    }

    #[test]
    fn feet_stay_put_while_down_and_step_at_the_duty() {
        let settings = GaitSettings::default();
        for speed in [0.4, 0.8, 1.2, 2.0, -0.5] {
            let (_, feet) = walk(speed, 0.0, 8.0, 1.0 / 60.0);
            let slip = worst_slip(&feet, 240);
            assert!(slip <= 0.02, "{speed} m/s slips {slip}");
            // Each foot spends about the duty down.
            let down = feet[0][240..].iter().filter(|(_, d)| *d).count() as f32
                / (feet[0].len() - 240) as f32;
            let duty = if speed.abs() >= settings.trot_speed {
                0.5
            } else if speed.abs() <= settings.walk_speed {
                settings.duty
            } else {
                down
            };
            // Within a tick of the cycle at 60 Hz.
            assert!((down - duty).abs() < 0.06, "{speed} m/s down {down}");
            // A swinging foot lifts no higher than the lift.
            let highest = feet
                .iter()
                .flat_map(|f| f[240..].iter().map(|(at, _)| at.y + 0.3))
                .fold(0.0f32, f32::max);
            assert!(
                highest > 0.02 && highest <= settings.lift + 1e-4,
                "{highest}"
            );
        }
    }

    #[test]
    fn a_walk_steps_in_sequence_and_a_trot_in_diagonals() {
        let together = |feet: &[Vec<(Vec3, bool)>], a: usize, b: usize| {
            let same = feet[a][240..]
                .iter()
                .zip(&feet[b][240..])
                .filter(|(x, y)| x.1 == y.1)
                .count();
            same as f32 / (feet[a].len() - 240) as f32
        };
        let (_, trot) = walk(2.0, 0.0, 8.0, 1.0 / 60.0);
        // Left front with right hind, right front with left hind.
        assert!(together(&trot, 0, 3) > 0.98 && together(&trot, 1, 2) > 0.98);
        assert!(together(&trot, 0, 1) < 0.1);
        let (_, walking) = walk(0.6, 0.0, 8.0, 1.0 / 60.0);
        // At a walk no two feet lift together all the time.
        assert!(together(&walking, 0, 3) < 0.9);
        // The hind left lifts a quarter cycle before the front left.
        let lifts = |foot: &Vec<(Vec3, bool)>| -> Vec<usize> {
            foot.windows(2)
                .enumerate()
                .filter(|(i, w)| *i > 240 && w[0].1 && !w[1].1)
                .map(|(i, _)| i)
                .collect()
        };
        let (hind, front) = (lifts(&walking[2]), lifts(&walking[0]));
        let cycle = (front[2] - front[1]) as f32;
        let before = hind.iter().rev().find(|&&h| h <= front[2]).unwrap();
        let gap = (front[2] - before) as f32 / cycle;
        assert!(
            gap > 0.15 && gap < 0.35,
            "front trails hind by {gap} cycles"
        );
    }

    #[test]
    fn a_turn_in_place_steps_without_sliding_and_a_stop_stands_square() {
        let (_, feet) = walk(0.0, 1.5, 8.0, 1.0 / 60.0);
        assert!(worst_slip(&feet, 240) <= 0.02);
        assert!(
            feet[0][240..].iter().any(|(_, down)| !down),
            "never stepped"
        );
        let settings = GaitSettings::default();
        let mut gait = Gait::new(dog());
        for _ in 0..240 {
            gait.tick(
                &settings,
                1.0 / 60.0,
                &GaitInput {
                    speed: 1.0,
                    turn_rate: 0.0,
                    ..Default::default()
                },
            );
        }
        let mut steps = Vec::new();
        for _ in 0..240 {
            steps = gait.tick(&settings, 1.0 / 60.0, &GaitInput::default());
        }
        for (step, leg) in steps.iter().zip(gait.legs()) {
            assert!(step.in_stance && step.foot.distance(leg.rest) < 1e-3);
        }
    }

    #[test]
    fn a_stopping_pet_squares_its_feet_with_one_small_step_each() {
        let settings = GaitSettings::default();
        let mut gait = Gait::new(dog());
        let walking = GaitInput {
            speed: 0.6,
            ..Default::default()
        };
        for _ in 0..240 {
            gait.tick(&settings, 1.0 / 60.0, &walking);
        }
        let mut last = gait.pose(&settings);
        let mut highest = [0.0f32; 4];
        let mut phases = Vec::new();
        for _ in 0..240 {
            let steps = gait.tick(&settings, 1.0 / 60.0, &GaitInput::default());
            for (i, (step, leg)) in steps.iter().zip(gait.legs()).enumerate() {
                // Slowing down moves a foot fast, but never 3 m/s.
                let jump = step.foot.distance(last[i].foot);
                assert!(jump < 3.0 / 60.0, "foot {i} jumped {jump} m");
                highest[i] = highest[i].max(step.foot.y - leg.rest.y);
            }
            phases.push(gait.phase());
            last = steps;
        }
        // Most feet lift for their squaring step; one mid-step when the body
        // stopped may just land.
        let stepped = highest.iter().filter(|h| **h > settings.lift * 0.4).count();
        assert!(stepped >= 3, "squaring lifts {highest:?}");
        // Then it stands, its cycle no longer turning.
        let late = &phases[180..];
        assert!(late.iter().all(|p| *p == late[0]), "still cycling");
        for (step, leg) in last.iter().zip(gait.legs()) {
            assert!(step.in_stance && step.foot.distance(leg.rest) < 1e-3);
        }
    }

    #[test]
    fn the_cadence_keeps_time_at_any_tick_rate() {
        let (reference, _) = walk(1.0, 0.0, 30.0, 1.0 / 60.0);
        let expected = reference.cycles() as f32 + reference.phase();
        for dt in [1.0 / 30.0, 1.0 / 144.0] {
            let (gait, feet) = walk(1.0, 0.0, 30.0, dt);
            let cycles = gait.cycles() as f32 + gait.phase();
            assert!(
                (cycles - expected).abs() <= expected * 0.01,
                "{dt}: {cycles}"
            );
            assert!(worst_slip(&feet, (4.0 / dt) as usize) <= 0.02);
        }
    }

    #[test]
    fn a_pet_walks_up_a_slope_and_a_step_on_the_same_foot_plants() {
        use crate::foot_plant::{self as plant, FootInput, FootPlanter, GroundHit, PlantSettings};
        let slope = 20f32.to_radians().tan();
        let ground = |x: f32, z: f32| {
            let _ = x;
            (-z).max(0.0) * slope + if z < -2.0 { 0.15 } else { 0.0 }
        };
        let settings = GaitSettings::default();
        let plants = PlantSettings {
            foot_height: 0.0,
            ..Default::default()
        };
        let mut gait = Gait::new(dog());
        let mut planter = FootPlanter::new(4);
        let dt = 1.0 / 60.0;
        let mut z = 1.0f32;
        let mut held: Vec<Option<plant::Vec3>> = vec![None; 4];
        let (mut planted_ticks, mut ticks) = (0usize, 0usize);
        for tick in 0..(6.0 / dt) as usize {
            // The body speeds up the way a motor would, then holds.
            let speed = (tick as f32 * dt * 2.0).min(0.8);
            if tick == 60 {
                planter.take_releases();
            }
            let steps = gait.tick(
                &settings,
                dt,
                &GaitInput {
                    speed,
                    turn_rate: 0.0,
                    ..Default::default()
                },
            );
            let body = Vec3::new(0.0, ground(0.0, z) + 0.3, z);
            let inputs: Vec<FootInput> = steps
                .iter()
                .zip(gait.legs())
                .map(|(step, leg)| {
                    let (x, fz) = (body.x + step.foot.x, body.z + step.foot.z);
                    let floor = ground(x, fz);
                    let animated = Vec3::new(x, floor + (step.foot.y - leg.rest.y), fz);
                    FootInput {
                        animated: plant::Vec3::from_array(animated.to_array()),
                        in_stance: step.in_stance,
                        ground: Some(GroundHit {
                            point: plant::Vec3::new(x, floor, fz),
                            normal: plant::Vec3::Y,
                            support: plant::Support::WORLD,
                        }),
                    }
                })
                .collect();
            let out = planter.tick(
                &plants,
                dt,
                plant::Vec3::from_array(body.to_array()),
                plant::Vec3::Y,
                true,
                &inputs,
                &|_| Some(plant::Affine3A::IDENTITY),
            );
            for (i, foot) in out.iter().enumerate() {
                ticks += 1;
                // No foot that is down sinks into the ground under it. (A
                // foot easing off its last plant can clip a step's corner
                // mid-swing; the planter's ease does that with clips too.)
                let floor = ground(foot.target.x, foot.target.z);
                assert!(
                    !inputs[i].in_stance || foot.target.y >= floor - 0.01,
                    "foot {i} at {}",
                    foot.target
                );
                if foot.planted {
                    planted_ticks += 1;
                    // A planted foot holds still in the world.
                    if let Some(at) = held[i]
                        && tick >= 60
                    {
                        assert!(at.distance(foot.target) <= 0.02, "foot {i} at z {z}");
                    }
                    held[i] = Some(foot.target);
                } else {
                    held[i] = None;
                }
            }
            z -= speed * dt;
        }
        assert!(z < -2.5, "the walk crossed the step");
        let share = planted_ticks as f32 / ticks as f32;
        assert!(share > 0.5, "feet planted {share} of the time");
        // Feet only let go by lifting, never by being dragged off.
        for (_, why) in planter.take_releases() {
            assert_eq!(why, plant::Release::Lifted);
        }
    }

    #[test]
    fn nonsense_input_leaves_a_still_tail() {
        let mut tail = Tail::new(4);
        let input = TailInput {
            turn_rate: f32::NAN,
            vertical_accel: f32::INFINITY,
            wag: f32::NAN,
        };
        for bend in tail.tick(&TailSettings::default(), 1.0 / 60.0, &input) {
            assert!(bend.yaw.is_finite() && bend.pitch.is_finite());
        }
        assert!(
            Tail::new(0)
                .tick(&TailSettings::default(), 0.1, &input)
                .is_empty()
        );
    }

    fn flying(speed: f32, turn: f32, climb: f32) -> FlightInput {
        FlightInput {
            speed,
            turn_rate: turn,
            climb,
            effort: 1.0,
            airborne: true,
        }
    }

    #[test]
    fn wings_flap_about_the_glide_and_the_tips_trail() {
        let settings = FlightSettings::default();
        let mut flight = Flight::new();
        let dt = 1.0 / 240.0;
        for _ in 0..240 {
            flight.tick(&settings, dt, &flying(4.0, 0.0, 0.0));
        }
        let (mut low, mut high) = (f32::MAX, f32::MIN);
        let (mut shoulder_peak, mut tip_peak) = ((f32::MIN, 0.0f32), (f32::MIN, 0.0f32));
        // A little over one flap.
        for _ in 0..100 {
            let pose = flight.tick(&settings, dt, &flying(4.0, 0.0, 0.0));
            let at = flight.phase();
            low = low.min(pose.shoulder.raise);
            high = high.max(pose.shoulder.raise);
            if pose.shoulder.raise > shoulder_peak.0 {
                shoulder_peak = (pose.shoulder.raise, at);
            }
            if pose.tip.raise > tip_peak.0 {
                tip_peak = (pose.tip.raise, at);
            }
        }
        let (g, a) = (settings.glide, settings.flap);
        assert!(
            (high - (g + a)).abs() < 0.02 && (low - (g - a)).abs() < 0.02,
            "{low}..{high}"
        );
        // The tip peaks after the shoulder, less than half a flap behind.
        let behind = (tip_peak.1 - shoulder_peak.1).rem_euclid(1.0);
        assert!(
            behind > 0.05 && behind < 0.5,
            "tip {behind} of a flap behind"
        );
        assert!(tip_peak.0 > 0.2, "tip swings: {}", tip_peak.0);
    }

    #[test]
    fn a_perched_creature_folds_its_wings_and_holds_still() {
        let settings = FlightSettings::default();
        let mut flight = Flight::new();
        let dt = 1.0 / 60.0;
        for _ in 0..120 {
            flight.tick(&settings, dt, &flying(4.0, 1.0, 1.0));
        }
        let landed = FlightInput {
            effort: 1.0,
            ..Default::default()
        };
        for _ in 0..90 {
            flight.tick(&settings, dt, &landed);
        }
        let held = flight.pose(&settings);
        for _ in 0..60 {
            let pose = flight.tick(&settings, dt, &landed);
            for (a, b) in [
                (pose.shoulder.raise, held.shoulder.raise),
                (pose.tip.raise, held.tip.raise),
                (pose.tip.sweep, held.tip.sweep),
                (pose.bank, held.bank),
            ] {
                assert!((a - b).abs() < 2e-3, "{a} moved from {b}");
            }
        }
        assert!(held.shoulder.raise.abs() < 0.02 && held.tip.raise.abs() < 0.02);
        assert!((held.shoulder.sweep - settings.fold).abs() < 0.02);
        assert!(held.bank.abs() < 0.01 && held.pitch.abs() < 0.01);
        // A fresh creature starts that way too.
        let fresh = Flight::new().pose(&settings);
        assert!((fresh.shoulder.sweep - settings.fold).abs() < 1e-6);
    }

    #[test]
    fn the_body_banks_into_a_turn_and_pitches_to_climb() {
        let settings = FlightSettings::default();
        let lean = |input: FlightInput| {
            let mut flight = Flight::new();
            for _ in 0..180 {
                flight.tick(&settings, 1.0 / 60.0, &input);
            }
            flight.pose(&settings)
        };
        // A coordinated turn at 4 m/s and 1 rad/s leans atan(4 / 9.81).
        let left = lean(flying(4.0, 1.0, 0.0));
        assert!(
            (left.bank - (4.0f32 / 9.81).atan()).abs() < 0.02,
            "{}",
            left.bank
        );
        let right = lean(flying(4.0, -1.0, 0.0));
        assert!((right.bank + left.bank).abs() < 1e-4);
        assert!(lean(flying(20.0, 3.0, 0.0)).bank <= settings.max_bank + 1e-4);
        let up = lean(flying(4.0, 0.0, 2.0));
        assert!((up.pitch - 0.5f32.atan()).abs() < 0.02, "{}", up.pitch);
        assert!(lean(flying(4.0, 0.0, -2.0)).pitch < -0.4);
        // A left bank dips the left side and nose up lifts the front.
        let (up_axis, forward) = (Vec3::Y, Vec3::NEG_Z);
        let left_side = left.lean(up_axis, forward) * Vec3::NEG_X;
        assert!(left_side.y < -0.3, "left side {left_side}");
        let nose = up.lean(up_axis, forward) * forward;
        assert!(nose.y > 0.3, "nose {nose}");
    }

    #[test]
    fn either_wing_lifts_and_sweeps_back_the_same_way() {
        let (up, forward) = (Vec3::Y, Vec3::NEG_Z);
        for out in [Vec3::NEG_X, Vec3::X] {
            let raised = WingBend {
                raise: 0.5,
                sweep: 0.0,
            }
            .rotation(up, forward, out)
                * out;
            assert!(raised.y > 0.4 && raised.dot(out) > 0.8, "{raised}");
            let swept = WingBend {
                raise: 0.0,
                sweep: 0.5,
            }
            .rotation(up, forward, out)
                * out;
            assert!(swept.z > 0.4 && swept.y.abs() < 1e-5, "{swept}");
        }
    }

    #[test]
    fn flaps_keep_time_at_any_tick_rate_and_through_hitches() {
        let settings = FlightSettings::default();
        let run = |dt: f32, hitch: bool| {
            let mut flight = Flight::new();
            let mut t = 0.0f32;
            let mut ticks = 0u32;
            while t < 60.0 {
                let step = if hitch && ticks % 600 == 599 { 0.2 } else { dt };
                flight.tick(&settings, step, &flying(4.0, 0.3, 0.0));
                t += step;
                ticks += 1;
            }
            flight.cycles() as f32 + flight.phase()
        };
        let reference = run(1.0 / 240.0, false);
        for (dt, hitch) in [(1.0 / 30.0, false), (1.0 / 60.0, true), (1.0 / 144.0, true)] {
            let cycles = run(dt, hitch);
            assert!(
                (cycles - reference).abs() / reference < 0.01,
                "{cycles} flaps against {reference}"
            );
        }
    }

    #[test]
    fn an_hour_of_flight_and_nonsense_stay_in_reach() {
        let settings = FlightSettings::default();
        let mut flight = Flight::new();
        let reach = settings.flap + settings.glide + settings.fold + 1e-3;
        for tick in 0..216_000u32 {
            let input = match tick % 7_200 {
                0..=5_399 => flying(
                    4.0 + (tick as f32 * 0.01).sin(),
                    (tick as f32 * 0.003).sin(),
                    (tick as f32 * 0.002).cos(),
                ),
                _ => FlightInput::default(),
            };
            let pose = flight.tick(&settings, 1.0 / 60.0, &input);
            for v in [
                pose.shoulder.raise,
                pose.shoulder.sweep,
                pose.tip.raise,
                pose.tip.sweep,
            ] {
                assert!(v.is_finite() && v.abs() <= reach, "tick {tick}: {v}");
            }
            assert!(pose.bank.abs() <= settings.max_bank + 1e-3);
        }
        let pose = flight.tick(
            &settings,
            f32::NAN,
            &FlightInput {
                speed: f32::NAN,
                turn_rate: f32::INFINITY,
                climb: f32::NAN,
                effort: f32::NAN,
                airborne: true,
            },
        );
        for v in [pose.bank, pose.pitch, pose.shoulder.raise, pose.tip.raise] {
            assert!(v.is_finite(), "{pose:?}");
        }
    }

    /// Linear blend skinning the way a GPU skin does it: each joint's world
    /// matrix times its inverse bind matrix, blended by weight.
    fn skin(
        worlds: &[glam::Affine3A],
        binds: &[glam::Affine3A],
        rest: Vec3,
        weights: &[(usize, f32)],
    ) -> Vec3 {
        weights.iter().fold(Vec3::ZERO, |sum, &(joint, weight)| {
            sum + (worlds[joint] * binds[joint]).transform_point3(rest) * weight
        })
    }

    /// A chain's joints as a skin sees them: local transforms (the bend
    /// each joint adds on top of its parent's, along a rest segment)
    /// multiplied down from the root, the way a scene graph propagates.
    fn chain_worlds(root: Vec3, segment: Vec3, turns: &[Quat]) -> Vec<glam::Affine3A> {
        let mut worlds: Vec<glam::Affine3A> = Vec::with_capacity(turns.len());
        let mut above = Quat::IDENTITY;
        for (i, turn) in turns.iter().enumerate() {
            // The host turns each joint in the body's frame on top of the
            // joints before it, so its own share is that turn seen from its
            // parent.
            let world = *turn * above;
            let local = glam::Affine3A::from_rotation_translation(
                above.inverse() * world,
                if i == 0 { root } else { segment },
            );
            let parent = worlds.last().copied().unwrap_or(glam::Affine3A::IDENTITY);
            worlds.push(parent * local);
            above = world;
        }
        worlds
    }

    #[test]
    fn a_skinned_tail_and_wing_bend_their_vertices_where_their_bones_go() {
        let segment = Vec3::new(0.0, 0.0, 0.1);
        let root = Vec3::new(0.0, 0.5, 0.3);
        let joints = 8;
        let rest_worlds = chain_worlds(root, segment, &vec![Quat::IDENTITY; joints]);
        let binds: Vec<glam::Affine3A> = rest_worlds.iter().map(|w| w.inverse()).collect();
        let radius = 0.03;
        let tail_settings = TailSettings::default();
        let mut tail = Tail::new(joints);
        let mut last: Option<Vec<Vec3>> = None;
        let mut worst = 0.0f32;
        for tick in 0..3_600 {
            let bends = tail.tick(
                &tail_settings,
                1.0 / 60.0,
                &TailInput {
                    turn_rate: (tick as f32 * 0.01).sin() * 2.0,
                    vertical_accel: (tick as f32 * 0.013).cos() * 9.0,
                    wag: 1.0,
                },
            );
            let turns: Vec<Quat> = bends
                .iter()
                .map(|bend| bend.rotation(Vec3::Y, Vec3::Z))
                .collect();
            let worlds = chain_worlds(root, segment, &turns);
            // The independent answer: each joint where the segments before
            // it put it, each turned by every turn up to its own.
            let mut at = root;
            let mut turned = Quat::IDENTITY;
            let mut fk = Vec::with_capacity(joints);
            for turn in &turns {
                turned = *turn * turned;
                fk.push((at, turned));
                at += turned * segment;
            }
            let mut skinned = Vec::new();
            for j in 0..joints {
                // A ring of rigid vertices halfway along each segment.
                for k in 0..4 {
                    let angle = k as f32 * std::f32::consts::FRAC_PI_2;
                    let offset = Vec3::new(angle.cos() * radius, angle.sin() * radius, 0.05);
                    let rest = rest_worlds[j].transform_point3(offset);
                    let got = skin(&worlds, &binds, rest, &[(j, 1.0)]);
                    let want = fk[j].0 + fk[j].1 * offset;
                    assert!(
                        got.distance(want) < 1e-3,
                        "tick {tick} joint {j}: skin {got}, bones {want}"
                    );
                    skinned.push(got);
                }
                // A ring blended half and half across the joint into this
                // one: it stays round the joint, pinched by no more than
                // half the bend between the two.
                if j > 0 {
                    for k in 0..4 {
                        let angle = k as f32 * std::f32::consts::FRAC_PI_2;
                        let offset = Vec3::new(angle.cos() * radius, angle.sin() * radius, 0.0);
                        let rest = rest_worlds[j].transform_point3(offset);
                        let got = skin(&worlds, &binds, rest, &[(j - 1, 0.5), (j, 0.5)]);
                        let from_joint = got.distance(fk[j].0);
                        let bend = fk[j - 1].1.angle_between(fk[j].1);
                        assert!(
                            from_joint <= radius + 1e-4
                                && from_joint >= radius * (bend / 2.0).cos() - 1e-3,
                            "tick {tick} joint {j}: {from_joint} from the joint at {bend} rad"
                        );
                        skinned.push(got);
                    }
                }
            }
            if let Some(last) = &last {
                for (a, b) in last.iter().zip(&skinned) {
                    worst = worst.max(a.distance(*b));
                }
            }
            last = Some(skinned);
        }
        // No skinned vertex jumps between ticks.
        assert!(worst < 0.02, "a vertex moved {worst} m in one tick");

        // A wing of two 0.12 m bones out to the left, the same way.
        let (up, forward, out) = (Vec3::Y, Vec3::NEG_Z, Vec3::NEG_X);
        let segment = out * 0.12;
        let shoulder = Vec3::new(-0.05, 0.0, 0.0);
        let rest_worlds = chain_worlds(shoulder, segment, &[Quat::IDENTITY; 2]);
        let binds: Vec<glam::Affine3A> = rest_worlds.iter().map(|w| w.inverse()).collect();
        let settings = FlightSettings::default();
        let mut flight = Flight::new();
        let flying = FlightInput {
            speed: 4.0,
            turn_rate: 0.5,
            climb: 0.5,
            effort: 1.0,
            airborne: true,
        };
        for tick in 0..600 {
            let pose = flight.tick(&settings, 1.0 / 60.0, &flying);
            let turns = [
                pose.shoulder.rotation(up, forward, out),
                pose.tip.rotation(up, forward, out),
            ];
            let worlds = chain_worlds(shoulder, segment, &turns);
            let first = turns[0];
            let both = turns[1] * turns[0];
            let elbow = shoulder + first * segment;
            for (j, (at, turned)) in [(shoulder, first), (elbow, both)].into_iter().enumerate() {
                let offset = Vec3::new(-0.06, 0.0, 0.02);
                let rest = rest_worlds[j].transform_point3(offset);
                let got = skin(&worlds, &binds, rest, &[(j, 1.0)]);
                let want = at + turned * offset;
                assert!(
                    got.distance(want) < 1e-3,
                    "tick {tick} bone {j}: {got} {want}"
                );
            }
        }
    }

    /// Each foot's world positions per tick, with whether it was down.
    type Feet = Vec<Vec<(Vec3, bool)>>;

    /// A standing dog shoved to its right at `push` m/s for 0.4 s, then left
    /// alone: the body's lateral position and the feet's world positions per
    /// tick, with the lean the shove gave.
    fn shoved(push: f32, dt: f32) -> (Vec<f32>, Feet, Vec<LeanPose>) {
        let settings = GaitSettings::default();
        let mut gait = Gait::new(dog());
        let mut lean = Lean::default();
        let (mut x, mut last) = (0.0f32, 0.0f32);
        let (mut body, mut feet, mut leans) = (Vec::new(), vec![Vec::new(); 4], Vec::new());
        let ticks = (4.0 / dt).round() as usize;
        for tick in 0..ticks {
            let t = tick as f32 * dt;
            let side = if t < 0.4 { push } else { 0.0 };
            let steps = gait.tick(
                &settings,
                dt,
                &GaitInput {
                    side,
                    ..Default::default()
                },
            );
            leans.push(lean.tick(&LeanSettings::default(), dt, Vec3::X * (side - last) / dt));
            last = side;
            for (i, step) in steps.iter().enumerate() {
                feet[i].push((Vec3::X * x + step.foot, step.in_stance));
            }
            body.push(x);
            x += side * dt;
        }
        (body, feet, leans)
    }

    #[test]
    fn a_shoved_pet_steps_sideways_under_itself_and_stands_square() {
        let rests = dog();
        let (body, feet, _) = shoved(0.8, 1.0 / 60.0);
        let moved = *body.last().unwrap();
        assert!((moved - 0.32).abs() < 0.01, "shoved {moved} m");
        // Some foot lifts and comes down further right: it stepped, not slid.
        let stepped = feet.iter().any(|foot| {
            foot.iter().any(|(_, down)| !down) && foot.last().unwrap().0.x - foot[0].0.x > 0.15
        });
        assert!(stepped, "no foot stepped toward the shove");
        // No foot jumps between ticks.
        for foot in &feet {
            for pair in foot.windows(2) {
                let jump = pair[1].0.distance(pair[0].0);
                // A swinging foot moves fast, but never 3 m/s.
                assert!(jump < 3.0 / 60.0, "a foot jumped {jump} m");
            }
        }
        // Three seconds on it stands square under the body again.
        for (i, foot) in feet.iter().enumerate() {
            let (at, down) = *foot.last().unwrap();
            let rest = Vec3::X * moved + rests[i].rest;
            assert!(down, "foot {i} still up");
            assert!(at.distance(rest) < 0.02, "foot {i} at {at}, rest {rest}");
        }
    }

    #[test]
    fn a_shove_tips_the_body_then_it_rocks_back_upright() {
        let settings = LeanSettings::default();
        let mut peaks = Vec::new();
        for dt in [1.0 / 30.0, 1.0 / 60.0, 1.0 / 144.0] {
            let (_, _, leans) = shoved(0.8, dt);
            let peak = leans.iter().map(|l| l.right).fold(0.0f32, f32::max);
            // Tips the way it was shoved, never past the most it may.
            assert!(peak > 0.05 && peak <= settings.max, "peak {peak} at {dt}");
            assert!(leans.iter().all(|l| l.forward.abs() < 1e-6));
            // Upright again two seconds after the shove stops.
            let after = (2.4 / dt).round() as usize;
            let late = leans[after..]
                .iter()
                .map(|l| l.right.abs())
                .fold(0.0, f32::max);
            assert!(late < 0.01, "still tipped {late} at {dt}");
            peaks.push(peak);
        }
        // The tick rate changes the sway by less than 10%.
        let (lo, hi) = peaks
            .iter()
            .fold((f32::MAX, 0.0f32), |(lo, hi), &p| (lo.min(p), hi.max(p)));
        assert!(hi / lo < 1.1, "peaks {peaks:?}");
    }

    #[test]
    fn a_hard_shove_tips_no_further_and_nonsense_leaves_it_upright() {
        let settings = LeanSettings::default();
        let mut lean = Lean::default();
        for _ in 0..30 {
            let pose = lean.tick(&settings, 1.0 / 60.0, Vec3::new(500.0, 0.0, -500.0));
            assert!(pose.right <= settings.max && pose.forward <= settings.max);
        }
        // Speeding up forward tips the top forward.
        assert!(lean.pose(&settings).forward > 0.0);
        let mut lean = Lean::default();
        for accel in [f32::NAN, f32::INFINITY, -f32::INFINITY] {
            let pose = lean.tick(&settings, f32::NAN, Vec3::splat(accel));
            assert!(pose.right.is_finite() && pose.forward.is_finite());
            let pose = lean.tick(&settings, 1.0 / 60.0, Vec3::splat(accel));
            assert!(pose.right.abs() < 1e-6 && pose.forward.abs() < 1e-6);
        }
        assert!(
            LeanPose::default()
                .rotation()
                .abs_diff_eq(Quat::IDENTITY, 1e-6)
        );
        // Tipping right moves the top toward +X; forward toward -Z.
        let top = LeanPose {
            right: 0.3,
            forward: 0.0,
        }
        .rotation()
            * Vec3::Y;
        assert!(top.x > 0.25 && top.z.abs() < 1e-6, "{top}");
        let top = LeanPose {
            right: 0.0,
            forward: 0.3,
        }
        .rotation()
            * Vec3::Y;
        assert!(top.z < -0.25 && top.x.abs() < 1e-6, "{top}");
    }
}

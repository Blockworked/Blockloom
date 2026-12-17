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
        let dt = dt.clamp(0.0, MAX_STEP);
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
        let dt = dt.clamp(0.0, MAX_STEP);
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
/// while it is up. The output is what an animation would give the foot
/// planter, so contacts and leg IK stay the same ones the clips use.
#[derive(Debug, Clone, Default)]
pub struct Gait {
    legs: Vec<Leg>,
    phase: f64,
    cycles: u64,
    speed: Spring,
    turn: Spring,
}

impl Gait {
    pub fn new(legs: Vec<Leg>) -> Self {
        Gait {
            legs,
            ..Default::default()
        }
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

    /// The step length, rotation per stance, duty and cycle rate the
    /// smoothed speed asks for.
    fn shape(&self, settings: &GaitSettings) -> (f32, f32, f32, f32, f32) {
        let (v, w) = (self.speed.value, self.turn.value);
        let reach = self
            .legs
            .iter()
            .map(|leg| Vec3::new(leg.rest.x, 0.0, leg.rest.z).length())
            .sum::<f32>()
            / self.legs.len().max(1) as f32;
        // Turning in place still steps: the feet's own sweep is the pace.
        let pace = v.abs().max(w.abs() * reach);
        let walk = settings.walk_speed.max(1e-3);
        let trot = smoothstep(walk, settings.trot_speed.max(walk + 1e-3), pace);
        let duty = settings.duty.clamp(0.2, 0.9) * (1.0 - trot) + 0.5 * trot;
        let full = settings.stride.max(1e-3);
        let length = full * (pace / walk).min(1.0).sqrt();
        if pace < 1e-3 || length < 1e-4 {
            return (0.0, 0.0, duty, 0.0, trot);
        }
        let rate = pace * duty / length;
        let stance = duty / rate;
        (v * stance, w * stance, duty, rate, trot)
    }

    /// Advances one simulation tick of `dt` seconds.
    pub fn tick(&mut self, settings: &GaitSettings, dt: f32, input: &GaitInput) -> Vec<Step> {
        let dt = dt.clamp(0.0, MAX_STEP);
        self.speed
            .step(finite(input.speed), settings.response, 1.0, dt);
        self.turn
            .step(finite(input.turn_rate), settings.response, 1.0, dt);
        let (_, _, _, rate, _) = self.shape(settings);
        self.phase += f64::from(rate) * f64::from(dt);
        if self.phase >= 1.0 {
            self.cycles += self.phase.floor() as u64;
            self.phase = self.phase.fract();
        }
        self.pose(settings)
    }

    /// The feet the last tick left, advancing nothing.
    pub fn pose(&self, settings: &GaitSettings) -> Vec<Step> {
        let (length, sweep, duty, _, trot) = self.shape(settings);
        let forward = Vec3::NEG_Z;
        let full = settings.stride.max(1e-3);
        self.legs
            .iter()
            .map(|leg| {
                let offset = leg.walk + (leg.trot - leg.walk) * trot;
                let p = (self.phase as f32 - offset).rem_euclid(1.0);
                if length.abs() < 1e-4 && sweep.abs() < 1e-5 {
                    return Step {
                        foot: leg.rest,
                        in_stance: true,
                    };
                }
                let (along, up, down) = if p < duty {
                    (0.5 - p / duty, 0.0, true)
                } else {
                    let q = (p - duty) / (1.0 - duty);
                    let height = settings.lift * (length.abs() / full).max(sweep.abs()).min(1.0);
                    (
                        -0.5 + q * q * (3.0 - 2.0 * q),
                        height * (std::f32::consts::PI * q).sin(),
                        false,
                    )
                };
                let turned = Quat::from_rotation_y(sweep * along) * leg.rest;
                Step {
                    foot: turned + forward * (length * along) + Vec3::Y * up,
                    in_stance: down,
                }
            })
            .collect()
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
}

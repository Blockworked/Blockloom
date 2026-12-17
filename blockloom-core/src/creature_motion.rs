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

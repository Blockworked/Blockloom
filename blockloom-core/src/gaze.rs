//! Looking at something with a head and, when a model has them, eyes. The
//! eyes get there first and hold the target while the head catches up, the
//! way people shift their gaze (Andrist, Pejsa, Mutlu and Gleicher, "A
//! Head-Eye Coordination Model for Animating Gaze Shifts", 2012). Everything
//! is a direction in the body's own frame, where -Z is ahead and +Y up, so
//! any renderer can use it.

use crate::settle::Settle;
use glam::{Quat, Vec3};

const AHEAD: Vec3 = Vec3::NEG_Z;

/// How fast a head settles on a new target, and an eye: the head takes about
/// 0.3 s, the eye 0.1 s.
const HEAD_RATE: f32 = 18.0;
const EYE_RATE: f32 = 60.0;

/// A goal that turns further than this in one step jumped: something passed
/// behind, or the target was put somewhere else. In radians.
const JUMP: f32 = 0.35;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GazeSettings {
    /// The most the head turns from the body's facing, in radians.
    pub head_limit: f32,
    /// The most an eye turns from the head's facing, in radians.
    pub eye_limit: f32,
    /// How much of the turn the head does when there are eyes, 0 to 1.
    pub head_share: f32,
}

impl GazeSettings {
    pub fn of(ik: &crate::animation::ModelIk) -> Self {
        Self {
            head_limit: ik.look_limit.to_radians(),
            eye_limit: ik.eye_limit.to_radians(),
            head_share: ik.head_share,
        }
    }
}

/// One thing that turns: a head or an eye.
#[derive(Debug, Clone, Copy, Default)]
struct Turning {
    settle: Settle,
    /// Where it aimed last, before settling.
    goal: Option<Vec3>,
}

impl Turning {
    /// One frame toward `goal`. `limit` is set while it looks at something;
    /// `animated` is where it starts from the first time.
    fn step(
        &mut self,
        goal: Vec3,
        animated: Vec3,
        limit: Option<f32>,
        (dt, rate): (f32, f32),
        changed: bool,
    ) -> Vec3 {
        let was = self.goal.replace(goal).unwrap_or(animated);
        // An animation may jump as it likes.
        if changed || (limit.is_some() && was.distance(goal) > JUMP) {
            self.settle.jump(was, goal);
        }
        let at = goal + self.settle.tick(dt, rate);
        match limit {
            Some(limit) => at.clamp_length_max(limit),
            None => at,
        }
    }
}

/// Where a model's head and eyes are turning.
#[derive(Debug, Clone, Default)]
pub struct Gaze {
    head: Turning,
    eyes: [Turning; 2],
    looking: bool,
    changed: bool,
}

/// The turn from straight ahead to `dir`, as its axis times its angle.
fn swing(dir: Vec3) -> Vec3 {
    let Some(dir) = dir.try_normalize() else {
        return Vec3::ZERO;
    };
    let axis = AHEAD.cross(dir);
    let angle = AHEAD.angle_between(dir);
    match axis.try_normalize() {
        Some(axis) => axis * angle,
        // Straight behind: round the side, never over the top.
        None if angle > 1.0 => Vec3::Y * angle,
        None => Vec3::ZERO,
    }
}

fn unswing(turn: Vec3) -> Quat {
    Quat::from_scaled_axis(turn)
}

impl Gaze {
    /// Nothing to do: looking at nothing, and settled.
    pub fn is_resting(&self) -> bool {
        !self.looking
            && [&self.head, &self.eyes[0], &self.eyes[1]]
                .iter()
                .all(|part| part.settle.is_done())
    }

    /// Turns the head for this frame and answers which way it faces now.
    /// `animated` is where the animation has it facing and `to` the way to
    /// the target from it. `new_target` says that what it looks at changed.
    pub fn head(
        &mut self,
        settings: &GazeSettings,
        dt: f32,
        animated: Vec3,
        to: Option<Vec3>,
        new_target: bool,
        has_eyes: bool,
    ) -> Vec3 {
        self.changed = new_target || self.looking != to.is_some();
        self.looking = to.is_some();
        let animated = swing(animated);
        let goal = match to {
            None => animated,
            Some(to) => {
                let rest = swing(to) - animated;
                // The head does its share, and whatever the eyes can't reach.
                let share = if has_eyes {
                    let needed = 1.0 - settings.eye_limit / rest.length().max(1e-4);
                    settings.head_share.max(needed).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                (animated + rest * share).clamp_length_max(settings.head_limit)
            }
        };
        let limit = to.map(|_| settings.head_limit);
        let at = self
            .head
            .step(goal, animated, limit, (dt, HEAD_RATE), self.changed);
        unswing(at) * AHEAD
    }

    /// Turns one eye (0 left, 1 right), after the head. `head` is what
    /// [`Gaze::head`] answered; the rest is as it was there, from the eye.
    pub fn eye(
        &mut self,
        eye: usize,
        settings: &GazeSettings,
        dt: f32,
        head: Vec3,
        animated: Vec3,
        to: Option<Vec3>,
    ) -> Vec3 {
        let head = unswing(swing(head));
        let limit = to.map(|_| settings.eye_limit);
        let animated = swing(head.inverse() * animated);
        let goal = match (to, limit) {
            (Some(to), Some(limit)) => swing(head.inverse() * to).clamp_length_max(limit),
            _ => animated,
        };
        let at = self.eyes[eye].step(goal, animated, limit, (dt, EYE_RATE), self.changed);
        head * unswing(at) * AHEAD
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn settings() -> GazeSettings {
        GazeSettings {
            head_limit: 70f32.to_radians(),
            eye_limit: 30f32.to_radians(),
            head_share: 0.7,
        }
    }

    fn dir(yaw: f32, pitch: f32) -> Vec3 {
        Quat::from_rotation_y(yaw.to_radians()) * Quat::from_rotation_x(pitch.to_radians()) * AHEAD
    }

    fn off(a: Vec3, b: Vec3) -> f32 {
        a.angle_between(b).to_degrees()
    }

    /// One frame of a head and one eye at the same place.
    fn frame(gaze: &mut Gaze, to: Option<Vec3>, new: bool, dt: f32) -> (Vec3, Vec3) {
        let head = gaze.head(&settings(), dt, AHEAD, to, new, true);
        (head, gaze.eye(0, &settings(), dt, head, head, to))
    }

    #[test]
    fn eyes_lead_then_hold_the_target_while_the_head_follows() {
        for yaw in [15.0, -40.0, 70.0, 95.0] {
            let to = dir(yaw, 10.0);
            let mut gaze = Gaze::default();
            frame(&mut gaze, None, false, DT);
            let mut led = false;
            for i in 1..=60 {
                let (head, eye) = frame(&mut gaze, Some(to), false, DT);
                led |= off(eye, AHEAD) > off(head, AHEAD) + 5.0;
                assert!(off(head, AHEAD) <= 70.01, "head past its limit");
                assert!(off(eye, head) <= 30.01, "eye past its limit");
                if i as f32 * DT >= 0.3 {
                    assert!(off(eye, to) < 2.0, "{yaw}: off by {} at {i}", off(eye, to));
                }
            }
            assert!(led, "{yaw}: the eye never led");
        }
    }

    #[test]
    fn a_moving_target_is_not_trailed() {
        let mut gaze = Gaze::default();
        for i in 0..180 {
            let to = dir((i as f32 * DT * 2.0).sin() * 60.0, 0.0);
            let head = gaze.head(&settings(), DT, AHEAD, Some(to), false, false);
            if i > 30 {
                assert!(off(head, to) < 0.1, "head off by {}", off(head, to));
            }
        }
    }

    #[test]
    fn a_target_passing_behind_swings_the_head_round_the_front() {
        let mut gaze = Gaze::default();
        for _ in 0..60 {
            frame(&mut gaze, Some(dir(170.0, 0.0)), false, DT);
        }
        let mut last = frame(&mut gaze, Some(dir(170.0, 0.0)), false, DT).0;
        assert!((off(last, AHEAD) - 70.0).abs() < 0.1 && last.x < 0.0);
        let mut ahead = false;
        for _ in 0..60 {
            let (head, _) = frame(&mut gaze, Some(dir(-170.0, 0.0)), false, DT);
            assert!(off(head, last) < 20.0, "snapped {}", off(head, last));
            ahead |= off(head, AHEAD) < 15.0;
            last = head;
        }
        assert!(ahead && last.x > 0.0 && (off(last, AHEAD) - 70.0).abs() < 0.1);
    }

    #[test]
    fn changing_and_stopping_never_snap_and_end_at_the_animation() {
        let mut gaze = Gaze::default();
        let animated = dir(0.0, -10.0);
        let mut last = animated;
        let mut step = |gaze: &mut Gaze, to: Option<Vec3>, new: bool| {
            let head = gaze.head(&settings(), DT, animated, to, new, false);
            assert!(off(head, last) < 12.0, "snapped {}", off(head, last));
            last = head;
            head
        };
        step(&mut gaze, None, false);
        for i in 0..30 {
            step(&mut gaze, Some(dir(60.0, 0.0)), i == 0);
        }
        for i in 0..30 {
            // Close enough to the last that only `new` tells them apart.
            step(&mut gaze, Some(dir(45.0, 5.0)), i == 0);
        }
        for _ in 0..60 {
            step(&mut gaze, None, false);
        }
        assert!(off(last, animated) < 1e-2 && gaze.is_resting());
    }

    #[test]
    fn it_looks_the_same_at_any_frame_rate() {
        let after = |fps: usize| {
            let mut gaze = Gaze::default();
            let dt = 1.0 / fps as f32;
            frame(&mut gaze, None, false, dt);
            let mut out = Vec3::ZERO;
            for _ in 0..fps / 10 {
                out = frame(&mut gaze, Some(dir(50.0, 0.0)), false, dt).0;
            }
            out
        };
        for fps in [30, 120, 240] {
            assert!(off(after(fps), after(60)) < 0.05, "{fps} fps");
        }
    }
}

//! Changes of mind without a snap. A pose fix always aims at where it should
//! be now; when that jumps (a new target, or letting go) the jump is kept as
//! an offset that settles to nothing on a critically damped spring. What it
//! follows may move meanwhile and is never trailed. The spring is solved
//! exactly, so how long a frame takes changes nothing.

use glam::{Quat, Vec3};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Settle {
    offset: Vec3,
    velocity: Vec3,
}

/// Offsets smaller than this are nothing: a tenth of a millimetre, or under
/// a hundredth of a degree.
const DONE: f32 = 1e-4;

impl Settle {
    /// The goal went from `from` to `to`: carries on from where it was.
    pub fn jump(&mut self, from: Vec3, to: Vec3) {
        self.offset += from - to;
    }

    /// `dt` seconds on, at `rate` a second: about 98% is gone after 6 / rate.
    /// Answers what is left to add to the goal.
    pub fn tick(&mut self, dt: f32, rate: f32) -> Vec3 {
        if !dt.is_finite() || dt < 0.0 {
            return self.offset;
        }
        let fall = (-rate * dt).exp();
        let push = self.velocity + self.offset * rate;
        self.offset = (self.offset + push * dt) * fall;
        self.velocity = (self.velocity - push * (rate * dt)) * fall;
        if self.offset.length() < DONE && self.velocity.length() < DONE * rate {
            *self = Settle::default();
        }
        self.offset
    }

    pub fn left(&self) -> Vec3 {
        self.offset
    }

    pub fn is_done(&self) -> bool {
        *self == Settle::default()
    }
}

/// A turn as its axis times its angle, the short way round, so it can settle.
pub fn turn_vector(turn: Quat) -> Vec3 {
    let turn = if turn.w < 0.0 { -turn } else { turn };
    let vector = turn.to_scaled_axis();
    if vector.is_finite() {
        vector
    } else {
        Vec3::ZERO
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_starts_where_it_was_and_settles_without_passing_the_goal() {
        let mut settle = Settle::default();
        settle.jump(Vec3::X, Vec3::ZERO);
        assert_eq!(settle.left(), Vec3::X);
        let mut last = 1.0;
        for _ in 0..60 {
            let left = settle.tick(1.0 / 60.0, 18.0).x;
            assert!((0.0..=last).contains(&left), "{left} after {last}");
            last = left;
        }
        assert!(settle.is_done());
    }

    #[test]
    fn the_frame_rate_changes_nothing() {
        let after = |steps: usize| {
            let mut settle = Settle::default();
            settle.jump(Vec3::new(1.0, -2.0, 0.5), Vec3::ZERO);
            for _ in 0..steps {
                settle.tick(0.2 / steps as f32, 18.0);
            }
            settle.left()
        };
        let one = after(1);
        for steps in [6, 12, 48] {
            assert!(after(steps).abs_diff_eq(one, 1e-4), "{steps} steps");
        }
    }

    #[test]
    fn turns_go_the_short_way() {
        let turn = Quat::from_rotation_y(3.5);
        assert!((turn_vector(turn).y - (3.5 - std::f32::consts::TAU)).abs() < 1e-4);
        assert_eq!(turn_vector(Quat::IDENTITY), Vec3::ZERO);
    }
}

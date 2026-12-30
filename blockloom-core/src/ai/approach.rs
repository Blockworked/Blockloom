//! Walking up to something and knowing whether it worked. One walk per actor
//! at a time; it ends exactly once, and `Arrived` is only ever said of where
//! physics really left the walker, never of where it was asked to go.

use crate::scene::Mode;

/// How a walk stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Arrival {
    #[default]
    Walking,
    Arrived,
    /// Nowhere it can stand is near enough, or there is no way there.
    NoRoute,
    TimedOut,
    /// What it was walking to left the world.
    TargetGone,
    /// `stop my approach`, or a new approach over this one.
    Stopped,
}

impl Arrival {
    /// The word blocks and scripts read.
    pub fn name(self) -> &'static str {
        match self {
            Arrival::Walking => "walking",
            Arrival::Arrived => "arrived",
            Arrival::NoRoute => "no route",
            Arrival::TimedOut => "timed out",
            Arrival::TargetGone => "target gone",
            Arrival::Stopped => "stopped",
        }
    }
}

/// An actor's latest approach as blocks read it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ApproachSense {
    /// Who it walks to, by id.
    pub target: String,
    pub state: Arrival,
}

/// A floor above or below counts as somewhere else past this gap, in metres.
pub const STOREY: f32 = 0.5;

/// Where someone stands: their middle, and how far their body reaches down
/// and up from it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stance {
    pub at: [f32; 3],
    pub below: f32,
    pub above: f32,
}

/// Whether `me` is within `reach` of `there`: across the movement plane, and
/// in 3D on the same floor, so a balcony over the spot is not at it.
pub fn within(mode: Mode, me: &Stance, there: &Stance, reach: f32) -> bool {
    let a = crate::nav::plane_coords(mode, me.at);
    let b = crate::nav::plane_coords(mode, there.at);
    if (a[0] - b[0]).hypot(a[1] - b[1]) > reach.max(0.0) {
        return false;
    }
    if !mode.is_3d() {
        return true;
    }
    let gap = (me.at[1] - me.below - (there.at[1] + there.above))
        .max(there.at[1] - there.below - (me.at[1] + me.above));
    gap <= STOREY
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standing(at: [f32; 3], half: f32) -> Stance {
        Stance {
            at,
            below: half,
            above: half,
        }
    }

    #[test]
    fn a_balcony_over_the_counter_is_not_at_the_counter() {
        let counter = standing([5.0, 0.5, 5.0], 0.5);
        let beside = standing([5.0, 0.9, 5.8], 0.9);
        let above = standing([5.0, 3.9, 5.0], 0.9);
        assert!(within(Mode::ThreeD, &beside, &counter, 1.0));
        assert!(!within(Mode::ThreeD, &above, &counter, 1.0));
        // A marker with no body lies on the floor.
        assert!(within(
            Mode::ThreeD,
            &beside,
            &standing([5.0, 0.0, 5.0], 0.0),
            1.0
        ));
        assert!(!within(Mode::ThreeD, &beside, &counter, 0.5));
    }

    #[test]
    fn two_d_measures_across_the_screen_and_ignores_draw_order() {
        let me = standing([0.0, 0.0, 9.0], 0.0);
        assert!(within(
            Mode::TwoD,
            &me,
            &standing([3.0, 4.0, 0.0], 0.0),
            5.0
        ));
        assert!(!within(
            Mode::TwoD,
            &me,
            &standing([3.0, 4.1, 0.0], 0.0),
            5.0
        ));
    }
}

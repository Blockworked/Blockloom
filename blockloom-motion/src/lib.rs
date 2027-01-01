//! From an example of how a prop should move to ordinary settings for it.
//!
//! Nothing here plays physics. Whoever calls it hands in what the game itself
//! did with a set of values ([`Stage`]), and gets told how far that is from
//! the example, which values come closest, which others would do as well, and
//! what the example can't say at all.
//!
//! It never says what something is made of. A match is a match with these
//! trials, at this step rate, in this scene, and no more than that.
//!
//! The editor alone uses this crate. A game holds the numbers somebody put in
//! their project and none of this.

pub mod beat;
pub mod direct;
pub mod example;
pub mod film;
pub mod hold;
pub mod report;
pub mod search;
pub mod suggest;
#[cfg(test)]
mod toy;

use std::collections::BTreeMap;

/// One setting a match may change.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum Quantity {
    /// How much of its speed it keeps when it lands.
    Bounce,
    /// How much the air slows it.
    Drag,
    /// How hard a floor holds on to it while it slides.
    Friction,
    /// How hard its own share of gravity pulls.
    Gravity,
    /// How hard a hinge or a slide pulls back to rest.
    Stiffness,
    /// How much a hinge or a slide holds back.
    Damping,
    Mass,
    /// How much the air slows its turning.
    SpinDrag,
    /// Where a hinge or a slide pulls it to.
    Rest,
}

/// How far a setting reaches, and how it is counted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reach {
    pub lo: f64,
    pub hi: f64,
    /// By times rather than by steps: 1, 2, 4 and not 1, 2, 3.
    pub times: bool,
}

impl Quantity {
    pub const ALL: [Self; 9] = [
        Self::Bounce,
        Self::Drag,
        Self::Friction,
        Self::Gravity,
        Self::Stiffness,
        Self::Damping,
        Self::Mass,
        Self::SpinDrag,
        Self::Rest,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Bounce => "Bounciness",
            Self::Drag => "Drag",
            Self::Friction => "Friction",
            Self::Gravity => "Gravity ×",
            Self::Stiffness => "Spring back",
            Self::Damping => "Hold back",
            Self::Mass => "Mass",
            Self::SpinDrag => "Angular drag",
            Self::Rest => "Rest place",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Self::Mass => "kg",
            _ => "",
        }
    }

    /// Where it is looked for when nobody says.
    pub fn usual(self) -> Reach {
        let (lo, hi, times) = match self {
            Self::Bounce => (0.0, 1.0, false),
            Self::Drag | Self::SpinDrag => (0.0, 3.0, false),
            Self::Friction => (0.0, 1.5, false),
            Self::Gravity => (0.2, 2.5, true),
            Self::Stiffness => (0.1, 400.0, true),
            Self::Damping => (0.005, 40.0, true),
            Self::Mass => (0.25, 16.0, true),
            Self::Rest => (-45.0, 45.0, false),
        };
        Reach { lo, hi, times }
    }

    /// The least and the most its field takes at all.
    pub fn limits(self) -> (f64, f64) {
        match self {
            Self::Bounce => (0.0, 1.0),
            Self::Gravity => (0.01, 20.0),
            Self::Mass | Self::Stiffness => (0.001, 1e6),
            Self::Damping => (0.001, 1e6),
            Self::Drag | Self::SpinDrag => (0.0, 100.0),
            Self::Friction => (0.0, 10.0),
            Self::Rest => (-180.0, 180.0),
        }
    }
}

/// A value for each setting it says anything of.
pub type Recipe = BTreeMap<Quantity, f64>;

/// What the game did with a recipe in one trial.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Run {
    /// How high it was or how far it was turned, before the first step and
    /// after every one.
    pub values: Vec<f32>,
    /// The steps it landed in, and how many it had been in the air for.
    pub landings: Vec<(u32, u32)>,
    /// Somebody missed something, so the landings may not be all.
    pub lost: bool,
    /// Why it couldn't be played.
    pub trouble: Option<String>,
}

/// Plays recipes in the real game. Every recipe comes back with a run for
/// each trial the stage was set up with, in order.
pub trait Stage {
    fn play(&mut self, recipes: &[Recipe]) -> Result<Vec<Vec<Run>>, String>;
}

/// Seconds in the air before coming down counts as landing. Anything that
/// rolls or settles touches and lets go all the time.
pub const HOP: f64 = 0.1;

/// The landings among touches that began (`true`) and ended, in order of
/// step. It starts in the air unless it touches something at once.
pub fn landings(touches: &[(u32, bool)], rate: f64) -> Vec<(u32, u32)> {
    let least = (HOP * rate).round() as u32;
    let (mut down, mut left, mut out) = (0i32, 0u32, Vec::new());
    for &(step, began) in touches {
        if began {
            let air = step.saturating_sub(left);
            // Those close to the line are kept, for whoever compares them.
            if down == 0 && air + 2 >= least {
                out.push((step, air));
            }
            down += 1;
        } else {
            down = (down - 1).max(0);
            if down == 0 {
                left = step;
            }
        }
    }
    out
}

/// A number with so many digits that matter and no more.
pub fn round(value: f64) -> f64 {
    if value == 0.0 || !value.is_finite() {
        return value;
    }
    let by = 10f64.powf(3.0 - value.abs().log10().floor());
    (value * by).round() / by
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolling_to_a_stop_isnt_landing() {
        let hops = [
            (30, true),
            (31, false),
            (60, true),
            (61, false),
            (63, true),
            (64, false),
        ];
        assert_eq!(landings(&hops, 60.0), [(30, 30), (60, 29)]);
        // Two things touched at once are one landing.
        let two = [(30, true), (30, true), (31, false), (40, false), (41, true)];
        assert_eq!(landings(&two, 60.0), [(30, 30)]);
    }

    #[test]
    fn numbers_keep_four_digits() {
        assert_eq!(round(0.123456), 0.1235);
        assert_eq!(round(-45.6789), -45.68);
        assert_eq!(round(0.0), 0.0);
    }
}

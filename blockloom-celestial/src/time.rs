//! The clock of a system, in whole numbers.
//!
//! What everybody reads is counted in [`RATE`] steps a second. The solver
//! ends its own steps on a grid 1024 times finer. Neither is ever a float,
//! so no moment drifts and none is mistaken for the next.

use blockloom_planet::motion::Epoch;

/// Steps to a second of the clock that is read. Every usual rate of play
/// goes into it a whole number of times.
pub const RATE: u32 = 1200;
/// Parts of a step that a solver can end on.
pub const PARTS: i64 = 1024;

/// A moment on the solver's grid.
pub type Fine = i64;

const FINE_RATE: f64 = (RATE as i64 * PARTS) as f64;

pub fn epoch(step: i64) -> Epoch {
    Epoch::new(step, RATE)
}

pub fn fine(step: i64) -> Option<Fine> {
    step.checked_mul(PARTS)
}

/// How long a stretch of the fine grid is, in seconds.
pub fn long(fine: Fine) -> f64 {
    fine as f64 / FINE_RATE
}

/// The last moment of the fine grid that is no later than this. None when it
/// has none.
pub fn floor(seconds: f64) -> Option<Fine> {
    let parts = (seconds * FINE_RATE).floor();
    (parts.abs() < 9.0e18).then_some(parts as Fine)
}

/// The same on the grid that is read.
pub fn step(seconds: f64) -> Option<i64> {
    let steps = (seconds * f64::from(RATE)).round();
    (steps.abs() < 9.0e15).then_some(steps as i64)
}

pub fn seconds(step: i64) -> f64 {
    epoch(step).seconds()
}

/// An epoch of any rate on this clock, when it falls on one of its steps.
pub fn of(epoch: Epoch) -> Option<i64> {
    if epoch.rate == RATE {
        return Some(epoch.step);
    }
    let all = i128::from(epoch.step) * i128::from(RATE);
    let rate = i128::from(epoch.rate);
    (rate != 0 && all % rate == 0)
        .then(|| i64::try_from(all / rate).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_clocks_meet_this_one_only_on_its_steps() {
        assert_eq!(of(Epoch::new(7, 60)), Some(140));
        assert_eq!(of(Epoch::new(1, 7)), None);
        assert_eq!(of(Epoch::new(i64::MAX, 60)), None);
        assert_eq!(of(Epoch::new(5, 0)), None);
    }

    #[test]
    fn neighbours_stay_apart_where_a_float_would_join_them() {
        let far = 1i64 << 53;
        assert_ne!(epoch(far), epoch(far + 1));
        assert_eq!(far as f64, (far + 1) as f64);
    }
}

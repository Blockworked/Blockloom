//! The river itself: how space drifts, and what that does to a clock.

use super::vector::V3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hole {
    pub at: V3,
    /// The radius of the horizon, where the river runs at signal speed.
    pub size: f64,
}

/// A space to travel in: signals cover `c` units of length a second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Space {
    pub c: f64,
    pub hole: Option<Hole>,
}

impl Space {
    pub fn flat(c: f64) -> Space {
        Space { c, hole: None }
    }

    pub fn with_hole(c: f64, at: V3, size: f64) -> Space {
        Space {
            c,
            hole: Some(Hole { at, size }),
        }
    }

    /// How far from the hole's middle, or endless where there is none.
    pub fn radius(&self, x: V3) -> f64 {
        self.hole.map_or(f64::INFINITY, |h| (x - h.at).length())
    }

    /// The river's speed over the signal speed: 1 at the horizon.
    pub fn drift(&self, r: f64) -> f64 {
        self.hole.map_or(0.0, |h| (h.size / r).sqrt())
    }

    /// The river's velocity.
    pub fn river(&self, x: V3) -> V3 {
        let Some(h) = self.hole else {
            return V3::ZERO;
        };
        let away = x - h.at;
        let r = away.length();
        away * (-self.c * (h.size / r).sqrt() / r)
    }

    /// How a momentum carried along turns because the river shears, each
    /// second of `T`: minus the gradient of the river, met with `p`.
    pub fn tide(&self, x: V3, p: V3) -> V3 {
        let Some(h) = self.hole else {
            return V3::ZERO;
        };
        let away = x - h.at;
        let r2 = away.dot(away);
        let r = r2.sqrt();
        let k = self.c * (h.size / r).sqrt() / r;
        p * k - away * (1.5 * k * p.dot(away) / r2)
    }

    /// What a clock counts a second of `T`, going at `v`. `None` for a speed
    /// nothing with a clock can have there.
    pub fn rate(&self, x: V3, v: V3) -> Option<f64> {
        let on_water = v - self.river(x);
        let share = 1.0 - on_water.dot(on_water) / (self.c * self.c);
        (share > 0.0).then(|| share.sqrt())
    }

    /// The same for a clock held still, the most one can count at that depth.
    pub fn still_rate(&self, r: f64) -> f64 {
        let s = self.drift(r);
        ((1.0 - s) * (1.0 + s)).max(0.0).sqrt()
    }

    /// What it takes to stay in place at `r`, as the accelerometer reads it.
    pub fn hover(&self, r: f64) -> f64 {
        let Some(h) = self.hole else { return 0.0 };
        if r <= h.size {
            return f64::INFINITY;
        }
        0.5 * self.c * self.c * h.size / (r * r) / self.still_rate(r)
    }

    /// The momentum, for each unit of mass, of something going at `v`.
    pub fn momentum(&self, x: V3, v: V3) -> Option<V3> {
        let rate = self.rate(x, v)?;
        Some((v - self.river(x)) * (1.0 / rate))
    }

    /// How long a clock second lasts on the water, for a momentum.
    pub fn stretch(&self, p: V3) -> f64 {
        (1.0 + p.dot(p) / (self.c * self.c)).sqrt()
    }

    pub fn velocity(&self, x: V3, p: V3) -> V3 {
        self.river(x) + p * (1.0 / self.stretch(p))
    }

    /// The energy a fall keeps, for each unit of mass and over `c^2`.
    pub fn energy(&self, x: V3, p: V3) -> f64 {
        self.stretch(p) + p.dot(self.river(x)) / (self.c * self.c)
    }
}

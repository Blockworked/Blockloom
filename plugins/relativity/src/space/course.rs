//! Something whose way is set by the creator: a station, a beacon, a moon.

use super::river::Space;
use super::vector::V3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Way {
    Still,
    /// Round `middle` once in `period` seconds of `T`, about `axle`.
    Round {
        middle: V3,
        axle: V3,
        period: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Course {
    /// Where it is at `T` 0.
    pub from: V3,
    pub way: Way,
    /// What its clock counts a second of `T`.
    pub rate: f64,
    /// What its clock read at `T` 0.
    pub set_to: f64,
}

/// The seconds of `T` a free round takes at a distance from the hole.
pub fn free_period(space: &Space, r: f64) -> Option<f64> {
    let h = space.hole?;
    Some(std::f64::consts::TAU * r * (2.0 * r / h.size).sqrt() / space.c)
}

impl Course {
    /// Refuses a way that is too fast, or round anything but the hole when
    /// there is one: its clock wouldn't keep one rate.
    pub fn new(space: &Space, from: V3, way: Way, set_to: f64) -> Result<Course, &'static str> {
        if let Some(h) = space.hole {
            if space.radius(from) <= h.size {
                return Err("is inside the hole: move it out");
            }
            if let Way::Round { middle, .. } = way
                && (middle - h.at).length() > 1e-6 * h.size
            {
                return Err("goes round something other than the hole: pick the hole");
            }
        }
        let mut course = Course {
            from,
            way,
            rate: 1.0,
            set_to,
        };
        if let Way::Round { period, .. } = way
            && !(period.is_finite() && period != 0.0)
        {
            return Err("needs a time to go round in");
        }
        course.rate = space
            .rate(from, course.velocity(0.0))
            .filter(|rate| *rate > 1e-3)
            .ok_or("goes as fast as a signal: slow it down or move it farther out")?;
        Ok(course)
    }

    pub fn place(&self, t: f64) -> V3 {
        match self.way {
            Way::Still => self.from,
            Way::Round {
                middle,
                axle,
                period,
            } => middle + turned(self.from - middle, axle, angle(t, period)),
        }
    }

    pub fn velocity(&self, t: f64) -> V3 {
        match self.way {
            Way::Still => V3::ZERO,
            Way::Round {
                middle,
                axle,
                period,
            } => axle.cross(self.place(t) - middle) * (std::f64::consts::TAU / period),
        }
    }

    pub fn own(&self, t: f64) -> f64 {
        self.set_to + self.rate * t
    }

    /// The `T` at which its own clock reads `own`.
    pub fn when(&self, own: f64) -> f64 {
        (own - self.set_to) / self.rate
    }
}

fn angle(t: f64, period: f64) -> f64 {
    (t / period).fract() * std::f64::consts::TAU
}

fn turned(v: V3, axle: V3, by: f64) -> V3 {
    let (sin, cos) = by.sin_cos();
    v * cos + axle.cross(v) * sin + axle * (axle.dot(v) * (1.0 - cos))
}

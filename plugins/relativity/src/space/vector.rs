//! Three numbers, as positions, velocities and directions.

use serde::{Deserialize, Serialize};
use std::ops::{Add, Mul, Neg, Sub};

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct V3(pub [f64; 3]);

pub const fn v3(x: f64, y: f64, z: f64) -> V3 {
    V3([x, y, z])
}

impl Add for V3 {
    type Output = V3;
    fn add(self, o: V3) -> V3 {
        v3(self.0[0] + o.0[0], self.0[1] + o.0[1], self.0[2] + o.0[2])
    }
}

impl Sub for V3 {
    type Output = V3;
    fn sub(self, o: V3) -> V3 {
        v3(self.0[0] - o.0[0], self.0[1] - o.0[1], self.0[2] - o.0[2])
    }
}

impl Mul<f64> for V3 {
    type Output = V3;
    fn mul(self, by: f64) -> V3 {
        v3(self.0[0] * by, self.0[1] * by, self.0[2] * by)
    }
}

impl Neg for V3 {
    type Output = V3;
    fn neg(self) -> V3 {
        self * -1.0
    }
}

impl V3 {
    pub const ZERO: V3 = v3(0.0, 0.0, 0.0);

    pub fn dot(self, o: V3) -> f64 {
        self.0[0] * o.0[0] + self.0[1] * o.0[1] + self.0[2] * o.0[2]
    }

    pub fn cross(self, o: V3) -> V3 {
        let (a, b) = (self.0, o.0);
        v3(
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        )
    }

    pub fn length(self) -> f64 {
        self.dot(self).sqrt()
    }

    /// Its direction, or `None` for a length too small to have one.
    pub fn unit(self) -> Option<V3> {
        let long = self.length();
        (long > 1e-300 && long.is_finite()).then(|| self * (1.0 / long))
    }

    /// Some direction square to this unit one.
    pub fn square(self) -> V3 {
        let [x, y, z] = self.0.map(f64::abs);
        let axis = if x <= y && x <= z {
            v3(1.0, 0.0, 0.0)
        } else if y <= z {
            v3(0.0, 1.0, 0.0)
        } else {
            v3(0.0, 0.0, 1.0)
        };
        self.cross(axis).unit().unwrap_or(axis)
    }

    pub fn is_finite(self) -> bool {
        self.0.iter().all(|n| n.is_finite())
    }
}

//! Space that curves in all three directions.
//!
//! Hyperbolic space (H3), the three-sphere (S3) and flat space, behind one set
//! of formulas. There is no height here and no floor: every direction is like
//! every other, and turning upward does what turning sideways does.
//!
//! A point is four numbers on the hyperboloid, on the unit sphere in four
//! dimensions, or with a 1 at the end where space is flat. A [`Pose`] is the
//! motion of the whole space that brings its middle to a thing, turned as the
//! thing is turned. Straight travel, carrying, standing beside and looking are
//! all products of poses, so none of them can disagree.

mod body;
mod ray;
mod shape;

pub use body::{Body, Moved, Other, Stuck, Touch, World};
pub use ray::{Ray, Sighted};
pub use shape::{Core, Gap, Shape, gap};

use crate::Way;

pub type V3 = [f64; 3];
/// A point, or a direction, in the coordinates of the space around.
pub type V4 = [f64; 4];
/// `x, y, z, w`.
pub type Quat = [f64; 4];

/// The farthest from the middle anything can be in hyperbolic space, in
/// radii. Past it nearby points can't be told apart to a micrometre.
pub const FAR: f64 = 7.0;
/// The widest half size of one solid on a sphere, in radii: a quarter of the
/// way round, less a little.
pub const WIDEST: f64 = 1.5;

/// A space of one curvature everywhere, measured in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Volume {
    /// -1, 0 or 1.
    k: f64,
    radius: f64,
}

/// A motion of the whole space, as four columns: right, up, back and where.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose(pub [V4; 4]);

/// The straight way from the middle to a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Log3 {
    /// Metres along right, up and back.
    pub along: V3,
    pub distance: f64,
    /// On a sphere every way to the opposite point is as short.
    pub way: Way,
}

pub(crate) fn dot3(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn len3(a: V3) -> f64 {
    libm::sqrt(dot3(a, a))
}

pub(crate) fn mul3(a: V3, by: f64) -> V3 {
    a.map(|v| v * by)
}

pub(crate) fn add3(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn xyz(p: V4) -> V3 {
    [p[0], p[1], p[2]]
}

impl Volume {
    pub fn flat() -> Self {
        Self {
            k: 0.0,
            radius: 1.0,
        }
    }

    /// The space all round a ball in four dimensions, `radius` metres big.
    pub fn sphere(radius: f64) -> Self {
        Self { k: 1.0, radius }
    }

    /// Space that opens up, as much as a saddle of `radius` metres does.
    pub fn hyperbolic(radius: f64) -> Self {
        Self { k: -1.0, radius }
    }

    /// -1, 0 or 1.
    pub fn sign(&self) -> f64 {
        self.k
    }

    pub fn curvature(&self) -> f64 {
        self.k / (self.radius * self.radius)
    }

    /// Metres to the unit everything is worked out in.
    pub fn radius(&self) -> f64 {
        self.radius
    }

    /// Half the way round, or for ever.
    pub fn half_turn(&self) -> f64 {
        if self.k > 0.0 {
            std::f64::consts::PI * self.radius
        } else {
            f64::INFINITY
        }
    }

    /// The sine of this space.
    pub(crate) fn sn(&self, d: f64) -> f64 {
        if self.k < 0.0 {
            libm::sinh(d)
        } else if self.k > 0.0 {
            libm::sin(d)
        } else {
            d
        }
    }

    pub(crate) fn cs(&self, d: f64) -> f64 {
        if self.k < 0.0 {
            libm::cosh(d)
        } else if self.k > 0.0 {
            libm::cos(d)
        } else {
            1.0
        }
    }

    /// Where a length along an axis comes to lie once straight lines are
    /// drawn straight.
    pub fn tn(&self, d: f64) -> f64 {
        if self.k < 0.0 {
            libm::tanh(d)
        } else if self.k > 0.0 {
            libm::tan(d)
        } else {
            d
        }
    }

    /// The product that measures this space.
    pub fn dot(&self, a: V4, b: V4) -> f64 {
        let w = if self.k < 0.0 { -1.0 } else { self.k };
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + w * a[3] * b[3]
    }

    /// Metres between two points.
    pub fn distance(&self, a: V4, b: V4) -> f64 {
        let d: V4 = std::array::from_fn(|i| a[i] - b[i]);
        let chord = libm::sqrt(self.dot(d, d).max(0.0));
        self.radius
            * if self.k < 0.0 {
                2.0 * libm::asinh(chord * 0.5)
            } else if self.k > 0.0 {
                let s: V4 = std::array::from_fn(|i| a[i] + b[i]);
                2.0 * libm::atan2(chord, libm::sqrt(self.dot(s, s).max(0.0)))
            } else {
                chord
            }
    }

    /// The nearest point of the space to one that drifted off it.
    pub fn settle(&self, p: V4) -> V4 {
        if self.k == 0.0 {
            return [p[0], p[1], p[2], 1.0];
        }
        let n = libm::sqrt(self.dot(p, p).abs()).max(1e-300);
        p.map(|v| v / n)
    }

    /// Straight ahead by `along` metres, from the middle.
    pub fn go(&self, along: V3) -> Pose {
        let far = len3(along);
        if far < 1e-300 {
            return Pose::MIDDLE;
        }
        let u = mul3(along, 1.0 / far);
        let d = far / self.radius;
        let (s, c) = (self.sn(d), self.cs(d));
        // c - 1, without losing it when the way is short.
        let less = if self.k == 0.0 {
            0.0
        } else {
            let h = self.sn(d * 0.5);
            -self.k * 2.0 * h * h
        };
        let mut m = Pose::MIDDLE.0;
        for (i, column) in m.iter_mut().enumerate().take(3) {
            for j in 0..3 {
                column[j] += less * u[i] * u[j];
            }
            column[3] = -self.k * s * u[i];
        }
        m[3] = [s * u[0], s * u[1], s * u[2], c];
        Pose(m)
    }

    /// The straight way from the middle to `p`.
    pub fn log(&self, p: V4) -> Log3 {
        let v = xyz(p);
        let s = len3(v);
        let d = if self.k < 0.0 {
            libm::asinh(s)
        } else if self.k > 0.0 {
            libm::atan2(s, p[3])
        } else {
            s
        };
        if s < 1e-9 {
            let (way, along) = if self.k > 0.0 && p[3] < 0.0 {
                (Way::Every, [0.0; 3])
            } else {
                (Way::One, mul3(v, self.radius))
            };
            return Log3 {
                along,
                distance: d * self.radius,
                way,
            };
        }
        Log3 {
            along: mul3(v, d * self.radius / s),
            distance: d * self.radius,
            way: Way::One,
        }
    }

    /// The pose its author typed: how far and which way from the middle of
    /// the scene, and how it is turned against the middle carried out there.
    pub fn typed(&self, position: V3, turn: Quat) -> Pose {
        self.times(&self.go(position), &Pose::turned(turn))
    }

    /// What an author would type for a pose. At the one point opposite the
    /// middle of a sphere any direction will do, and this takes one.
    pub fn type_out(&self, pose: &Pose) -> (V3, Quat) {
        let log = self.log(pose.at());
        let position = match log.way {
            Way::Every => [self.half_turn(), 0.0, 0.0],
            _ => log.along,
        };
        let turn = self.times(&self.back(&self.go(position)), pose).turn();
        (position, turn)
    }

    pub fn times(&self, a: &Pose, b: &Pose) -> Pose {
        Pose(b.0.map(|column| a.of(column)))
    }

    /// The motion that undoes one.
    pub fn back(&self, a: &Pose) -> Pose {
        let m = &a.0;
        let mut out = [[0.0; 4]; 4];
        if self.k == 0.0 {
            for i in 0..3 {
                for j in 0..3 {
                    out[i][j] = m[j][i];
                }
            }
            let t = xyz(m[3]);
            out[3] = [
                -dot3(xyz(m[0]), t),
                -dot3(xyz(m[1]), t),
                -dot3(xyz(m[2]), t),
                1.0,
            ];
            return Pose(out);
        }
        for i in 0..4 {
            for j in 0..4 {
                let flips = self.k < 0.0 && (i == 3) != (j == 3);
                out[i][j] = if flips { -m[j][i] } else { m[j][i] };
            }
        }
        Pose(out)
    }

    /// Straight travel in the thing's own directions. What it points along
    /// is carried with it and never turned.
    pub fn travel(&self, pose: &Pose, along: V3) -> Pose {
        self.times(pose, &self.go(along))
    }

    /// The straight way from one thing to a point, in the thing's own
    /// directions.
    pub fn way(&self, from: &Pose, to: V4) -> Log3 {
        self.log(self.back(from).of(to))
    }

    /// The motion that carries everything straight from one point to another.
    /// Nothing at opposite points of a sphere.
    pub fn carry(&self, from: V4, to: V4) -> Option<Pose> {
        let here = self.go(self.log(from).along);
        let log = self.way(&here, to);
        if log.way == Way::Every {
            return None;
        }
        let out = self.times(&here, &self.go(log.along));
        Some(self.times(&out, &self.back(&here)))
    }

    /// How `b` is turned against `a`, with `b` brought straight back to it.
    pub fn turn_between(&self, a: &Pose, b: &Pose) -> Option<Quat> {
        let over = self.times(&self.back(a), b);
        let log = self.log(over.at());
        (log.way != Way::Every).then(|| self.times(&self.back(&self.go(log.along)), &over).turn())
    }

    /// Somewhere along the motion from `a` to `b`: straight, and turning
    /// evenly.
    pub fn between(&self, a: &Pose, b: &Pose, share: f64) -> Pose {
        let over = self.times(&self.back(a), b);
        let (along, turn) = self.type_out(&over);
        let part = self.typed(mul3(along, share), slerp(turn, share));
        self.times(a, &part)
    }

    /// Takes out what rounding put in. Every step of a body ends with this.
    pub fn tidy(&self, pose: &Pose) -> Pose {
        let mut m = pose.0;
        m[3] = self.settle(m[3]);
        for i in 0..3 {
            if self.k == 0.0 {
                m[i][3] = 0.0;
            } else {
                let off = self.dot(m[i], m[3]) * self.k;
                m[i] = std::array::from_fn(|j| m[i][j] - off * m[3][j]);
            }
            for before in 0..i {
                let off = self.dot(m[i], m[before]);
                m[i] = std::array::from_fn(|j| m[i][j] - off * m[before][j]);
            }
            let n = libm::sqrt(self.dot(m[i], m[i]).max(1e-300));
            m[i] = m[i].map(|v| v / n);
        }
        Pose(m)
    }

    /// How far a pose is from being a motion of this space at all.
    pub fn drift(&self, pose: &Pose) -> f64 {
        let back = self.times(&self.back(pose), pose);
        let mut worst = 0.0f64;
        for (i, column) in back.0.iter().enumerate() {
            for (j, v) in column.iter().enumerate() {
                worst = worst.max((v - f64::from(u8::from(i == j))).abs());
            }
        }
        worst
    }

    /// Metres over the scene's level, the flat sheet through its middle that
    /// its up stands on.
    pub fn height(&self, p: V4) -> f64 {
        self.radius
            * if self.k < 0.0 {
                libm::asinh(p[1])
            } else if self.k > 0.0 {
                libm::asin(p[1].clamp(-1.0, 1.0))
            } else {
                p[1]
            }
    }

    /// Which way the height grows, in a thing's own directions. Nothing at
    /// the two spots of a sphere that every way leads down from.
    pub fn up(&self, pose: &Pose) -> Option<V3> {
        let p = pose.at();
        // The gradient of y, kept within the space.
        let g: V4 = std::array::from_fn(|i| {
            let e = f64::from(u8::from(i == 1));
            if self.k == 0.0 {
                e
            } else {
                e - self.k * p[1] * p[i]
            }
        });
        let local = [0, 1, 2].map(|i| self.dot(pose.0[i], g));
        let n = len3(local);
        (n > 1e-9).then(|| mul3(local, 1.0 / n))
    }

    /// Why a solid of these half sizes can't be, or nothing.
    pub fn trouble(&self, half: V3) -> Option<&'static str> {
        if !half.iter().all(|h| h.is_finite() && *h > 0.0) {
            return Some("has no size");
        }
        let k = half.map(|h| self.tn(h / self.radius));
        if self.k < 0.0 && dot3(k, k) >= 0.98 {
            return Some("is so big that its corners would be past the end of space");
        }
        if self.k > 0.0 && half.iter().any(|h| *h > WIDEST * self.radius) {
            return Some("reaches more than a quarter of the way round space");
        }
        None
    }
}

impl Pose {
    pub const MIDDLE: Self = Self([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);

    /// A turn about the middle.
    pub fn turned(q: Quat) -> Self {
        let n = libm::sqrt(q.iter().map(|v| v * v).sum::<f64>());
        if n < 1e-12 {
            return Self::MIDDLE;
        }
        let [x, y, z, w] = q.map(|v| v / n);
        Self([
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y + w * z),
                2.0 * (x * z - w * y),
                0.0,
            ],
            [
                2.0 * (x * y - w * z),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z + w * x),
                0.0,
            ],
            [
                2.0 * (x * z + w * y),
                2.0 * (y * z - w * x),
                1.0 - 2.0 * (x * x + y * y),
                0.0,
            ],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    pub fn at(&self) -> V4 {
        self.0[3]
    }

    /// Where a point of its own comes to be.
    pub fn of(&self, p: V4) -> V4 {
        std::array::from_fn(|r| (0..4).map(|c| self.0[c][r] * p[c]).sum())
    }

    /// The direction it has in the space around for one of its own.
    pub fn along(&self, v: V3) -> V4 {
        self.of([v[0], v[1], v[2], 0.0])
    }

    /// The turn of a pose that is at the middle.
    pub fn turn(&self) -> Quat {
        let m = |c: usize, r: usize| self.0[c][r];
        let trace = m(0, 0) + m(1, 1) + m(2, 2);
        let q = if trace > 0.0 {
            let s = libm::sqrt(trace + 1.0) * 2.0;
            [
                (m(1, 2) - m(2, 1)) / s,
                (m(2, 0) - m(0, 2)) / s,
                (m(0, 1) - m(1, 0)) / s,
                0.25 * s,
            ]
        } else if m(0, 0) > m(1, 1) && m(0, 0) > m(2, 2) {
            let s = libm::sqrt((1.0 + m(0, 0) - m(1, 1) - m(2, 2)).max(0.0)) * 2.0;
            [
                0.25 * s,
                (m(1, 0) + m(0, 1)) / s,
                (m(2, 0) + m(0, 2)) / s,
                (m(1, 2) - m(2, 1)) / s,
            ]
        } else if m(1, 1) > m(2, 2) {
            let s = libm::sqrt((1.0 + m(1, 1) - m(0, 0) - m(2, 2)).max(0.0)) * 2.0;
            [
                (m(1, 0) + m(0, 1)) / s,
                0.25 * s,
                (m(2, 1) + m(1, 2)) / s,
                (m(2, 0) - m(0, 2)) / s,
            ]
        } else {
            let s = libm::sqrt((1.0 + m(2, 2) - m(0, 0) - m(1, 1)).max(0.0)) * 2.0;
            [
                (m(2, 0) + m(0, 2)) / s,
                (m(2, 1) + m(1, 2)) / s,
                0.25 * s,
                (m(0, 1) - m(1, 0)) / s,
            ]
        };
        let n = libm::sqrt(q.iter().map(|v| v * v).sum::<f64>()).max(1e-300);
        // One of the two that say the same turn, always the same one.
        let sign = if q[3] < 0.0 { -1.0 } else { 1.0 };
        q.map(|v| v / n * sign)
    }
}

/// A turn of `angle` radians about a direction of length 1.
pub fn about(axis: V3, angle: f64) -> Quat {
    let (s, c) = (libm::sin(angle * 0.5), libm::cos(angle * 0.5));
    [axis[0] * s, axis[1] * s, axis[2] * s, c]
}

/// How far a turn turns, in radians, from 0 to half a turn.
pub fn angle(q: Quat) -> f64 {
    2.0 * libm::atan2(len3([q[0], q[1], q[2]]), q[3].abs())
}

/// `a` after `b`.
pub fn chain(a: Quat, b: Quat) -> Quat {
    let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a, b);
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

/// A share of a turn.
fn slerp(q: Quat, share: f64) -> Quat {
    let axis = [q[0], q[1], q[2]];
    let n = len3(axis);
    if n < 1e-12 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let half = libm::atan2(n, q[3]);
    let s = libm::sin(half * share) / n;
    [q[0] * s, q[1] * s, q[2] * s, libm::cos(half * share)]
}

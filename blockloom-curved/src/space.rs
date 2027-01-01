//! Distance, straight lines and carried directions on ground of constant
//! curvature. Spheres, hyperbolic planes and flat ground share every formula,
//! so nothing switches branch as the curvature goes to zero.
//!
//! A [`Point`] is `(X, Y, w)` with `w² + K(X² + Y²) = 1`: `X` and `Y` are in
//! metres and `w` has no unit. Flat ground is `w = 1`.
//!
//! The chart an author works in is the bearing and the distance from the
//! garden's middle: `(x, z)` where the distance from `(0, 0)` is the true one.
//! Every point has a frame of its own, the middle's carried out along that
//! straight line. Headings are turns in that frame, counterclockwise from
//! above.

/// How close to the exact opposite side a sphere stops naming one shortest
/// way, as a share of half a great circle.
pub const OPPOSITE: f64 = 1e-7;
/// Hyperbolic ground reaches this many radii at most. Past it, doubles no
/// longer tell neighbours apart to a hundredth of a millimetre.
pub const FARTHEST: f64 = 5.0;
/// A sphere's chart stops this far short of its opposite pole, in radii.
pub const POLE: f64 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point(pub [f64; 3]);

/// A direction at a point: `(tx, ty, s)` with `X tx + Y ty + w s = 0`. Its
/// length is `√(tx² + ty² + K s²)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tangent(pub [f64; 3]);

/// Somewhere to stand, and which way the thing standing there is turned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub at: Point,
    /// Radians counterclockwise from above, in the frame at `at`. Zero faces
    /// -z, like every actor.
    pub yaw: f64,
}

/// What can be said about the shortest way between two points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// One shortest way, and this is it.
    One,
    /// Opposite points of a sphere: every direction is as short.
    Every,
}

/// The shortest way from one point to another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Log {
    /// Metres along the first point's own axes, kernel handed (x, -z).
    pub along: [f64; 2],
    pub distance: f64,
    pub way: Way,
}

/// Ground of one curvature.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Space {
    /// Curvature in 1/m²: above zero a sphere, below a hyperbolic plane.
    k: f64,
    /// Metres; infinite when flat.
    radius: f64,
}

impl Space {
    pub const FLAT: Self = Self {
        k: 0.0,
        radius: f64::INFINITY,
    };

    pub fn sphere(radius: f64) -> Self {
        Self {
            k: 1.0 / (radius * radius),
            radius,
        }
    }

    pub fn hyperbolic(radius: f64) -> Self {
        Self {
            k: -1.0 / (radius * radius),
            radius,
        }
    }

    pub fn curvature(&self) -> f64 {
        self.k
    }

    /// The radius of curvature in metres, infinite when flat.
    pub fn radius(&self) -> f64 {
        self.radius
    }

    pub fn is_flat(&self) -> bool {
        self.k == 0.0
    }

    pub fn is_sphere(&self) -> bool {
        self.k > 0.0
    }

    /// Half a great circle: the farthest two points of a sphere can be.
    pub fn half_turn(&self) -> f64 {
        if self.k > 0.0 {
            std::f64::consts::PI * self.radius
        } else {
            f64::INFINITY
        }
    }

    /// How far from the middle a point may be and still be told apart.
    pub fn limit(&self) -> f64 {
        if self.k > 0.0 {
            self.half_turn() - POLE * self.radius
        } else if self.k < 0.0 {
            FARTHEST * self.radius
        } else {
            1.0e6
        }
    }

    /// `R sin(d/R)`, `R sinh(d/R)` or `d`.
    pub fn sn(&self, d: f64) -> f64 {
        if self.k > 0.0 {
            self.radius * libm::sin(d / self.radius)
        } else if self.k < 0.0 {
            self.radius * libm::sinh(d / self.radius)
        } else {
            d
        }
    }

    /// `cos(d/R)`, `cosh(d/R)` or 1.
    pub fn cs(&self, d: f64) -> f64 {
        if self.k > 0.0 {
            libm::cos(d / self.radius)
        } else if self.k < 0.0 {
            libm::cosh(d / self.radius)
        } else {
            1.0
        }
    }

    /// The distance with this `sn` and `cs`; negative when `sn` is.
    pub fn arc(&self, sn: f64, cs: f64) -> f64 {
        if self.k > 0.0 {
            self.radius * libm::atan2(sn / self.radius, cs)
        } else if self.k < 0.0 {
            self.radius * libm::asinh(sn / self.radius)
        } else {
            sn
        }
    }

    /// The distance whose `sn / cs` is `sn / cs`: where a foot falls on a line.
    fn arc_of_ratio(&self, sn: f64, cs: f64) -> f64 {
        if self.k > 0.0 {
            self.radius * libm::atan2(sn / self.radius, cs)
        } else if self.k < 0.0 {
            self.radius * libm::atanh((sn / (self.radius * cs)).clamp(-1.0, 1.0))
        } else {
            sn / cs
        }
    }

    /// Twice the squared `sn` of half a distance: `(1 - cs d) / K`.
    pub(crate) fn versine(&self, d: f64) -> f64 {
        let half = self.sn(d * 0.5);
        2.0 * half * half
    }

    pub fn middle(&self) -> Point {
        Point([0.0, 0.0, 1.0])
    }

    /// The point at `(x, z)` of the author's chart.
    pub fn point(&self, chart: [f64; 2]) -> Point {
        let (x, y) = (chart[0], -chart[1]);
        let r = libm::hypot(x, y);
        if r == 0.0 {
            return self.middle();
        }
        let scale = self.sn(r) / r;
        Point([x * scale, y * scale, self.cs(r)])
    }

    /// Where a point is in the author's chart. The opposite pole of a sphere
    /// has no bearing of its own; it is given the one towards +x.
    pub fn chart(&self, p: Point) -> [f64; 2] {
        let [x, y, w] = p.0;
        let sn = libm::hypot(x, y);
        let r = self.arc(sn, w);
        if sn <= 1e-300 {
            return [r, 0.0];
        }
        [x * r / sn, -y * r / sn]
    }

    /// Puts a point back on the surface after many small steps.
    pub fn settle(&self, p: Point) -> Point {
        let [x, y, w] = p.0;
        if self.k > 0.0 {
            let n = libm::sqrt(w * w + self.k * (x * x + y * y));
            Point([x / n, y / n, w / n])
        } else {
            Point([x, y, libm::sqrt(1.0 - self.k * (x * x + y * y))])
        }
    }

    /// The frame at a point: the middle's axes carried out along the straight
    /// line from there.
    pub fn frame(&self, p: Point) -> [Tangent; 2] {
        let [x, y, w] = p.0;
        let d = 1.0 + w;
        if d < 1e-12 {
            // The opposite pole, as seen arriving along +x.
            return [Tangent([-1.0, 0.0, -x]), Tangent([0.0, 1.0, -y])];
        }
        let f = self.k / d;
        [
            Tangent([1.0 - f * x * x, -f * x * y, -x]),
            Tangent([-f * x * y, 1.0 - f * y * y, -y]),
        ]
    }

    /// The direction at `p` with these parts along its frame.
    pub fn tangent(&self, p: Point, along: [f64; 2]) -> Tangent {
        let [a, b] = self.frame(p);
        Tangent([
            a.0[0] * along[0] + b.0[0] * along[1],
            a.0[1] * along[0] + b.0[1] * along[1],
            a.0[2] * along[0] + b.0[2] * along[1],
        ])
    }

    /// How much of `q`, seen from where `t` starts, lies along `t`: the `sn`
    /// of the distance times the cosine of the angle.
    pub(crate) fn part(&self, t: Tangent, q: Point) -> f64 {
        t.0[0] * q.0[0] + t.0[1] * q.0[1] + t.0[2] * q.0[2]
    }

    /// `cs` of the distance between two points.
    pub(crate) fn closeness(&self, p: Point, q: Point) -> f64 {
        p.0[2] * q.0[2] + self.k * (p.0[0] * q.0[0] + p.0[1] * q.0[1])
    }

    /// The point `distance` along a unit direction.
    pub fn follow(&self, p: Point, t: Tangent, distance: f64) -> Point {
        let (c, s) = (self.cs(distance), self.sn(distance));
        Point([
            p.0[0] * c + t.0[0] * s,
            p.0[1] * c + t.0[1] * s,
            p.0[2] * c + self.k * t.0[2] * s,
        ])
    }

    /// Which way that straight line points once it got there.
    pub fn onward(&self, p: Point, t: Tangent, distance: f64) -> Tangent {
        let (c, s) = (self.cs(distance), self.sn(distance));
        Tangent([
            t.0[0] * c - self.k * p.0[0] * s,
            t.0[1] * c - self.k * p.0[1] * s,
            t.0[2] * c - p.0[2] * s,
        ])
    }

    /// Straight on from `p` by this much along its own axes.
    pub fn step(&self, p: Point, along: [f64; 2]) -> Point {
        let d = libm::hypot(along[0], along[1]);
        if d == 0.0 {
            return p;
        }
        let t = self.tangent(p, [along[0] / d, along[1] / d]);
        self.settle(self.follow(p, t, d))
    }

    /// The shortest way from `p` to `q`.
    pub fn log(&self, p: Point, q: Point) -> Log {
        let [a, b] = self.frame(p);
        let along = [self.part(a, q), self.part(b, q)];
        let sn = libm::hypot(along[0], along[1]);
        let distance = self.arc(sn, self.closeness(p, q));
        if sn == 0.0 {
            // Here, or exactly opposite.
            let way = if distance > 0.0 { Way::Every } else { Way::One };
            return Log {
                along: [0.0; 2],
                distance,
                way,
            };
        }
        let scale = distance / sn;
        let way = if self.k > 0.0 && distance > self.half_turn() * (1.0 - OPPOSITE) {
            Way::Every
        } else {
            Way::One
        };
        Log {
            along: [along[0] * scale, along[1] * scale],
            distance,
            way,
        }
    }

    /// Steady however near the two are, which the closeness alone is not.
    pub fn distance(&self, p: Point, q: Point) -> f64 {
        self.log(p, q).distance
    }

    /// How far a direction carried straight from `p` to `q`, never turning,
    /// ends up turned against the frame at `q`. It is the curvature times the
    /// area of the triangle the two make with the middle.
    pub fn turn(&self, p: Point, q: Point) -> f64 {
        if self.k == 0.0 {
            return 0.0;
        }
        let cross = p.0[0] * q.0[1] - p.0[1] * q.0[0];
        let near = 1.0 + p.0[2] + q.0[2] + self.closeness(p, q);
        if near > 1e-6 {
            return 2.0 * libm::atan2(self.k * cross, near);
        }
        // Beside the opposite pole the triangle says nothing: carry an axis
        // over and read it off.
        let log = self.log(p, q);
        if log.distance == 0.0 {
            return 0.0;
        }
        let unit = [log.along[0] / log.distance, log.along[1] / log.distance];
        let left = libm::atan2(unit[1], unit[0]);
        let on = self.onward(p, self.tangent(p, unit), log.distance);
        wrap(self.heading(q, on) - left)
    }

    /// The heading of a direction in the frame at `p`, radians from its first
    /// axis.
    pub fn heading(&self, p: Point, t: Tangent) -> f64 {
        let [a, b] = self.frame(p);
        let dot = |u: Tangent| u.0[0] * t.0[0] + u.0[1] * t.0[1] + self.k * u.0[2] * t.0[2];
        libm::atan2(dot(b), dot(a))
    }

    /// Walks straight on and says how far anything carried along turned
    /// against the frames. Goes the long way round when asked to.
    pub fn travel(&self, p: Point, along: [f64; 2]) -> (Point, f64) {
        let d = libm::hypot(along[0], along[1]);
        if d == 0.0 {
            return (p, 0.0);
        }
        // Each piece is well short of halfway round, so its own shortest way
        // is the way walked.
        let pieces = if self.k > 0.0 {
            (d / (0.5 * self.half_turn())).ceil().clamp(1.0, 64.0) as usize
        } else {
            1
        };
        let mut at = p;
        let mut dir = self.tangent(p, [along[0] / d, along[1] / d]);
        let (mut turned, piece) = (0.0, d / pieces as f64);
        for _ in 0..pieces {
            let next = self.settle(self.follow(at, dir, piece));
            turned += self.turn(at, next);
            dir = self.onward(at, dir, piece);
            at = next;
        }
        (at, turned)
    }
}

impl Place {
    pub fn new(space: &Space, chart: [f64; 2], yaw: f64) -> Self {
        Self {
            at: space.point(chart),
            yaw,
        }
    }

    /// A step in the place's own frame (x to its right, z behind it) as parts
    /// along the point's frame.
    pub fn outward(&self, local: [f64; 2]) -> [f64; 2] {
        let (s, c) = (libm::sin(self.yaw), libm::cos(self.yaw));
        let (x, y) = (local[0], -local[1]);
        [x * c - y * s, x * s + y * c]
    }

    /// The other way: parts along the point's frame as a step of its own.
    pub fn inward(&self, along: [f64; 2]) -> [f64; 2] {
        let (s, c) = (libm::sin(self.yaw), libm::cos(self.yaw));
        [along[0] * c + along[1] * s, along[0] * s - along[1] * c]
    }

    /// The same thing moved straight by a step of its own, never turning.
    pub fn moved(&self, space: &Space, local: [f64; 2]) -> Self {
        let (at, turned) = space.travel(self.at, self.outward(local));
        Self {
            at,
            yaw: wrap(self.yaw + turned),
        }
    }

    /// The same thing carried straight to `to`, never turning.
    pub fn carried(&self, space: &Space, to: Point) -> Self {
        Self {
            at: to,
            yaw: wrap(self.yaw + space.turn(self.at, to)),
        }
    }
}

/// What a round of straight legs does to whatever is carried along it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Round {
    pub length: f64,
    /// Radians, counterclockwise from above, against the frames.
    pub turned: f64,
    /// A leg whose ends are opposite each other, so nobody can say which way
    /// it goes.
    pub unsure: bool,
}

/// Follows straight legs from stop to stop.
pub fn round(space: &Space, stops: &[Point]) -> Round {
    let mut out = Round::default();
    for leg in stops.windows(2) {
        let log = space.log(leg[0], leg[1]);
        out.length += log.distance;
        out.unsure |= log.way == Way::Every;
        out.turned += space.turn(leg[0], leg[1]);
    }
    out
}

/// An angle between -π and π.
pub fn wrap(angle: f64) -> f64 {
    let t = std::f64::consts::TAU;
    let a = angle - t * (angle / t).round();
    if a <= -std::f64::consts::PI { a + t } else { a }
}

impl Space {
    /// A point by its place along a line and its distance off it: `place`'s
    /// own x is the line. Lines beside it stay the same distance away, so a
    /// wall built this way is as thick at its ends as in its middle.
    pub fn beside(&self, place: &Place, along: f64, off: f64) -> Point {
        let (su, cu) = (self.sn(along), self.cs(along));
        let (sv, cv) = (self.sn(off), self.cs(off));
        self.local(place, [su * cv, sv], cu * cv)
    }

    /// The point straight out from `place` by a step of its own.
    pub fn out(&self, place: &Place, local: [f64; 2]) -> Point {
        let d = libm::hypot(local[0], local[1]);
        if d == 0.0 {
            return place.at;
        }
        let scale = self.sn(d) / d;
        self.local(place, [local[0] * scale, -local[1] * scale], self.cs(d))
    }

    /// `parts` are `sn` lengths along the place's own axes, `x` and `-z`.
    fn local(&self, place: &Place, parts: [f64; 2], cs: f64) -> Point {
        let along = place.outward([parts[0], -parts[1]]);
        let [a, b] = self.frame(place.at);
        let p = place.at.0;
        self.settle(Point([
            p[0] * cs + a.0[0] * along[0] + b.0[0] * along[1],
            p[1] * cs + a.0[1] * along[0] + b.0[1] * along[1],
            p[2] * cs + self.k * (a.0[2] * along[0] + b.0[2] * along[1]),
        ]))
    }

    /// The reverse of [`Self::beside`]: how far along `place`'s own x line a
    /// point is, and how far off it (to the left, -z).
    pub fn lineup(&self, place: &Place, q: Point) -> [f64; 2] {
        let [a, b] = self.frame(place.at);
        let parts = place.inward([self.part(a, q), self.part(b, q)]);
        let (along, off) = (parts[0], -parts[1]);
        let cs = self.closeness(place.at, q);
        let off = if self.k > 0.0 {
            self.radius * libm::asin((off / self.radius).clamp(-1.0, 1.0))
        } else {
            self.arc(off, 1.0)
        };
        [self.arc_of_ratio(along, cs), off]
    }
}

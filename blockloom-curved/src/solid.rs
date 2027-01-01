//! What stands on the ground: upright blocks and drums, how near they are,
//! what a body meets on its way and what a line of sight hits first.
//!
//! Height is ordinary. The ground curves, up is up everywhere, and a straight
//! line through the air is a straight line over the ground that climbs evenly.

use crate::space::{Place, Point, Space, Way};

/// The outline a solid has seen from above, about its own place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Outline {
    /// Everything within `radius`.
    Disc { radius: f64 },
    /// Everything within `half[1]` of a straight line that runs `half[0]` to
    /// each side of the middle. `across` runs that line along the place's z
    /// instead of its x. The long sides keep their distance from the line, and
    /// the ends are straight.
    Strip { half: [f64; 2], across: bool },
}

impl Outline {
    /// A box's outline. Its line runs the longer way, so a fence is as thick
    /// at its ends as in its middle.
    pub fn of_box(half_x: f64, half_z: f64) -> Self {
        if half_z > half_x {
            Self::Strip {
                half: [half_z, half_x],
                across: true,
            }
        } else {
            Self::Strip {
                half: [half_x, half_z],
                across: false,
            }
        }
    }

    /// The farthest any of it is from its middle.
    pub fn reach(&self, space: &Space) -> f64 {
        match *self {
            Self::Disc { radius } => radius,
            Self::Strip { half, .. } => space.arc(
                libm::hypot(space.sn(half[0]) * space.cs(half[1]), space.sn(half[1])),
                space.cs(half[0]) * space.cs(half[1]),
            ),
        }
    }

    /// Why this can't stand on this ground, or nothing.
    pub fn trouble(&self, space: &Space) -> Option<&'static str> {
        let (long, wide) = match *self {
            Self::Disc { radius } => (radius, radius),
            Self::Strip { half, .. } => (half[0], half[1]),
        };
        if !(long.is_finite() && wide.is_finite() && long > 0.0 && wide > 0.0) {
            return Some("has no size");
        }
        if space.is_sphere() {
            if long >= space.half_turn() * 0.999 {
                return Some("is longer than the way round this ground");
            }
            if matches!(self, Self::Strip { .. }) && wide >= space.half_turn() * 0.499 {
                return Some("is wider than half the way round this ground");
            }
        } else if long > space.limit() || wide > space.limit() {
            return Some("reaches past the edge of this ground");
        }
        None
    }

    /// The place whose x runs along the line.
    fn line(&self, place: &Place) -> Place {
        match self {
            Self::Strip { across: true, .. } => Place {
                at: place.at,
                yaw: place.yaw + std::f64::consts::FRAC_PI_2,
            },
            _ => *place,
        }
    }
}

/// One upright solid: an outline from `low` to `high`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Solid {
    pub place: Place,
    pub outline: Outline,
    pub low: f64,
    pub high: f64,
}

/// How near something is, over the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gap {
    /// Metres to its edge, negative inside.
    pub distance: f64,
    /// Unit direction away from it, along the asking point's own axes.
    pub away: [f64; 2],
}

/// The unit direction at `q` away from `from`.
fn away(space: &Space, q: Point, from: Point) -> Option<[f64; 2]> {
    let log = space.log(q, from);
    (log.distance > 1e-9 && log.way == Way::One)
        .then(|| [-log.along[0] / log.distance, -log.along[1] / log.distance])
}

impl Solid {
    /// How far `q` is from this, over the ground.
    pub fn gap(&self, space: &Space, q: Point) -> Gap {
        match self.outline {
            Outline::Disc { radius } => {
                let log = space.log(q, self.place.at);
                let away = if log.distance > 1e-12 && log.way == Way::One {
                    [-log.along[0] / log.distance, -log.along[1] / log.distance]
                } else {
                    [1.0, 0.0]
                };
                Gap {
                    distance: log.distance - radius,
                    away,
                }
            }
            Outline::Strip { half, .. } => self.strip_gap(space, half, q),
        }
    }

    fn strip_gap(&self, space: &Space, half: [f64; 2], q: Point) -> Gap {
        let line = self.outline.line(&self.place);
        let [u, v] = space.lineup(&line, q);
        let side = if v < 0.0 { -1.0 } else { 1.0 };
        let end = if u < 0.0 { -1.0 } else { 1.0 };
        // The straight end beyond it, as a line of its own.
        let corner_line = Place {
            at: space.beside(&line, end * half[0], 0.0),
            yaw: 0.0,
        };
        let corner_line = Place {
            yaw: line.yaw + space.turn(line.at, corner_line.at) + std::f64::consts::FRAC_PI_2,
            ..corner_line
        };
        let [along_end, off_end] = space.lineup(&corner_line, q);
        // Positive past the end: the end's own left is back along the line.
        let past = -end * off_end;
        let over = v.abs() - half[1];
        let inside_ends = u.abs() <= half[0];
        if inside_ends && over <= 0.0 {
            // Inside: out by the nearer way.
            if over >= past {
                return Gap {
                    distance: over,
                    away: self.off_line(space, &line, u, v, side, q),
                };
            }
            return Gap {
                distance: past,
                away: self.past_end(space, &corner_line, along_end, end, q),
            };
        }
        if inside_ends {
            return Gap {
                distance: over,
                away: self.off_line(space, &line, u, v, side, q),
            };
        }
        if along_end.abs() <= half[1] {
            return Gap {
                distance: past.max(0.0),
                away: self.past_end(space, &corner_line, along_end, end, q),
            };
        }
        let corner = space.beside(&line, end * half[0], side * half[1]);
        let distance = space.distance(q, corner);
        Gap {
            distance,
            away: away(space, q, corner)
                .unwrap_or_else(|| self.off_line(space, &line, u, v, side, q)),
        }
    }

    /// Away from the line, square to it.
    fn off_line(
        &self,
        space: &Space,
        line: &Place,
        u: f64,
        v: f64,
        side: f64,
        q: Point,
    ) -> [f64; 2] {
        // A point a metre's hundredth across the line keeps this steady on it.
        let back = space.beside(line, u, v - side * (0.01 + v.abs() * 0.5));
        away(space, q, back).unwrap_or([1.0, 0.0])
    }

    fn past_end(
        &self,
        space: &Space,
        end_line: &Place,
        along: f64,
        end: f64,
        q: Point,
    ) -> [f64; 2] {
        let off = space.lineup(end_line, q)[1];
        let back = space.beside(end_line, along, off + end * (0.01 + off.abs() * 0.5));
        away(space, q, back).unwrap_or([1.0, 0.0])
    }

    /// Whether two solids overlap, over the ground and in height. `None` when
    /// it is too close to call within `tolerance`.
    pub fn overlaps(&self, space: &Space, other: &Solid, tolerance: f64) -> Option<bool> {
        let rise = (self.low - other.high).max(other.low - self.high);
        if rise > tolerance {
            return Some(false);
        }
        let flat = self.clearance(space, other);
        if flat > tolerance {
            return Some(false);
        }
        if flat.max(rise) < -tolerance {
            return Some(true);
        }
        None
    }

    /// The gap between two outlines, zero or less where they overlap, good to
    /// two millimetres. Two strips are compared by walking round the edge of
    /// one: how near something is never changes faster than you walk, so each
    /// step skips only what can't be nearer than what was found.
    pub fn clearance(&self, space: &Space, other: &Solid) -> f64 {
        let (strip, round) = match (self.outline, other.outline) {
            (Outline::Disc { radius }, _) => {
                return other.gap(space, self.place.at).distance - radius;
            }
            (_, Outline::Disc { radius }) => {
                return self.gap(space, other.place.at).distance - radius;
            }
            _ => (self, other),
        };
        let Outline::Strip { half, .. } = strip.outline else {
            unreachable!("discs are done above")
        };
        // Everything of a strip is within its half width of its line, but its
        // corners are square, so its edges are walked instead of the line.
        let line = strip.outline.line(&strip.place);
        let corners = [
            [-half[0], -half[1]],
            [half[0], -half[1]],
            [half[0], half[1]],
            [-half[0], half[1]],
        ];
        let mut least = round.gap(space, strip.place.at).distance.min(
            // One wholly inside the other has no edge near it.
            strip.gap(space, round.place.at).distance,
        );
        if least < 0.0 {
            return least;
        }
        for i in 0..4 {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            // The long sides curve; as long as the longest of their kind.
            let length = ((a[0] - b[0]).abs() * space.cs(half[1]).max(1.0)) + (a[1] - b[1]).abs();
            let mut t = 0.0;
            let mut steps = 0;
            while t <= 1.0 && steps < 8192 {
                let q = space.beside(&line, a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
                let gap = round.gap(space, q).distance;
                least = least.min(gap);
                if gap <= 0.0 {
                    return least;
                }
                t += ((gap - least + 2.0e-3) / length).max(1.0 / 4096.0);
                steps += 1;
            }
        }
        least
    }
}

/// Where a line of sight starts and which way it goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sight {
    pub from: Point,
    pub height: f64,
    /// Unit direction over the ground, along `from`'s own axes.
    pub along: [f64; 2],
    /// Metres climbed for each metre over the ground.
    pub climb: f64,
    /// How far over the ground it goes.
    pub reach: f64,
}

/// Something a line of sight met.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Met {
    /// Which solid, by its index.
    pub solid: usize,
    /// Metres over the ground.
    pub over: f64,
    /// How often the line went halfway round a sphere before it: 0 is the
    /// near sight of something, 1 the sight of it from behind.
    pub pass: u32,
    pub face: Face,
    pub inside: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    Side,
    End,
    Top,
    Bottom,
    Within,
}

/// Distances along a sight where `a h² - 2 b h + c = 0`, `h` being the tangent
/// of half the distance. Every outline comes down to this, whatever the
/// curvature.
fn roots(space: &Space, a: f64, b: f64, c: f64, reach: f64, out: &mut Vec<f64>) {
    let mut push = |h: f64| {
        let t = if space.is_sphere() {
            2.0 * space.radius() * libm::atan(h / space.radius())
        } else if space.is_flat() {
            2.0 * h
        } else {
            let share = h / space.radius();
            if share.abs() >= 1.0 {
                return;
            }
            2.0 * space.radius() * libm::atanh(share)
        };
        let round = 2.0 * space.half_turn();
        let mut t = t;
        if space.is_sphere() && t < 0.0 {
            t += round;
        }
        while t <= reach {
            if t >= 0.0 {
                out.push(t);
            }
            if !space.is_sphere() {
                break;
            }
            t += round;
        }
    };
    let d = b * b - a * c;
    if d < 0.0 {
        return;
    }
    let root = libm::sqrt(d);
    // The steady pair: one root by adding, the other by dividing.
    let sum = if b >= 0.0 { b + root } else { b - root };
    if sum != 0.0 {
        push(c / sum);
    }
    if a != 0.0 {
        push(sum / a);
    } else if space.is_sphere() {
        push(f64::INFINITY);
    }
}

impl Sight {
    /// The line from one point through the air to another, the short way.
    /// `None` where no one way is shortest.
    pub fn between(space: &Space, from: (Point, f64), to: (Point, f64)) -> Option<Self> {
        let log = space.log(from.0, to.0);
        if log.way == Way::Every {
            return None;
        }
        let d = log.distance;
        Some(if d > 1e-9 {
            Self {
                from: from.0,
                height: from.1,
                along: [log.along[0] / d, log.along[1] / d],
                climb: (to.1 - from.1) / d,
                reach: d,
            }
        } else {
            // Straight up or down: a hair's breadth over the ground.
            let d = 1e-9;
            Self {
                from: from.0,
                height: from.1,
                along: [1.0, 0.0],
                climb: (to.1 - from.1) / d,
                reach: d,
            }
        })
    }

    pub fn at(&self, space: &Space, over: f64) -> (Point, f64) {
        let t = space.tangent(self.from, self.along);
        (
            space.settle(space.follow(self.from, t, over)),
            self.height + self.climb * over,
        )
    }

    /// Where this first enters `solid` at or after its start.
    pub fn meets(&self, space: &Space, index: usize, solid: &Solid) -> Option<Met> {
        let found = |over: f64, face: Face| Met {
            solid: index,
            over,
            pass: if space.is_sphere() {
                (over / space.half_turn()) as u32
            } else {
                0
            },
            face,
            inside: face == Face::Within,
        };
        let within = |over: f64, slack: f64| {
            let (q, y) = self.at(space, over);
            solid.gap(space, q).distance <= slack
                && y >= solid.low - slack
                && y <= solid.high + slack
        };
        if within(0.0, -1e-9) {
            return Some(found(0.0, Face::Within));
        }
        let dir = space.tangent(self.from, self.along);
        let mut sides = Vec::new();
        let mut faces: Vec<(f64, Face)> = Vec::new();
        match solid.outline {
            Outline::Disc { radius } => {
                let c = solid.place.at;
                let v0 = space.versine(space.distance(self.from, c));
                let v1 = space.versine(radius);
                let b = space.part(dir, c);
                roots(
                    space,
                    2.0 - space.curvature() * (v0 + v1),
                    b,
                    v0 - v1,
                    self.reach,
                    &mut sides,
                );
                faces.extend(sides.iter().map(|t| (*t, Face::Side)));
            }
            Outline::Strip { half, .. } => {
                let line = solid.outline.line(&solid.place);
                // How far off a line something is, by its `sn`: linear in the
                // point, so a sight meets it at the roots of the same form.
                let off = |place: &Place, want: f64, out: &mut Vec<f64>| {
                    let left = place.outward([0.0, -1.0]);
                    let n = space.tangent(place.at, left);
                    let p = space.part(n, self.from);
                    // The same measure of the direction itself.
                    let q = n.0[0] * dir.0[0]
                        + n.0[1] * dir.0[1]
                        + space.curvature() * n.0[2] * dir.0[2];
                    roots(
                        space,
                        space.curvature() * (p + want),
                        q,
                        want - p,
                        self.reach,
                        out,
                    );
                };
                for want in [half[1], -half[1]] {
                    sides.clear();
                    off(&line, space.sn(want), &mut sides);
                    faces.extend(sides.iter().filter_map(|t| {
                        let u = space.lineup(&line, self.at(space, *t).0)[0];
                        (u.abs() <= half[0] + 1e-9).then_some((*t, Face::Side))
                    }));
                }
                for end in [1.0, -1.0] {
                    let at = space.beside(&line, end * half[0], 0.0);
                    let end_line = Place {
                        at,
                        yaw: line.yaw + space.turn(line.at, at) + std::f64::consts::FRAC_PI_2,
                    };
                    sides.clear();
                    off(&end_line, 0.0, &mut sides);
                    faces.extend(sides.iter().filter_map(|t| {
                        let u = space.lineup(&end_line, self.at(space, *t).0)[0];
                        (u.abs() <= half[1] + 1e-9).then_some((*t, Face::End))
                    }));
                }
            }
        }
        let (low, high) = (solid.low, solid.high);
        faces.retain(|(t, _)| {
            let y = self.height + self.climb * t;
            y >= low - 1e-9 && y <= high + 1e-9
        });
        if self.climb != 0.0 {
            for (y, face) in [(high, Face::Top), (low, Face::Bottom)] {
                let t = (y - self.height) / self.climb;
                if t >= 0.0
                    && t <= self.reach
                    && solid.gap(space, self.at(space, t).0).distance <= 1e-9
                {
                    faces.push((t, face));
                }
            }
        }
        faces
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(t, face)| found(t, face))
    }

    /// Everything on the way, nearest first. A solid is met once for each time
    /// it is passed, so one seen twice round a sphere is there twice.
    pub fn all(&self, space: &Space, solids: &[Solid]) -> Vec<Met> {
        let mut out = Vec::new();
        for (i, solid) in solids.iter().enumerate() {
            let mut from = *self;
            let mut gone = 0.0;
            while let Some(mut met) = from.meets(space, i, solid) {
                met.over += gone;
                if space.is_sphere() {
                    met.pass = (met.over / space.half_turn()) as u32;
                }
                out.push(met);
                if !space.is_sphere() || out.len() > 4096 {
                    break;
                }
                // On again past it, a full round short of where it was met.
                let on = met.over - gone + 2.0 * solid.outline.reach(space) + 1e-6;
                if on >= from.reach {
                    break;
                }
                let t = space.tangent(from.from, from.along);
                let (at, height) = from.at(space, on);
                let onward = space.onward(from.from, t, on);
                let heading = space.heading(at, onward);
                from = Self {
                    from: at,
                    height,
                    along: [libm::cos(heading), libm::sin(heading)],
                    climb: from.climb,
                    reach: from.reach - on,
                };
                gone += on;
            }
        }
        out.sort_by(|a, b| a.over.total_cmp(&b.over).then(a.solid.cmp(&b.solid)));
        out
    }

    /// The unit normal of the face met, along the meeting point's own axes and
    /// up.
    pub fn normal(&self, space: &Space, solid: &Solid, met: &Met) -> [f64; 3] {
        match met.face {
            Face::Top => [0.0, 1.0, 0.0],
            Face::Bottom => [0.0, -1.0, 0.0],
            Face::Within => {
                let n = libm::sqrt(1.0 + self.climb * self.climb);
                [-self.along[0] / n, -self.climb / n, -self.along[1] / n]
            }
            Face::Side | Face::End => {
                let away = solid.gap(space, self.at(space, met.over).0).away;
                [away[0], 0.0, away[1]]
            }
        }
    }
}

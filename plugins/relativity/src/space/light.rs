//! How a signal gets from one place to another: when, which way, and what
//! that does to its color and its beat.
//!
//! Round a hole this is a light path of the Schwarzschild spacetime between
//! two given places, the one that turns the least. It stays in the plane of
//! the two places and the hole's middle and keeps its sideways reach `b`.

use super::river::Space;
use super::vector::V3;
use std::f64::consts::{FRAC_PI_2, PI};
use std::sync::OnceLock;

/// A signal that got there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Path {
    /// The seconds of `T` it takes.
    pub takes: f64,
    /// Its momentum as it leaves and as it comes, on the river, with its
    /// kept energy as the unit: a photon's, over that energy, times `c`.
    pub leaves: V3,
    pub comes: V3,
    /// How far round the hole it goes, in radians.
    pub turns: f64,
}

/// What someone with momentum `p` (for each unit of mass) measures of a
/// photon's strength, which goes with its color and its beat.
pub fn strength(space: &Space, p: V3, photon: V3) -> f64 {
    space.stretch(p) * photon.length() - p.dot(photon) / space.c
}

/// The shortest way a signal goes, or `None` where none is found: one of the
/// two is at or inside the horizon, or outward from too near it.
pub fn path(space: &Space, from: V3, to: V3) -> Option<Path> {
    let Some(h) = space.hole else {
        let way = to - from;
        let along = way.unit().unwrap_or(V3::ZERO);
        return Some(Path {
            takes: way.length() / space.c,
            leaves: along,
            comes: along,
            turns: 0.0,
        });
    };
    let (a, b) = (from - h.at, to - h.at);
    let (ra, rb) = (a.length() / h.size, b.length() / h.size);
    if !(ra > 1.0 && rb > 1.0) {
        return None;
    }
    let (ea, eb) = (a.unit()?, b.unit()?);
    let side = ea.cross(eb);
    let turns = side.length().atan2(ea.dot(eb));
    let axle = side.unit().unwrap_or_else(|| ea.square());
    let (near, far, out) = if ra <= rb {
        (ra, rb, true)
    } else {
        (rb, ra, false)
    };
    let found = Plane { near, far, out }.solve(turns)?;
    // Sideways at each end, the way it goes round.
    let (sa, sb) = (axle.cross(ea), axle.cross(eb));
    let end = |r: f64, outward: bool, e: V3, s: V3| {
        let drift = r.recip().sqrt();
        let across = found.reach / r;
        let root = found.root(r, near, far);
        let radial = if outward {
            (drift + root) / ((1.0 - drift) * (1.0 + drift))
        } else {
            (across * across - 1.0) / (drift + root)
        };
        e * radial + s * across
    };
    let (near_out, far_out) = found.ways(out);
    let (leaves, comes) = if out {
        (end(ra, near_out, ea, sa), end(rb, far_out, eb, sb))
    } else {
        (end(ra, far_out, ea, sa), end(rb, near_out, eb, sb))
    };
    Some(Path {
        takes: found.takes * h.size / space.c,
        leaves,
        comes,
        turns,
    })
}

/// Two distances from a hole of size 1, and whether the signal starts at the
/// nearer one.
struct Plane {
    near: f64,
    far: f64,
    out: bool,
}

/// Where along its way a path turns round.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Turn {
    /// It only ever goes outward, or only inward.
    No,
    /// It dips in to this distance first.
    In(f64),
    /// It rises to this distance, too near the hole to leave, and falls back.
    Out(f64),
}

struct Found {
    reach: f64,
    turn: Turn,
    takes: f64,
}

/// The reach that only just goes round for ever.
fn edge() -> f64 {
    27f64.sqrt() / 2.0
}

fn fall(r: f64) -> f64 {
    1.0 - 1.0 / r
}

/// The distances where a path of this reach turns: the outer one, which one
/// from afar dips to, and the inner one, which one from inside rises to.
fn turning(reach: f64) -> (f64, f64) {
    let angle = (1.0 - 27.0 / (2.0 * reach * reach)).clamp(-1.0, 1.0).acos();
    let at = |k: f64| {
        let mut u = (1.0 + 2.0 * ((angle + k * 2.0 * PI) / 3.0).cos()) / 3.0;
        for _ in 0..2 {
            let slope = 2.0 * u - 3.0 * u * u;
            if slope.abs() > 1e-9 {
                u -= (u * u - u * u * u - 1.0 / (reach * reach)) / slope;
            }
        }
        1.0 / u
    };
    (at(2.0), at(0.0))
}

impl Found {
    /// What is left of the path's speed in or out at `r`: 0 where it turns.
    fn root(&self, r: f64, near: f64, far: f64) -> f64 {
        let square = match self.turn {
            Turn::In(at) => apart(self.reach, at, r, r - at),
            Turn::Out(at) => apart(self.reach, at, r, r - at),
            Turn::No => 1.0 - self.reach * self.reach * fall(r) / (r * r),
        };
        let _ = (near, far);
        square.max(0.0).sqrt()
    }

    /// Whether it goes outward at the nearer and at the farther end.
    fn ways(&self, out: bool) -> (bool, bool) {
        match (self.turn, out) {
            (Turn::No, _) => (out, out),
            // In from the near place, round and out; or the same backward.
            (Turn::In(_), true) => (false, true),
            (Turn::In(_), false) => (true, false),
            (Turn::Out(_), true) => (true, false),
            (Turn::Out(_), false) => (false, true),
        }
    }
}

/// `1 - reach^2 (1 - 1/r) / r^2` at `r`, a distance `off` past the turning
/// place `at`, without losing the small difference.
fn apart(reach: f64, at: f64, r: f64, off: f64) -> f64 {
    let (u, v) = (1.0 / at, 1.0 / r);
    // `u - v`, from the distance rather than from the two.
    let gap = off / (at * r);
    reach * reach * gap * ((u + v) - (u * u + u * v + v * v))
}

impl Plane {
    /// The path that goes `turns` round.
    fn solve(&self, turns: f64) -> Option<Found> {
        // Sorted by the angle it leaves the nearer place at, from straight
        // out (0) through level to the last that still gets away.
        let last = self.last()?;
        let (mut low, mut high) = (0.0, last);
        if turns < 1e-12 {
            return self.along(0.0).map(|(_, found)| found);
        }
        // Straight lines are a good first guess.
        let flat = (self.far * turns.sin()).atan2(self.far * turns.cos() - self.near);
        let mut guess = flat.clamp(0.0, last * 0.98);
        let mut ends = (-turns, f64::INFINITY);
        for i in 0..80 {
            let Some((got, found)) = self.along(guess) else {
                high = guess;
                guess = (low + high) / 2.0;
                continue;
            };
            let off = got - turns;
            if off.abs() < 1e-11 || high - low < 1e-15 {
                return Some(found);
            }
            if off < 0.0 {
                (low, ends.0) = (guess, off);
            } else {
                (high, ends.1) = (guess, off);
            }
            let line = low - ends.0 * (high - low) / (ends.1 - ends.0);
            let inside = line > low + 0.01 * (high - low) && line < high - 0.01 * (high - low);
            guess = if ends.1.is_finite() && (inside || i % 3 != 2) && line > low && line < high {
                line
            } else if ends.1.is_finite() {
                (low + high) / 2.0
            } else {
                // Not past it yet: lean toward the last one.
                guess + (high - guess) * 0.5
            };
        }
        let (got, found) = self.along((low + high) / 2.0)?;
        ((got - turns).abs() < 1e-7).then_some(found)
    }

    /// The steepest angle that still gets there, just short of circling.
    fn last(&self) -> Option<f64> {
        let level = self.near / fall(self.near).sqrt();
        if self.near >= 1.5 {
            return Some(PI - (edge() / level).min(1.0).asin());
        }
        if self.far >= 1.5 {
            return Some((edge() / level).min(1.0).asin());
        }
        // Both within the circle: as far as it can lean and still rise to the
        // far one, and then back up to where it rises farther and falls back.
        Some(2.0 * self.lean() - (edge() / level).min(1.0).asin())
    }

    /// Within the circle, the angle at which a path just rises to the far
    /// place.
    fn lean(&self) -> f64 {
        let level = |r: f64| r / fall(r).sqrt();
        (level(self.far) / level(self.near)).min(1.0).asin()
    }

    /// How far round a path leaving at `angle` goes, and what it is. Within
    /// the circle, angles past the lean are those that fall back.
    fn along(&self, angle: f64) -> Option<(f64, Found)> {
        let (near, far) = (self.near, self.far);
        let level = near / fall(near).sqrt();
        let falls_back = far < 1.5 && angle > self.lean();
        let angle = if falls_back {
            2.0 * self.lean() - angle
        } else {
            angle
        };
        let reach = level * angle.sin();
        let (mut turn, mut legs) = (Turn::No, [(near, far, 0.0), (0.0, 0.0, 0.0)]);
        let mut count = 1;
        if near >= 1.5 {
            if angle > FRAC_PI_2 {
                let at = turning(reach).0.min(near);
                (turn, count) = (Turn::In(at), 2);
                legs = [(at, near, at), (at, far, at)];
            } else if reach > edge() {
                // It would have turned farther in than it starts.
                legs[0].2 = turning(reach).0.min(near);
            }
        } else if reach > edge() {
            let at = turning(reach).1.max(far);
            legs[0].2 = at;
            if falls_back {
                (turn, count) = (Turn::Out(at), 2);
                legs = [(near, at, at), (far, at, at)];
            }
        }
        if near < 1.5 && far > 1.5 {
            // It is slowest to get on right at the circle: end a leg there.
            count = 2;
            legs = [(near, 1.5, 0.0), (1.5, far, 0.0)];
        }
        let (mut round, mut takes) = (0.0, 0.0);
        for (i, (from, to, at)) in legs[..count].iter().enumerate() {
            // The first of two legs is the one on the near side.
            let outward = match turn {
                Turn::Out(_) => (i == 0) == self.out,
                Turn::In(_) => (i == 1) == self.out,
                Turn::No => self.out,
            };
            let (r, t) = leg(reach, *from, *to, *at, outward);
            round += r;
            takes += t;
        }
        round
            .is_finite()
            .then_some((round, Found { reach, turn, takes }))
    }
}

/// How far round and how long a path goes between two distances. `at` is
/// where it would turn, 0 for nowhere.
fn leg(reach: f64, from: f64, to: f64, at: f64, outward: bool) -> (f64, f64) {
    let half = (to - from) / 2.0;
    if half <= 0.0 {
        return (0.0, 0.0);
    }
    let (mut round, mut takes) = (0.0, 0.0);
    for node in nodes() {
        // From whichever end is nearer, so neither loses its last digits.
        let up = half * node.gap;
        let r = if node.low { from + up } else { to - up };
        let square = if at > 0.0 {
            let off = if node.low {
                (from - at) + up
            } else {
                (to - at) - up
            };
            apart(reach, at, r, off)
        } else {
            1.0 - reach * reach * fall(r) / (r * r)
        };
        let root = square.max(1e-300).sqrt();
        let drift = r.recip().sqrt();
        let side = reach * reach / (r * r * root * (1.0 + root));
        round += node.weight * reach / (r * r * root);
        takes += node.weight
            * (side
                + if outward {
                    1.0 / (1.0 - drift)
                } else {
                    1.0 / (1.0 + drift)
                });
    }
    (round * half, takes * half)
}

struct Node {
    /// Whether it is in the lower half.
    low: bool,
    /// How far from that end, where the whole is 2 long.
    gap: f64,
    weight: f64,
}

/// Places to sample so an end where the sum runs off is no trouble
/// (Takahasi and Mori's double exponential rule).
fn nodes() -> &'static [Node] {
    static NODES: OnceLock<Vec<Node>> = OnceLock::new();
    NODES.get_or_init(|| {
        const STEP: f64 = 0.125;
        (-28..=28)
            .map(|i| {
                let t = f64::from(i) * STEP;
                let y = FRAC_PI_2 * t.sinh();
                // `1 - tanh|y|`.
                let gap = 2.0 / (1.0 + (2.0 * y.abs()).exp());
                Node {
                    low: i < 0,
                    gap,
                    weight: STEP * FRAC_PI_2 * t.cosh() / (y.cosh() * y.cosh()),
                }
            })
            .collect()
    })
}

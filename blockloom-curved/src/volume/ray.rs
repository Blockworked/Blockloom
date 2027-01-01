//! Lines of sight.

use super::shape::{Cut, nearest};
use super::{Core, Pose, Shape, V3, V4, Volume, dot3, len3, mul3};

/// A straight line from a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ray {
    pub from: V4,
    /// Its direction there, of length 1, in the space around.
    pub ahead: V4,
}

/// Where a line of sight enters a solid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sighted {
    /// Metres along the line.
    pub distance: f64,
    pub at: V4,
    /// The way out of the surface there, in the solid's own directions at
    /// the spot.
    pub normal: V3,
    /// 0 for a thing seen the near way, 1 past the far side of a sphere.
    pub pass: u32,
}

impl Ray {
    /// The line ahead of something that looks along one of its own
    /// directions.
    pub fn of(pose: &Pose, ahead: V3) -> Self {
        let n = len3(ahead).max(1e-300);
        Self {
            from: pose.at(),
            ahead: pose.along(mul3(ahead, 1.0 / n)),
        }
    }

    pub fn at(&self, space: &Volume, distance: f64) -> V4 {
        let d = distance / space.radius;
        let (s, c) = (space.sn(d), space.cs(d));
        space.settle(std::array::from_fn(|i| {
            c * self.from[i] + s * self.ahead[i]
        }))
    }

    /// Every place within `reach` metres where this enters a solid, nearest
    /// first. It doesn't count being inside one at the start.
    pub fn meets(&self, space: &Volume, shape: &Shape, on: &Pose, reach: f64) -> Vec<Sighted> {
        let back = space.back(on);
        let (e, u) = (back.of(self.from), back.of(self.ahead));
        let local = Self { from: e, ahead: u };
        let found = match shape.core {
            Core::Block(half) if shape.skin <= 0.0 => local.block(space, half, reach),
            _ => local.round(space, shape, reach),
        };
        found
            .into_iter()
            .map(|(distance, normal)| Sighted {
                distance,
                at: self.at(space, distance),
                normal,
                pass: u32::from(distance > space.half_turn()),
            })
            .collect()
    }

    /// A block is where six flat sheets are all on one side, and along a
    /// straight line each of them is crossed at a root known exactly.
    fn block(&self, space: &Volume, half: V3, reach: f64) -> Vec<(f64, V3)> {
        let cut = Cut::of(space, half);
        // Sheet `i` on side `s`: s * p[i] - k[i] * p[3] <= 0.
        let sheet = |p: V4, i: usize, s: f64| s * p[i] - cut.0[i] * p[3];
        let most = reach / space.radius;
        let mut roots: Vec<(f64, usize, f64)> = Vec::new();
        for i in 0..3 {
            for s in [1.0, -1.0] {
                let (a, b) = (sheet(self.from, i, s), sheet(self.ahead, i, s));
                // a * cs(t) + b * sn(t) = 0, going down.
                if space.k > 0.0 {
                    let first = libm::atan2(-a, b);
                    for turn in 0..4 {
                        let t = first + std::f64::consts::PI * f64::from(turn);
                        let falls = b * libm::cos(t) - a * libm::sin(t) < 0.0;
                        if t >= 0.0 && t <= most && falls {
                            roots.push((t, i, s));
                        }
                    }
                } else if a > 0.0 && b < 0.0 {
                    let tau = -a / b;
                    let t = if space.k < 0.0 {
                        if tau >= 1.0 {
                            continue;
                        }
                        libm::atanh(tau)
                    } else {
                        tau
                    };
                    if t <= most {
                        roots.push((t, i, s));
                    }
                }
            }
        }
        roots.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out: Vec<(f64, V3)> = Vec::new();
        for (t, i, s) in roots {
            let (sn, cs) = (space.sn(t), space.cs(t));
            let p: V4 = std::array::from_fn(|c| cs * self.from[c] + sn * self.ahead[c]);
            let in_all = p[3] > 0.0
                && (0..3).all(|j| j == i || p[j].abs() <= cut.0[j] * p[3] + 1e-12);
            if in_all {
                let mut normal = [0.0; 3];
                normal[i] = s;
                let d = t * space.radius;
                // Right on an edge it enters by two faces at once.
                if out.last().is_none_or(|(last, _)| d - last > 1e-9) {
                    out.push((d, normal));
                }
            }
        }
        out
    }

    /// Round things, by steps that are proven to touch nothing.
    fn round(&self, space: &Volume, shape: &Shape, reach: f64) -> Vec<(f64, V3)> {
        let gap = |t: f64| {
            let p = self.at(space, t);
            let c = nearest(space, &shape.core, p);
            (space.distance(p, c) - shape.skin, p, c)
        };
        let most = if space.k > 0.0 {
            reach.min(2.0 * space.half_turn())
        } else {
            reach
        };
        let mut out = Vec::new();
        let mut t = 0.0;
        for _ in 0..2048 {
            if t > most {
                break;
            }
            let (d, p, c) = gap(t);
            if d < 1e-7 * space.radius.max(1.0) {
                if t > 0.0 || d > 0.0 {
                    let here = space.go(space.log(p).along);
                    let way = space.way(&here, c).along;
                    let n = len3(way);
                    out.push((t, mul3(way, -1.0 / n.max(1e-300))));
                }
                if space.k <= 0.0 {
                    break;
                }
                // Out the other side, to see it once more from behind.
                let mut beyond = t + shape.skin * 0.5;
                while beyond < most && gap(beyond).0 < 1e-5 {
                    beyond += shape.skin * 0.25 + 1e-3;
                }
                t = beyond;
                continue;
            }
            t += d;
        }
        out
    }
}

/// How much of a direction goes against another.
pub(super) fn against(a: V3, b: V3) -> f64 {
    -dot3(a, b)
}

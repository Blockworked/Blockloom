//! Solids, and how near they are to each other.
//!
//! A solid is a core with a round skin: a point makes a ball, a stretch of a
//! straight line a capsule, and a block a block. The nearest spot of each core
//! to any point is known exactly, and two cores are brought together by going
//! back and forth between them, which for solids without dents ends at the
//! nearest pair in every one of these spaces.

use super::{Pose, V3, V4, Volume, len3, mul3};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Core {
    Point,
    /// Half its length, along up.
    Line(f64),
    /// Half its size along each of its axes. Every face is flat in the
    /// space's own sense: a straight line between two of its points stays in
    /// it.
    Block(V3),
}

/// A solid in its own place, metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub core: Core,
    /// How thick the skin round the core is.
    pub skin: f64,
}

/// How near one thing is to another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gap {
    /// Metres between their skins, below zero where they overlap.
    pub distance: f64,
    /// The way out from the second to the first, in the first one's own
    /// directions, of length 1.
    pub away: V3,
    /// The nearest spot of the second one's skin.
    pub at: V4,
}

impl Shape {
    pub fn ball(radius: f64) -> Self {
        Self {
            core: Core::Point,
            skin: radius,
        }
    }

    /// An upright capsule, `height` from end to end.
    pub fn capsule(radius: f64, height: f64) -> Self {
        let half = (height * 0.5 - radius).max(0.0);
        Self {
            core: if half > 1e-6 {
                Core::Line(half)
            } else {
                Core::Point
            },
            skin: radius,
        }
    }

    pub fn block(half: V3) -> Self {
        Self {
            core: Core::Block(half),
            skin: 0.0,
        }
    }

    /// A block whose corners are a little round, which touches others
    /// before its core does.
    pub fn eased(half: V3, skin: f64) -> Self {
        let skin = skin.min(half.iter().fold(f64::INFINITY, |a, b| a.min(*b)) * 0.5);
        Self {
            core: Core::Block(half.map(|h| h - skin)),
            skin,
        }
    }

    /// The farthest any of it is from its middle.
    pub fn reach(&self, space: &Volume) -> f64 {
        self.skin
            + match self.core {
                Core::Point => 0.0,
                Core::Line(half) => half,
                Core::Block(half) => {
                    let t = len3(half.map(|h| space.tn(h / space.radius)));
                    space.radius
                        * if space.k < 0.0 {
                            libm::atanh(t.min(1.0 - 1e-12))
                        } else if space.k > 0.0 {
                            libm::atan(t)
                        } else {
                            t
                        }
                }
            }
    }
}

/// A block measured where straight is drawn straight.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cut(pub V3);

impl Cut {
    pub fn of(space: &Volume, half: V3) -> Self {
        Self(half.map(|h| space.tn(h / space.radius)))
    }

    pub fn holds(&self, p: V4) -> bool {
        p[3] > 0.0 && (0..3).all(|i| p[i].abs() <= self.0[i] * p[3] * (1.0 + 1e-12))
    }
}

/// The nearest point of a core to `p`, both in the core's own place.
pub(super) fn nearest(space: &Volume, core: &Core, p: V4) -> V4 {
    match core {
        Core::Point => [0.0, 0.0, 0.0, 1.0],
        Core::Line(half) => {
            let k = space.tn(half / space.radius);
            let t = if p[3] > 0.0 {
                (p[1] / p[3]).clamp(-k, k)
            } else {
                // Past a quarter of the way round, the nearer end.
                k.copysign(p[1])
            };
            space.settle([0.0, t, 0.0, 1.0])
        }
        Core::Block(half) => on_block(space, &Cut::of(space, *half), p),
    }
}

/// The nearest point of a block. It looks the same mirrored, so only the
/// corner that `p` is on the side of counts, and of that three faces, three
/// edges and the corner itself.
fn on_block(space: &Volume, cut: &Cut, p: V4) -> V4 {
    if cut.holds(p) {
        return p;
    }
    let k = cut.0;
    let sign = [0, 1, 2].map(|i| 1.0f64.copysign(p[i]));
    let q = [p[0].abs(), p[1].abs(), p[2].abs(), p[3]];
    let corner = space.settle([k[0], k[1], k[2], 1.0]);
    let mut best = (space.distance(q, corner), corner);
    let mut offer = |c: V4| {
        let d = space.distance(q, c);
        if d < best.0 {
            best = (d, c);
        }
    };
    for i in 0..3 {
        let (j, l) = ((i + 1) % 3, (i + 2) % 3);
        // The sheet of the face across axis i.
        let on = if space.k == 0.0 {
            let mut on = q;
            on[i] = k[i];
            on
        } else {
            let w = if space.k < 0.0 { k[i] } else { -k[i] };
            let n = libm::sqrt(1.0 + space.k * k[i] * k[i]);
            let mut normal = [0.0; 4];
            normal[i] = 1.0 / n;
            normal[3] = w / n;
            let off = space.dot(q, normal);
            std::array::from_fn(|c| q[c] - off * normal[c])
        };
        if on[3] > 1e-12 && on[j].abs() <= k[j] * on[3] && on[l].abs() <= k[l] * on[3] {
            offer(space.settle(on));
        }
        // The edge along axis i, at the top of the other two.
        let n2 = 1.0 + space.k * (k[j] * k[j] + k[l] * k[l]);
        let share = if space.k == 0.0 {
            q[3]
        } else {
            (space.k * (q[j] * k[j] + q[l] * k[l]) + q[3]) / n2
        };
        if share > 1e-12 {
            let mut on = [0.0, 0.0, 0.0, 1.0];
            on[j] = k[j];
            on[l] = k[l];
            on[i] = (q[i] / share).min(k[i]);
            offer(space.settle(on));
        }
    }
    [
        best.1[0] * sign[0],
        best.1[1] * sign[1],
        best.1[2] * sign[2],
        best.1[3],
    ]
}

/// How far inside a block a point is, and the way out, in the block's own
/// directions at that point.
fn out_of_block(space: &Volume, half: V3, p: V4) -> (f64, V4) {
    let k = Cut::of(space, half).0;
    let mut best = (f64::INFINITY, [0.0; 4]);
    for i in 0..3 {
        let side = 1.0f64.copysign(p[i]);
        let w = if space.k < 0.0 {
            k[i]
        } else if space.k > 0.0 {
            -k[i]
        } else {
            0.0
        };
        let n = libm::sqrt(1.0 + space.k * k[i] * k[i]);
        let mut normal = [0.0; 4];
        normal[i] = side / n;
        normal[3] = w / n;
        let s = if space.k == 0.0 {
            p[i].abs() - k[i]
        } else {
            space.dot(p, normal)
        };
        let deep = -space.radius
            * if space.k < 0.0 {
                libm::asinh(s)
            } else if space.k > 0.0 {
                libm::asin(s.clamp(-1.0, 1.0))
            } else {
                s
            };
        if deep < best.0 {
            // Within the space at p.
            let away = if space.k == 0.0 {
                normal
            } else {
                std::array::from_fn(|c| normal[c] - space.k * s * p[c])
            };
            let n = libm::sqrt(space.dot(away, away).max(1e-300));
            best = (deep, away.map(|v| v / n));
        }
    }
    best
}

/// The same for a stretch of a line: out the nearest side.
fn aside(space: &Volume, a: &Pose, b: &Pose) -> V3 {
    // Any way that isn't along either of them.
    let other = space.times(&space.back(a), b);
    let up = [other.0[1][0], other.0[1][1], other.0[1][2]];
    let cross = [up[2], 0.0, -up[0]];
    let n = len3(cross);
    if n > 1e-6 {
        mul3(cross, 1.0 / n)
    } else {
        [1.0, 0.0, 0.0]
    }
}

/// How near `b` is to `a`.
pub fn gap(space: &Volume, a: &Shape, at: &Pose, b: &Shape, on: &Pose) -> Gap {
    let to_a = space.back(at);
    let (pa, pb) = closest(space, &a.core, at, &b.core, on);
    let last = space.distance(pa, pb);
    if last < 1e-7 {
        // The cores themselves overlap.
        return sunk(space, a, at, b, on, pa);
    }
    let here = space.go(space.log(to_a.of(pa)).along);
    let way = space.way(&space.times(at, &here), pb);
    // Carried back to the middle of the first, where its directions are.
    let away = mul3(way.along, -1.0 / way.distance.max(1e-300));
    let skin = space.travel(
        &space.times(at, &here),
        mul3(away, -(way.distance - b.skin)),
    );
    Gap {
        distance: last - a.skin - b.skin,
        away,
        at: skin.at(),
    }
}

/// The nearest spots of two cores, as far as one is from the other.
fn closest(space: &Volume, a: &Core, at: &Pose, b: &Core, on: &Pose) -> (V4, V4) {
    let (to_a, to_b) = (space.back(at), space.back(on));
    let on_b = |p: V4| on.of(nearest(space, b, to_b.of(p)));
    let on_a = |p: V4| at.of(nearest(space, a, to_a.of(p)));
    match (a, b) {
        (Core::Point, _) => (at.at(), on_b(at.at())),
        (_, Core::Point) => (on_a(on.at()), on.at()),
        (Core::Line(half), _) => {
            let p = along_line(space, at, *half, on_b);
            (p, on_b(p))
        }
        (_, Core::Line(half)) => {
            let p = along_line(space, on, *half, on_a);
            (on_a(p), p)
        }
        (Core::Block(_), Core::Block(_)) => {
            // From the one to the other and back only ever brings them
            // nearer, but between faces that are almost side by side it
            // creeps. So each time it also tries going on the same way for
            // as long as that helps.
            let far = |p: V4| space.distance(p, on_b(p));
            let mut p = on_a(on.at());
            let mut best = far(p);
            for _ in 0..64 {
                let was = best;
                let mut next = on_a(on_b(p));
                let mut d = far(next);
                let here = space.go(space.log(p).along);
                let way = space.way(&here, next).along;
                let mut by = 2.0;
                while len3(way) * by < 4.0 * space.radius && len3(way) > 1e-12 {
                    let q = on_a(space.travel(&here, mul3(way, by)).at());
                    let e = far(q);
                    if e >= d {
                        break;
                    }
                    (next, d) = (q, e);
                    by *= 2.0;
                }
                if d < best {
                    (p, best) = (next, d);
                }
                if was - best < 1e-10 || best < 1e-9 {
                    break;
                }
            }
            (p, on_b(p))
        }
    }
}

/// The spot of a stretch of a straight line that is nearest to something
/// without dents. Going along the line it only ever gets nearer and then
/// farther.
fn along_line(space: &Volume, on: &Pose, half: f64, other: impl Fn(V4) -> V4) -> V4 {
    let spot = |t: f64| on.of(space.go([0.0, t, 0.0]).at());
    let far = |t: f64| {
        let p = spot(t);
        space.distance(p, other(p))
    };
    const GOLD: f64 = 0.618_033_988_749_894_9;
    let (mut lo, mut hi) = (-half, half);
    let (mut a, mut b) = (hi - GOLD * (hi - lo), lo + GOLD * (hi - lo));
    let (mut fa, mut fb) = (far(a), far(b));
    while hi - lo > 1e-7 {
        if fa <= fb {
            (hi, b, fb) = (b, a, fa);
            a = hi - GOLD * (hi - lo);
            fa = far(a);
        } else {
            (lo, a, fa) = (a, b, fb);
            b = lo + GOLD * (hi - lo);
            fb = far(b);
        }
    }
    // The ends are common answers, and exact ones.
    let t = [-half, half, (lo + hi) * 0.5]
        .into_iter()
        .min_by(|x, y| far(*x).total_cmp(&far(*y)))
        .unwrap_or(0.0);
    spot(t)
}

/// Two whose cores overlap: out by the nearest face.
fn sunk(space: &Volume, a: &Shape, at: &Pose, b: &Shape, on: &Pose, p: V4) -> Gap {
    let to_a = space.back(at);
    let (deep, away) = match (b.core, a.core) {
        (Core::Block(half), _) => {
            // By the middle of the first, which is what has to come out.
            let middle = space.back(on).of(at.at());
            let from = if Cut::of(space, half).holds(middle) {
                middle
            } else {
                space.back(on).of(p)
            };
            let (deep, out) = out_of_block(space, half, from);
            (deep, on.of(out))
        }
        (_, Core::Block(half)) => {
            let (deep, out) = out_of_block(space, half, to_a.of(on.at()));
            (deep, at.of(out).map(|v| -v))
        }
        _ => {
            let out = aside(space, at, on);
            (0.0, at.along(out))
        }
    };
    let local = to_a.of(away);
    let n = len3([local[0], local[1], local[2]]).max(1e-300);
    Gap {
        distance: -(deep + a.skin + b.skin),
        away: [local[0] / n, local[1] / n, local[2] / n],
        at: p,
    }
}

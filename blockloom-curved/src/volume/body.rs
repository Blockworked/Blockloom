//! Moving through solids with a size of one's own.
//!
//! A step is cut so that nothing can be passed through however long it is:
//! each piece is no longer than what was found to be clear. What is moved may
//! turn, and what stands in the way may be moving itself.

use super::ray::against;
use super::shape::{gap, nearest};
use super::{Gap, Pose, Ray, Shape, Sighted, V3, V4, Volume, add3, len3, mul3};

/// Something in the way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Other {
    pub shape: Shape,
    pub pose: Pose,
    /// Where it was when the step began, if it moves during it.
    pub before: Option<Pose>,
}

/// Solids in one space.
#[derive(Debug, Clone)]
pub struct World {
    pub space: Volume,
    pub others: Vec<Other>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Body {
    pub shape: Shape,
    /// How far it keeps from things, so that it can slide along them.
    pub clear: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Touch {
    pub other: usize,
    /// The way out of it, in the body's own directions.
    pub away: V3,
    pub at: V4,
    /// Metres gone when it was met.
    pub gone: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stuck {
    /// It went all the way, or slid as far as it could.
    No,
    /// It ran out of pieces before it was sure, and stopped short.
    Unsure,
    /// It is caught between things with no way out.
    Caught,
}

/// What became of a step.
#[derive(Debug, Clone, PartialEq)]
pub struct Moved {
    pub pose: Pose,
    /// The velocity left over, in its own directions.
    pub left: V3,
    pub touches: Vec<Touch>,
    pub length: f64,
    pub stuck: Stuck,
}

impl Other {
    pub fn still(shape: Shape, pose: Pose) -> Self {
        Self {
            shape,
            pose,
            before: None,
        }
    }

    fn when(&self, space: &Volume, share: f64) -> Pose {
        match &self.before {
            Some(before) if share < 1.0 => space.between(before, &self.pose, share),
            _ => self.pose,
        }
    }

    /// The farthest any of it goes during the step.
    fn sways(&self, space: &Volume) -> f64 {
        let Some(before) = &self.before else {
            return 0.0;
        };
        let (along, turn) = space.type_out(&space.times(&space.back(before), &self.pose));
        let reach = self.shape.reach(space) / space.radius;
        let wide = if space.k < 0.0 { space.cs(reach) } else { 1.0 };
        let round = if space.k > 0.0 {
            reach
        } else {
            space.sn(reach)
        };
        len3(along) * wide + super::angle(turn) * round * space.radius
    }
}

impl World {
    pub fn new(space: Volume) -> Self {
        Self {
            space,
            others: Vec::new(),
        }
    }

    /// Everything a line of sight enters, nearest first.
    pub fn sight(
        &self,
        ray: &Ray,
        reach: f64,
        skip: &dyn Fn(usize) -> bool,
    ) -> Vec<(usize, Sighted)> {
        let mut out: Vec<(usize, Sighted)> = Vec::new();
        for (i, other) in self.others.iter().enumerate() {
            if !skip(i) {
                let met = ray.meets(&self.space, &other.shape, &other.pose, reach);
                out.extend(met.into_iter().map(|m| (i, m)));
            }
        }
        out.sort_by(|a, b| a.1.distance.total_cmp(&b.1.distance).then(a.0.cmp(&b.0)));
        out
    }

    /// How far a body's middle is from what is under something's skin.
    fn face(&self, pose: &Pose, other: &Other, on: &Pose) -> f64 {
        let spot = self.space.back(on).of(pose.at());
        (self.space).distance(spot, nearest(&self.space, &other.shape.core, spot))
    }

    /// The nearest thing within `within` metres of a body, at a moment of the
    /// step.
    pub fn nearest(
        &self,
        shape: &Shape,
        pose: &Pose,
        within: f64,
        share: f64,
        skip: &dyn Fn(usize) -> bool,
    ) -> Option<(usize, Gap)> {
        let reach = shape.reach(&self.space);
        let mut best: Option<(usize, Gap)> = None;
        for (i, other) in self.others.iter().enumerate() {
            if skip(i) {
                continue;
            }
            let on = other.when(&self.space, share);
            let most = best.map_or(within, |(_, g)| g.distance);
            let apart = self.space.distance(pose.at(), on.at());
            if apart - reach - other.shape.reach(&self.space) > most {
                continue;
            }
            // Long walls reach far, but most of a wall is nowhere near.
            if self.face(pose, other, &on) - reach - other.shape.skin > most {
                continue;
            }
            let found = gap(&self.space, shape, pose, &other.shape, &on);
            if found.distance < most {
                best = Some((i, found));
            }
        }
        best
    }

    /// The first thing a body meets on a straight way, and how far along.
    /// `turn` is how much it turns on the way, in radians.
    #[allow(clippy::too_many_arguments)]
    fn sweep(
        &self,
        body: &Body,
        from: &Pose,
        along: V3,
        began: f64,
        share: f64,
        skip: &dyn Fn(usize) -> bool,
    ) -> Swept {
        let space = &self.space;
        let length = len3(along);
        let reach = body.shape.reach(space) / space.radius;
        // No part of it goes farther than this much per metre of its middle.
        let wide = if space.k < 0.0 { space.cs(reach) } else { 1.0 };
        // How much a straight way can bend toward something in a metre.
        let bend = if space.k == 0.0 {
            0.0
        } else {
            2.0 * (wide + space.tn(reach.min(1.0))) / space.radius
        };
        // Each thing in reach, how fast the two can near each other at most,
        // and how far along the way it is known to be clear.
        let mut near: Vec<(usize, f64, f64)> = Vec::new();
        for (i, other) in self.others.iter().enumerate() {
            let rate = length * wide
                + match &other.before {
                    Some(_) => other.sways(space) * share,
                    None => 0.0,
                };
            if rate < 1e-12 || skip(i) {
                continue;
            }
            let on = other.when(space, began);
            let room = rate + body.clear * 2.0 + body.shape.reach(space);
            if space.distance(from.at(), on.at()) > room + other.shape.reach(space)
                || self.face(from, other, &on) > room + other.shape.skin
            {
                continue;
            }
            near.push((i, rate, 0.0));
        }
        for _ in 0..1024 {
            let Some(next) = (near.iter_mut()).min_by(|a, b| a.2.total_cmp(&b.2)) else {
                return Swept::clear(1.0);
            };
            let (i, rate, gone) = *next;
            if gone >= 1.0 {
                return Swept::clear(1.0);
            }
            let other = &self.others[i];
            let apart = |gone: f64| {
                let here = space.travel(from, mul3(along, gone));
                let on = other.when(space, began + share * gone);
                gap(space, &body.shape, &here, &other.shape, &on)
            };
            let found = apart(gone);
            let into = against(along, found.away);
            let mut sure = 0.0;
            if found.distance <= body.clear * 1.001 {
                // Something coming at it meets it whichever way it goes, but
                // not one that goes along with it.
                let comes = other.before.is_some() && gone < 1.0 && {
                    let soon = (gone + 0.05).min(1.0);
                    let nearer = found.distance - apart(soon).distance;
                    nearer * (1.0 - gone) / (soon - gone) > body.clear * 0.05
                };
                if other.before.is_some() && !comes {
                    sure = 0.05;
                }
                // A straight way along a face bends toward it or away. A
                // little of what is kept clear is there to be used up so.
                let deep =
                    into * (1.0 - gone) > body.clear * 0.25 || found.distance <= body.clear * 0.5;
                if (deep && into > 1e-9 * length.max(1e-9)) || comes {
                    return Swept {
                        gone,
                        met: Some((i, found)),
                        unsure: false,
                    };
                }
            }
            // Up to where it could touch at the soonest, or a little into what
            // it keeps clear.
            let clear = (found.distance - body.clear).max(body.clear * 0.25);
            sure = f64::max(sure, clear / rate);
            let close = space.k <= 0.0 || found.distance < space.radius * 0.5;
            if other.before.is_none() && close {
                // Solids without dents near each other ever slower on a
                // straight way, but for what the space bends it.
                let touching = found.distance <= body.clear * 1.001;
                let keep = body.clear * if touching { 0.5 } else { 1.0 };
                let room = (found.distance - keep).max(0.0);
                let straight = if into > 0.0 {
                    room * 0.5 / into
                } else {
                    f64::INFINITY
                };
                let bent = libm::sqrt(room * 0.5 / bend.max(1e-300)) / length.max(1e-300);
                sure = sure.max(straight.min(bent));
            }
            next.2 = gone + sure.max(1e-9);
        }
        let gone = (near.iter()).fold(1.0, |a: f64, n| a.min(n.2));
        Swept {
            gone,
            met: None,
            unsure: true,
        }
    }

    /// How far of a straight way a shape gets before it touches something, as
    /// a share of it, and what that is.
    pub fn meets(
        &self,
        shape: &Shape,
        from: &Pose,
        along: V3,
        skip: &dyn Fn(usize) -> bool,
    ) -> (f64, Option<(usize, Gap)>) {
        let body = Body {
            shape: *shape,
            clear: 1e-4,
        };
        let swept = self.sweep(&body, from, along, 1.0, 0.0, skip);
        (swept.gone, swept.met)
    }

    /// Takes a body out of whatever it is in, or nearer to than it keeps.
    pub fn free(
        &self,
        body: &Body,
        pose: &Pose,
        share: f64,
        skip: &dyn Fn(usize) -> bool,
    ) -> (Pose, bool, Vec<Touch>) {
        let mut pose = *pose;
        let mut touches = Vec::new();
        for _ in 0..24 {
            let near = self.nearest(&body.shape, &pose, body.clear * 0.9, share, skip);
            let Some((other, found)) = near else {
                return (pose, true, touches);
            };
            touches.push(Touch {
                other,
                away: found.away,
                at: found.at,
                gone: 0.0,
            });
            // Out of it, but never through something else to get there.
            let out = mul3(found.away, (body.clear - found.distance) * 1.0001);
            let blocked = |i: usize| i == other || skip(i);
            let thin = Body {
                shape: body.shape,
                clear: body.clear * 0.5,
            };
            let gone = self.sweep(&thin, &pose, out, share, 0.0, &blocked).gone;
            pose = self.space.travel(&pose, mul3(out, gone));
            if gone <= 0.0 {
                return (pose, false, touches);
            }
        }
        (pose, false, touches)
    }

    /// Moves a body by `along` metres in its own directions, sliding along
    /// what it meets. Its own directions are carried straight, so a velocity
    /// in them is the same numbers before and after.
    pub fn go(&self, body: &Body, pose: &Pose, along: V3, skip: &dyn Fn(usize) -> bool) -> Moved {
        let space = &self.space;
        let (start, free, mut touches) = self.free(body, pose, 0.0, skip);
        let mut out = Moved {
            pose: start,
            left: along,
            touches: Vec::new(),
            length: 0.0,
            stuck: if free { Stuck::No } else { Stuck::Caught },
        };
        out.touches.append(&mut touches);
        let mut walls: Vec<V3> = Vec::new();
        let mut began = 0.0;
        let mut step = along;
        let moves = self.others.iter().any(|o| o.before.is_some());
        for _ in 0..8 {
            let length = len3(step);
            if length < 1e-9 && !(moves && began < 1.0) {
                break;
            }
            let share = 1.0 - began;
            let swept = self.sweep(body, &out.pose, step, began, share, skip);
            out.pose = space.travel(&out.pose, mul3(step, swept.gone));
            out.length += length * swept.gone;
            began += share * swept.gone;
            if swept.unsure {
                out.stuck = Stuck::Unsure;
                break;
            }
            let Some((other, found)) = swept.met else {
                break;
            };
            out.touches.push(Touch {
                other,
                away: found.away,
                at: found.at,
                gone: out.length,
            });
            step = mul3(step, 1.0 - swept.gone);
            if self.others[other].before.is_none() {
                walls.push(found.away);
                step = along_walls(step, &walls);
                out.left = along_walls(out.left, &walls);
            } else {
                // No nearer to it than it is, whichever way it goes itself.
                let on = &self.others[other];
                let now = on.when(space, began);
                let spot = on.pose.of(space.back(&now).of(found.at));
                let here = space.way(&out.pose, found.at).along;
                let goes = add3(space.way(&out.pose, spot).along, mul3(here, -1.0));
                let with = |v: V3, goes: V3| {
                    let into = against(add3(v, mul3(goes, -1.0)), found.away);
                    add3(v, mul3(found.away, into.max(0.0)))
                };
                step = with(step, goes);
                let all = mul3(goes, 1.0 / (1.0 - began).max(1e-3));
                out.left = with(out.left, all);
                // Out of its way, as far as it comes during what is left: a bit
                // at a time, so that it never gets past unseen.
                let on = &self.others[other];
                let left = 1.0 - began;
                let bits = (on.sways(space) * left / (body.shape.reach(space) * 0.5)).ceil();
                let bits = bits.clamp(1.0, 64.0);
                let mut lift = 0.0;
                for bit in 1..=bits as usize {
                    let part = bit as f64 / bits;
                    let way = add3(mul3(step, part), mul3(found.away, lift));
                    let then = space.travel(&out.pose, way);
                    let on = Other {
                        pose: on.when(space, began + left * part),
                        ..*on
                    };
                    let near = gap(space, &body.shape, &then, &on.shape, &on.pose);
                    lift += (body.clear - near.distance).max(0.0);
                }
                let pushed = self.sweep(
                    body,
                    &out.pose,
                    mul3(found.away, lift),
                    began,
                    1.0 - began,
                    &|i| i == other || skip(i),
                );
                out.pose = space.travel(&out.pose, mul3(found.away, lift * pushed.gone));
                if pushed.met.is_some() {
                    out.stuck = Stuck::Caught;
                }
            }
        }
        // Whatever moved is where it ends now.
        let (pose, free, more) = self.free(body, &out.pose, 1.0, skip);
        out.touches.extend(more);
        if !free {
            out.stuck = Stuck::Caught;
        }
        out.pose = space.tidy(&pose);
        out
    }

    /// Whether a body could turn from one pose to another where it is.
    pub fn turns(&self, body: &Body, from: &Pose, to: &Pose, skip: &dyn Fn(usize) -> bool) -> bool {
        let space = &self.space;
        let (_, turn) = space.type_out(&space.times(&space.back(from), to));
        let reach = body.shape.reach(space);
        let pieces = (super::angle(turn) * reach / body.clear.max(1e-4)).ceil() as usize;
        (1..=pieces.clamp(1, 64)).all(|i| {
            let share = i as f64 / pieces.clamp(1, 64) as f64;
            let here = space.between(from, to, share);
            (self.nearest(&body.shape, &here, 0.0, 1.0, skip)).is_none()
        })
    }
}

struct Swept {
    /// 0 to 1.
    gone: f64,
    met: Option<(usize, Gap)>,
    unsure: bool,
}

impl Swept {
    fn clear(gone: f64) -> Self {
        Self {
            gone,
            met: None,
            unsure: false,
        }
    }
}

/// A velocity with everything taken out of it that goes into a wall.
fn along_walls(v: V3, walls: &[V3]) -> V3 {
    let into = |v: V3, w: V3| against(v, w) > 1e-9;
    let flat = |v: V3, w: V3| add3(v, mul3(w, against(v, w)));
    let Some(&last) = walls.last() else {
        return v;
    };
    let once = if into(v, last) { flat(v, last) } else { v };
    let Some(&wall) = walls.iter().find(|w| into(once, **w)) else {
        return once;
    };
    // Along the crease of the two.
    let c = [
        last[1] * wall[2] - last[2] * wall[1],
        last[2] * wall[0] - last[0] * wall[2],
        last[0] * wall[1] - last[1] * wall[0],
    ];
    let n = len3(c);
    if n < 1e-6 {
        return [0.0; 3];
    }
    let c = mul3(c, 1.0 / n);
    let crease = mul3(c, -against(v, c));
    if walls.iter().any(|w| into(crease, *w)) {
        [0.0; 3]
    } else {
        crease
    }
}

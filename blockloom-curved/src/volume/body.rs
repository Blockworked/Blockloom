//! Moving through solids with a size of one's own.
//!
//! A step is cut so that nothing can be passed through however long it is:
//! each piece is no longer than what was found to be clear. What is moved may
//! turn, and what stands in the way may be moving itself.

use super::ray::against;
use super::shape::gap;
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
        let sway = (self.others.iter().enumerate())
            .filter(|(i, o)| o.before.is_some() && !skip(*i))
            .map(|(_, o)| o.sways(space))
            .fold(0.0, f64::max)
            * share;
        let most = length * wide + sway;
        if most < 1e-12 {
            return Swept::clear(1.0);
        }
        let mut gone = 0.0;
        for _ in 0..512 {
            let here = space.travel(from, mul3(along, gone));
            let now = began + share * gone;
            let near = self.nearest(
                &body.shape,
                &here,
                most * (1.0 - gone) + body.clear * 2.0,
                now,
                skip,
            );
            let Some((i, found)) = near else {
                return Swept::clear(1.0);
            };
            if found.distance <= body.clear * 1.001 {
                let into = against(along, found.away);
                // Something coming at it meets it whichever way it goes.
                let comes = self.others[i].before.is_some();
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
            if gone >= 1.0 {
                return Swept::clear(1.0);
            }
            // Up to where it touches, or a little into what it keeps clear:
            // along a face that bends toward it that is most of the way.
            let clear = (found.distance - body.clear).max(body.clear * 0.25);
            gone = (gone + clear.max(1e-9) / most).min(1.0);
        }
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
            walls.push(found.away);
            step = along_walls(step, &walls);
            out.left = along_walls(out.left, &walls);
            if self.others[other].before.is_some() {
                // Out of its way, as far as it comes during what is left.
                let sway = self.others[other].sways(space) * (1.0 - began);
                let lift = against(step, found.away).max(0.0) + sway.min(0.5);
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

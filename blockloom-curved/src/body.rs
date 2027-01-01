//! Walking: an upright round body going straight over the ground until it
//! meets something, sliding along that, stepping onto what is low enough and
//! standing on what is under it.
//!
//! How near a solid is never changes faster than the body walks, so each step
//! of a sweep goes as far as is proven clear and no wall is ever jumped over,
//! however long the move. A sweep that runs out of steps stops where it last
//! was clear and says so.

use crate::solid::Solid;
use crate::space::{Log, Place, Point, Space, Way};

/// What walks: a drum, upright.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Body {
    pub radius: f64,
    pub height: f64,
    /// The highest edge it walks onto without jumping.
    pub step: f64,
    /// How far off walls it keeps.
    pub skin: f64,
}

/// Where a body stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stand {
    pub at: Point,
    pub feet: f64,
    pub grounded: bool,
}

/// Why a move ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stopped {
    /// It went all the way.
    #[default]
    Done,
    /// Something was in the way.
    Blocked,
    /// It reached the edge of the ground.
    Edge,
    /// Nobody could prove the rest was clear, so it stayed where it was.
    Unsure,
}

/// Something a move ran into.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Touch {
    /// Which solid, or none for the edge of the ground.
    pub solid: Option<usize>,
    pub at: Point,
    /// Away from it, along the axes at `at`.
    pub away: [f64; 2],
    /// Metres already walked.
    pub gone: f64,
}

/// What a move did.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub stand: Stand,
    /// How far anything carried along turned against the frames, over the
    /// path really walked.
    pub turned: f64,
    /// Metres really walked.
    pub length: f64,
    pub touches: Vec<Touch>,
    /// The solid under its feet.
    pub floor: Option<usize>,
    pub ceiling: Option<usize>,
    pub stepped: bool,
    pub stopped: Stopped,
}

/// Sweeps give up after this many pieces.
const PIECES: usize = 4096;

struct Ground<'a> {
    space: &'a Space,
    solids: &'a [Solid],
    skip: &'a dyn Fn(usize) -> bool,
    edge: f64,
}

/// What a sweep came to.
struct Swept {
    gone: f64,
    met: Option<(Option<usize>, [f64; 2])>,
    unsure: bool,
}

impl Ground<'_> {
    /// The nearest thing between two heights: whose, how far from the body's
    /// side and which way is away from it.
    fn nearest(
        &self,
        q: Point,
        radius: f64,
        low: f64,
        high: f64,
    ) -> (f64, Option<usize>, [f64; 2]) {
        let mut best = (f64::INFINITY, None, [1.0, 0.0]);
        if self.edge < self.space.limit().min(self.space.half_turn()) * 1.01 {
            let log = self.space.log(q, self.space.middle());
            let gap = self.edge - log.distance - radius;
            best = (gap, None, toward(log));
        }
        for (i, solid) in self.solids.iter().enumerate() {
            if solid.high <= low || solid.low >= high || (self.skip)(i) {
                continue;
            }
            let gap = solid.gap(self.space, q);
            if gap.distance - radius < best.0 {
                best = (gap.distance - radius, Some(i), gap.away);
            }
        }
        best
    }

    fn sweep(&self, from: Point, along: [f64; 2], body: &Body, low: f64, high: f64) -> Swept {
        let length = libm::hypot(along[0], along[1]);
        let dir = self
            .space
            .tangent(from, [along[0] / length, along[1] / length]);
        let mut gone = 0.0;
        for _ in 0..PIECES {
            let q = self.space.settle(self.space.follow(from, dir, gone));
            let (gap, solid, away) = self.nearest(q, body.radius, low, high);
            if gap <= body.skin + 1e-6 {
                let onward = self.space.onward(from, dir, gone);
                let heading = self.space.heading(q, onward);
                let into = libm::cos(heading) * away[0] + libm::sin(heading) * away[1];
                if into < -1e-6 || gap <= 0.0 {
                    return Swept {
                        gone,
                        met: Some((solid, away)),
                        unsure: false,
                    };
                }
            }
            if gone >= length {
                return Swept {
                    gone: length,
                    met: None,
                    unsure: false,
                };
            }
            // Up to its skin of something, or as far as is clear beside it.
            let clear = if gap > body.skin + 1e-6 {
                gap - body.skin
            } else {
                gap
            };
            gone = (gone + clear).min(length);
        }
        Swept {
            gone,
            met: None,
            unsure: true,
        }
    }

    /// The highest top under a body that is no higher than `most`.
    fn floor(&self, q: Point, radius: f64, most: f64) -> Option<(f64, usize)> {
        let mut best: Option<(f64, usize)> = None;
        for (i, solid) in self.solids.iter().enumerate() {
            if solid.high > most + 1e-6
                || best.is_some_and(|(top, _)| top >= solid.high)
                || (self.skip)(i)
            {
                continue;
            }
            if solid.gap(self.space, q).distance < radius {
                best = Some((solid.high, i));
            }
        }
        best
    }

    /// The lowest underside over a body whose head is at `head`.
    fn ceiling(&self, q: Point, radius: f64, head: f64) -> Option<(f64, usize)> {
        let mut best: Option<(f64, usize)> = None;
        for (i, solid) in self.solids.iter().enumerate() {
            if solid.low < head - 1e-6
                || best.is_some_and(|(low, _)| low <= solid.low)
                || (self.skip)(i)
            {
                continue;
            }
            if solid.gap(self.space, q).distance < radius {
                best = Some((solid.low, i));
            }
        }
        best
    }
}

fn toward(log: Log) -> [f64; 2] {
    if log.distance > 1e-12 && log.way == Way::One {
        [log.along[0] / log.distance, log.along[1] / log.distance]
    } else {
        [1.0, 0.0]
    }
}

/// Moves a body by `along` (metres along the axes where it stands) and `rise`
/// metres up. `skip` names solids it passes through, and `edge` is how far
/// from the middle the ground goes.
#[allow(clippy::too_many_arguments)]
pub fn walk(
    space: &Space,
    solids: &[Solid],
    skip: &dyn Fn(usize) -> bool,
    edge: f64,
    body: &Body,
    stand: Stand,
    along: [f64; 2],
    rise: f64,
) -> Step {
    let ground = Ground {
        space,
        solids,
        skip,
        edge,
    };
    let mut step = Step {
        stand,
        turned: 0.0,
        length: 0.0,
        touches: Vec::new(),
        floor: None,
        ceiling: None,
        stepped: false,
        stopped: Stopped::Done,
    };
    let climb = if stand.grounded { body.step } else { 0.02 };
    let mut at = stand.at;
    let mut feet = stand.feet;
    let mut left = along;

    // Out of whatever it is stuck in, or closer to than its skin.
    for _ in 0..4 {
        let (gap, stuck, away) = ground.nearest(at, body.radius, feet + climb, feet + body.height);
        if gap >= body.skin * 0.9 {
            break;
        }
        // Put down a little too deep it comes up, where that is the nearer way.
        if let Some(top) = stuck.map(|i| solids[i].high)
            && top - feet < (body.skin - gap).min(body.height * 0.5)
            && (ground.ceiling(at, body.radius, top))
                .is_none_or(|(low, _)| low >= top + body.height)
        {
            feet = top;
            continue;
        }
        let out = (body.skin - gap).min(body.radius.max(0.05));
        let (next, turned) = space.travel(at, [away[0] * out, away[1] * out]);
        step.turned += turned;
        left = spun(left, turned);
        at = next;
    }

    if rise > 0.0 {
        let mut up = rise;
        if let Some((low, i)) = ground.ceiling(at, body.radius, feet + body.height) {
            let room = (low - feet - body.height - body.skin).max(0.0);
            if room < up {
                up = room;
                step.ceiling = Some(i);
            }
        }
        feet += up;
    }

    let mut walls: Vec<[f64; 2]> = Vec::new();
    for _ in 0..6 {
        let length = libm::hypot(left[0], left[1]);
        if length < 1e-7 {
            break;
        }
        let swept = ground.sweep(at, left, body, feet + climb, feet + body.height);
        let unit = [left[0] / length, left[1] / length];
        let (next, turned) = space.travel(at, [unit[0] * swept.gone, unit[1] * swept.gone]);
        step.turned += turned;
        step.length += swept.gone;
        at = next;
        for wall in &mut walls {
            *wall = spun(*wall, turned);
        }
        let rest = length - swept.gone;
        left = spun([unit[0] * rest, unit[1] * rest], turned);
        if swept.unsure {
            step.stopped = Stopped::Unsure;
            break;
        }
        let Some((solid, away)) = swept.met else {
            break;
        };
        step.touches.push(Touch {
            solid,
            at,
            away,
            gone: step.length,
        });
        step.stopped = if solid.is_some() {
            Stopped::Blocked
        } else {
            Stopped::Edge
        };
        // Along the wall from here, unless that runs into the last one.
        let into = left[0] * away[0] + left[1] * away[1];
        if into < 0.0 {
            left = [left[0] - away[0] * into, left[1] - away[1] * into];
        }
        if walls
            .iter()
            .any(|wall| left[0] * wall[0] + left[1] * wall[1] < -1e-9)
        {
            break;
        }
        walls.push(away);
    }

    // Onto whatever is under it now, or down.
    let under = ground.floor(at, body.radius, feet + climb);
    let mut grounded = false;
    if let Some((top, i)) = under {
        if top > feet + 1e-9 {
            let head = ground.ceiling(at, body.radius, feet + body.height);
            if head.is_none_or(|(low, _)| low >= top + body.height) {
                step.stepped = top > feet + 1e-3;
                feet = top;
                grounded = rise <= 0.0;
                step.floor = Some(i);
            }
        } else if rise <= 0.0 && feet + rise <= top {
            feet = top;
            grounded = true;
            step.floor = Some(i);
        }
    }
    if !grounded && step.floor.is_none() && rise < 0.0 {
        feet += rise;
    }
    step.stand = Stand { at, feet, grounded };
    step
}

/// The same vector against a frame that turned under it.
fn spun(v: [f64; 2], turned: f64) -> [f64; 2] {
    let (s, c) = (libm::sin(turned), libm::cos(turned));
    [v[0] * c - v[1] * s, v[0] * s + v[1] * c]
}

/// How something laid down comes to rest.
#[derive(Debug, Clone, PartialEq)]
pub struct Rest {
    /// The height its underside rests at.
    pub low: f64,
    /// What it lies on.
    pub on: Vec<usize>,
    /// Whether what it lies on is under its middle, so it doesn't tip.
    pub steady: bool,
    /// What it would be stuck in, if anything.
    pub clash: Option<usize>,
}

/// Lets `solid` straight down from where it is. `None` when nothing is under
/// it at all.
pub fn drop_onto(
    space: &Space,
    solids: &[Solid],
    skip: &dyn Fn(usize) -> bool,
    solid: &Solid,
) -> Option<Rest> {
    let tall = solid.high - solid.low;
    let mut under: Vec<(usize, f64)> = Vec::new();
    let mut beside = Vec::new();
    for (i, other) in solids.iter().enumerate() {
        if skip(i) || solid.clearance(space, other) >= -1e-9 {
            continue;
        }
        if other.high <= solid.low + 1e-6 {
            under.push((i, other.high));
        } else if other.low < solid.high {
            beside.push(i);
        }
    }
    let low = under.iter().map(|(_, top)| *top).reduce(f64::max)?;
    let on: Vec<usize> = under
        .iter()
        .filter(|(_, top)| *top >= low - 1e-6)
        .map(|(i, _)| *i)
        .collect();
    let middle = Place {
        yaw: 0.0,
        ..solid.place
    };
    let steady = on
        .iter()
        .any(|i| solids[*i].gap(space, middle.at).distance <= 0.0);
    // Whatever reaches into the space it would fill on its way down.
    let clash = beside.first().copied().or_else(|| {
        solids.iter().enumerate().position(|(i, other)| {
            !skip(i)
                && other.low < low + tall - 1e-6
                && other.high > low + 1e-6
                && solid.clearance(space, other) < -1e-9
        })
    });
    Some(Rest {
        low,
        on,
        steady,
        clash,
    })
}

/// The highest top under a round body at `at` that is no higher than `most`,
/// and whose it is.
pub fn floor_under(
    space: &Space,
    solids: &[Solid],
    skip: &dyn Fn(usize) -> bool,
    at: Point,
    radius: f64,
    most: f64,
) -> Option<(f64, usize)> {
    Ground {
        space,
        solids,
        skip,
        edge: f64::INFINITY,
    }
    .floor(at, radius, most)
}

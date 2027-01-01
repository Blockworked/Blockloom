//! Values read straight off an example, without playing anything: the law of
//! a fall or a swing, summed up over time, is a straight sum of the settings.
//! Quick, and often good enough that nothing more has to be looked for.

use crate::hold::{Case, apart};
use crate::{Quantity, Recipe, example::Follows, search::Job};

/// What the game made of the prop's body in a trial, from the play that came
/// first. Lengths in the scene's units, angles in degrees.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Body {
    pub mass: f64,
    /// About its hinge.
    pub inertia: f64,
    pub arm: f64,
    pub lean: f64,
    pub load_arm: f64,
    pub load_lean: f64,
    /// Without the prop's own share.
    pub gravity: f64,
    /// For something that slides: how much of that pulls it along its way,
    /// and how much presses it on the floor.
    pub along: f64,
    pub press: f64,
}

/// How two surfaces make one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mix {
    #[default]
    Average,
    Lower,
    Times,
    Higher,
    /// The root of one times the other.
    Root,
}

/// What a prop lands on or slides over.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Ground {
    pub bounce: f64,
    pub mix: Mix,
    pub friction: f64,
    pub friction_mix: Mix,
}

impl Mix {
    /// What one side has to have for the two to come to `both`, if it can.
    /// What the other has may be all that counts.
    fn undo(self, both: f64, other: f64) -> Option<f64> {
        let own = match self {
            Self::Average => 2.0 * both - other,
            Self::Times if other > 1e-6 => both / other,
            Self::Root if other > 1e-6 => both * both / other,
            Self::Times | Self::Root => return None,
            Self::Lower if both < other - 0.01 => both,
            Self::Higher if both > other + 0.01 => both,
            Self::Lower | Self::Higher => return None,
        };
        own.is_finite().then_some(own)
    }
}

impl Ground {
    /// The bounciness to give a prop for it to keep so much of its speed.
    pub fn undo(&self, kept: f64) -> Option<f64> {
        self.mix.undo(kept, self.bounce)
    }

    /// The friction to give a prop for the two of them to hold on so much.
    pub fn undo_friction(&self, both: f64) -> Option<f64> {
        self.friction_mix.undo(both, self.friction)
    }
}

/// Solves a square set of sums. None if they don't settle it.
pub fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for col in 0..n {
        let best = (col..n).max_by(|x, y| a[*x][col].abs().total_cmp(&a[*y][col].abs()))?;
        if a[best][col].abs() < 1e-10 {
            return None;
        }
        a.swap(col, best);
        b.swap(col, best);
        for row in col + 1..n {
            let by = a[row][col] / a[col][col];
            let (top, rest) = a.split_at_mut(row);
            for (x, y) in rest[0][col..].iter_mut().zip(&top[col][col..]) {
                *x -= by * y;
            }
            b[row] -= by * b[col];
        }
    }
    for row in (0..n).rev() {
        let known: f64 = (row + 1..n).map(|c| a[row][c] * b[c]).sum();
        b[row] = (b[row] - known) / a[row][row];
    }
    Some(b)
}

/// The numbers that fit more rows than they can all fit, with the least
/// squares left over. Each row ends in what it should come to.
pub fn least(rows: &[Vec<f64>]) -> Option<Vec<f64>> {
    let n = rows.first()?.len() - 1;
    if rows.len() < n || n == 0 {
        return None;
    }
    let size: Vec<f64> = (0..n)
        .map(|c| rows.iter().map(|r| r[c] * r[c]).sum::<f64>().sqrt())
        .collect();
    if size.iter().any(|s| *s < 1e-12) {
        return None;
    }
    let sum = |f: &dyn Fn(&Vec<f64>) -> f64| rows.iter().map(f).sum::<f64>();
    let a = (0..n)
        .map(|i| {
            (0..n)
                .map(|j| sum(&|r| r[i] / size[i] * r[j] / size[j]))
                .collect()
        })
        .collect();
    let b = (0..n).map(|i| sum(&|r| r[i] / size[i] * r[n])).collect();
    let mut out = solve(a, b)?;
    out.iter_mut().zip(&size).for_each(|(x, s)| *x /= s);
    Some(out)
}

/// A stretch in the air, as instants in seconds and heights.
struct Flight {
    case: usize,
    points: Vec<(f64, f64)>,
    /// When it began and ended, if on the ground.
    from: Option<f64>,
    to: Option<f64>,
}

/// The stretches between landings. Without any written down, a sharp turn
/// upwards is taken for one: this is a guess at values, not a comparison.
fn flights(which: usize, case: &Case) -> Vec<Flight> {
    let points: Vec<(f64, f64)> = case
        .points
        .iter()
        .map(|(at, v)| (at / case.rate, *v))
        .collect();
    let lands: Vec<f64> = match &case.landed {
        Some(at) => at.iter().map(|at| at / case.rate).collect(),
        None => points
            .windows(3)
            .filter(|w| w[1].1 < w[0].1 && w[1].1 <= w[2].1)
            .map(|w| w[1].0)
            .collect(),
    };
    let (mut out, step) = (Vec::new(), 1.5 / case.rate);
    for n in 0..=lands.len() {
        let from = n.checked_sub(1).map(|n| lands[n]);
        let to = lands.get(n).copied();
        // What is right beside a landing is half of one and half the other.
        let (a, b) = (
            from.map_or(f64::MIN, |t| t + step),
            to.map_or(f64::MAX, |t| t - step),
        );
        let own: Vec<_> = points
            .iter()
            .copied()
            .filter(|(t, _)| *t >= a && *t <= b)
            .collect();
        // One that lies still at the end isn't in the air any more.
        let high = own.iter().map(|p| p.1).fold(f64::MIN, f64::max);
        let low = own.iter().map(|p| p.1).fold(f64::MAX, f64::min);
        if own.len() >= 5 && high - low > 2.0 * case.near {
            out.push(Flight {
                case: which,
                points: own,
                from,
                to,
            });
        }
    }
    out
}

/// Sums up a list of instants and values: the area under it up to each.
fn area(points: &[(f64, f64)]) -> Vec<f64> {
    let mut sum = 0.0;
    std::iter::once(0.0)
        .chain(points.windows(2).map(|w| {
            sum += (w[1].0 - w[0].0) * (w[0].1 + w[1].1) / 2.0;
            sum
        }))
        .collect()
}

fn fall(job: &Job) -> Recipe {
    let now = |q: Quantity, or: f64| job.now.get(&q).copied().unwrap_or(or);
    let all: Vec<Flight> = job
        .learn
        .iter()
        .enumerate()
        .flat_map(|(n, case)| flights(n, case))
        .collect();
    let seeks = |q| job.sought.iter().any(|(s, _)| *s == q);
    let (drag, pull) = (seeks(Quantity::Drag), seeks(Quantity::Gravity));
    let mut out = Recipe::new();
    // Going up at v, pulled down by G g and held back by c v, and summed up
    // twice: h - h0 = v0 t - G g t t / 2 - c (area of h - h0).
    let shared = usize::from(drag) + usize::from(pull);
    let mut rows = Vec::new();
    for (n, flight) in all.iter().enumerate() {
        let (t0, h0) = flight.points[0];
        let rise: Vec<(f64, f64)> = flight.points.iter().map(|(t, h)| (*t, h - h0)).collect();
        let under = area(&rise);
        let gravity = job.bodies[flight.case].gravity;
        for ((t, h), under) in rise.iter().zip(&under).skip(1) {
            let t = t - t0;
            let (by_pull, by_drag) = (-gravity * t * t / 2.0, -under);
            let mut row = vec![0.0; shared + 2 * all.len() + 1];
            let mut at = 0;
            let mut rest = *h;
            for (on, by, usual) in [
                (drag, by_drag, now(Quantity::Drag, 0.0)),
                (pull, by_pull, now(Quantity::Gravity, 1.0)),
            ] {
                if on {
                    row[at] = by;
                    at += 1;
                } else {
                    rest -= by * usual;
                }
            }
            // The first height is as rough as any other.
            row[shared + 2 * n] = t;
            row[shared + 2 * n + 1] = 1.0;
            *row.last_mut().unwrap_or(&mut 0.0) = rest;
            rows.push(row);
        }
    }
    let Some(found) = least(&rows) else {
        return out;
    };
    let mut at = 0;
    let mut held = now(Quantity::Drag, 0.0);
    let mut share = now(Quantity::Gravity, 1.0);
    if drag {
        held = found[at].max(0.0);
        out.insert(Quantity::Drag, held);
        at += 1;
    }
    if pull {
        share = found[at];
        out.insert(Quantity::Gravity, share);
    }
    if !seeks(Quantity::Bounce) {
        return out;
    }
    // How fast it came down and how fast it went up again, landing by landing.
    let fall = |n: usize| share * job.bodies[all[n].case].gravity;
    let speed = |n: usize, t: f64| {
        let (t, first) = (t - all[n].points[0].0, found[shared + 2 * n]);
        if held < 1e-4 {
            first - fall(n) * t
        } else {
            let end = -fall(n) / held;
            end + (first - end) * (-held * t).exp()
        }
    };
    let height = |n: usize, t: f64| {
        let (t0, h0) = all[n].points[0];
        let (first, above) = (found[shared + 2 * n], found[shared + 2 * n + 1]);
        let since = t - t0;
        let rise = if held < 1e-4 {
            first * since - fall(n) * since * since / 2.0
        } else {
            (first - speed(n, t) - fall(n) * since) / held
        };
        h0 + above + rise
    };
    let (mut kept, mut weight) = (0.0, 0.0);
    for n in 1..all.len() {
        let (before, after) = (&all[n - 1], &all[n]);
        let (Some(at), Some(to)) = (after.from, before.to) else {
            continue;
        };
        if before.case != after.case || at != to {
            continue;
        }
        // It was written down a step late or so. It was where both ways meet.
        let step = 1.0 / job.learn[after.case].rate;
        let (mut early, mut late) = (at - 2.0 * step, at + step);
        for _ in 0..30 {
            let mid = (early + late) / 2.0;
            if height(n - 1, mid) > height(n, mid) {
                early = mid;
            } else {
                late = mid;
            }
        }
        let (down, up) = (-speed(n - 1, early), speed(n, early));
        if down > 0.0 && up > 0.0 {
            kept += up;
            weight += down;
        }
    }
    if weight > 0.0
        && let Some(own) = job.ground.undo(kept / weight)
    {
        out.insert(Quantity::Bounce, own);
    }
    out
}

/// A moment of something a joint holds, with everything summed up over time so
/// far. Of the sums that pull, each is for one unit of what it is named for.
struct Sum {
    case: usize,
    t: f64,
    moved: f64,
    /// For a kilogram of the prop: its slowness to move, and what pulls it.
    own: f64,
    down: f64,
    /// The same of the weight that hangs on it.
    load: f64,
    hung: f64,
    back: f64,
    since: f64,
    /// Since each time it hit something: from there on it goes another way.
    hits: Vec<f64>,
}

/// What was seen of something that is held, in radians or in the scene's
/// units, up to where it starts to lie against what it hits. And when it hit.
fn held(case: &Case) -> (Vec<(f64, f64)>, Vec<f64>) {
    let angle = case.follows == Follows::Turn;
    let plain = |v: f64| if angle { v.to_radians() } else { v };
    let hits: Vec<f64> = case
        .landed
        .iter()
        .flatten()
        .map(|at| at / case.rate)
        .collect();
    let end = hits
        .windows(2)
        .find(|w| w[1] - w[0] < 0.2)
        .map_or(f64::MAX, |w| w[0]);
    let mut turn = case.start;
    let points = std::iter::once((0.0, plain(case.start)))
        .chain(case.points.iter().filter(|p| p.0 > 0.0).map(|(at, v)| {
            turn += apart(case.follows, *v, turn);
            (at / case.rate, plain(turn))
        }))
        .filter(|p| p.0 <= end)
        .collect();
    (points, hits.into_iter().filter(|t| *t < end).collect())
}

fn sums(job: &Job) -> Vec<Sum> {
    let now = |q: Quantity| job.now.get(&q).copied().unwrap_or(0.0);
    let angle = job.follows == Follows::Turn;
    let mut out = Vec::new();
    for (which, (case, body)) in job.learn.iter().zip(&job.bodies).enumerate() {
        let (points, hits) = held(case);
        let first = points[0].1;
        let once = |f: &dyn Fn(f64) -> f64| {
            let all: Vec<_> = points.iter().map(|(t, v)| (*t, f(*v))).collect();
            area(&all)
        };
        let twice = |f: &dyn Fn(f64) -> f64| {
            let all: Vec<_> = points.iter().zip(once(f)).map(|(p, v)| (p.0, v)).collect();
            area(&all)
        };
        let since = once(&|v| v - first);
        let weight = case.load.map_or(0.0, |l| l.mass);
        let speed = if angle {
            case.speed.to_radians()
        } else {
            case.speed
        };
        // Gravity pulls a hinge by how far it is turned, and a slide the same
        // all along.
        let (down, hung, back, own, far, slow);
        if angle {
            let (lean, hangs) = (body.lean.to_radians(), body.load_lean.to_radians());
            down = twice(&|v| body.gravity * body.arm * (v + lean).sin());
            hung = twice(&|v| body.gravity * body.load_arm * (v + hangs).sin());
            back = twice(&|v| v);
            own = body.inertia / body.mass.max(1e-9);
            far = body.load_arm;
            slow = now(Quantity::SpinDrag) * (own - body.arm * body.arm)
                + job.drag * body.arm * body.arm;
        } else {
            down = twice(&|_| -body.along);
            hung = down.clone();
            back = twice(&|v| v);
            (own, far, slow) = (1.0, 1.0, job.drag);
        }
        for (n, (t, v)) in points.iter().enumerate().skip(1) {
            out.push(Sum {
                case: which,
                t: *t,
                moved: v - first - speed * t,
                own,
                down: job.share * down[n] + slow * since[n],
                load: weight * far * far,
                hung: weight * hung[n],
                back: back[n],
                since: since[n],
                hits: hits.iter().map(|at| (t - at).max(0.0)).collect(),
            });
        }
    }
    out
}

/// What goes best with so heavy a prop, and how badly it still goes.
fn swing_of(job: &Job, all: &[Sum], mass: f64) -> Option<(f64, Recipe)> {
    let now = |q: Quantity| job.now.get(&q).copied().unwrap_or(0.0);
    let angle = job.follows == Follows::Turn;
    let plain = |v: f64| if angle { v.to_radians() } else { v };
    let stiff = now(Quantity::Stiffness);
    let known = [
        stiff,
        now(Quantity::Damping),
        stiff * plain(now(Quantity::Rest)),
    ];
    let names = [Quantity::Stiffness, Quantity::Damping, Quantity::Rest];
    let asks = names.map(|q| job.sought.iter().any(|(s, _)| *s == q));
    // Where the columns of each trial begin: how the whole of it is tilted
    // and lifted, and how much its speed changed in every hit.
    let wide: Vec<usize> = job.learn.iter().map(|c| 2 + held(c).1.len()).collect();
    let whole: usize = wide.iter().sum();
    let rows: Vec<Vec<f64>> = all
        .iter()
        .map(|sum| {
            // Shared out over what has to be moved, every row is as rough as
            // what was seen.
            let slow = mass * sum.own + sum.load;
            let mut to = sum.moved + (mass * sum.down + sum.hung) / slow;
            let by = [-sum.back, -sum.since, sum.t * sum.t / 2.0].map(|by| by / slow);
            let mut row = Vec::with_capacity(4 + whole);
            for ((by, known), on) in by.iter().zip(known).zip(asks) {
                if on {
                    row.push(*by);
                } else {
                    to -= by * known;
                }
            }
            // The game takes its steps a little ahead of the book, and the
            // first numbers are as rough as any others. Both only tilt and
            // lift the whole of a trial.
            for (other, wide) in wide.iter().enumerate() {
                if other == sum.case {
                    row.extend([sum.t, 1.0]);
                    row.extend(&sum.hits);
                } else {
                    row.extend(std::iter::repeat_n(0.0, *wide));
                }
            }
            row.push(to);
            row
        })
        .collect();
    let found = least(&rows)?;
    let off = rows.iter().map(|row| {
        let sum: f64 = row.iter().zip(&found).map(|(a, b)| a * b).sum();
        (sum - row[found.len()]).powi(2)
    });
    let off = off.sum();
    let sought = names.iter().zip(asks).filter(|a| a.1).map(|a| *a.0);
    let mut out: Recipe = sought.zip(found.iter().copied()).collect();
    // The last one is how hard it pulls times where to.
    if let Some(pull) = out.get(&Quantity::Rest).copied() {
        let stiff = out.get(&Quantity::Stiffness).copied().unwrap_or(stiff);
        let rest = pull / stiff.max(1e-9);
        out.insert(Quantity::Rest, if angle { rest.to_degrees() } else { rest });
    }
    Some((off, out))
}

/// How much of its speed something that is held keeps when it hits something:
/// from how fast it came and went, just before and just after.
fn kept(job: &Job) -> Option<f64> {
    let (mut up, mut down) = (0.0, 0.0);
    for case in &job.learn {
        let (points, hits) = held(case);
        for (n, at) in hits.iter().enumerate() {
            // A curve through what is near, read where it hit.
            let speed = |lo: f64, hi: f64| {
                let rows: Vec<Vec<f64>> = points
                    .iter()
                    .filter(|(t, _)| *t >= lo && *t <= hi)
                    .map(|(t, v)| vec![1.0, t - at, (t - at) * (t - at), *v])
                    .collect();
                (rows.len() > 3)
                    .then(|| least(&rows))
                    .flatten()
                    .map(|f| f[1])
            };
            let (beside, span) = (1.5 / case.rate, 0.14);
            let last = n.checked_sub(1).map_or(f64::MIN, |n| hits[n] + beside);
            let next = hits.get(n + 1).map_or(f64::MAX, |t| t - beside);
            let before = speed((at - span).max(last), at - beside);
            let after = speed(at + beside, (at + span).min(next));
            if let Some((a, b)) = before.zip(after)
                && a * b < 0.0
            {
                up += b.abs();
                down += a.abs();
            }
        }
    }
    (down > 0.0).then(|| up / down)
}

fn swing(job: &Job) -> Recipe {
    let all = sums(job);
    let own = job.bodies.first().map_or(1.0, |b| b.mass);
    let now = job.now.get(&Quantity::Mass).copied().unwrap_or(own);
    let reach = job.sought.iter().find(|(q, _)| *q == Quantity::Mass);
    let loaded = job.learn.iter().any(|c| c.load.is_some());
    let mut out = match reach.filter(|_| loaded) {
        Some((_, reach)) => by_mass(job, &all, *reach),
        // Without a weight that is known, nothing says how heavy it is.
        None => swing_of(job, &all, now).map_or_else(Recipe::new, |found| found.1),
    };
    if job.sought.iter().any(|(q, _)| *q == Quantity::Bounce)
        && let Some(own) = kept(job).and_then(|kept| job.ground.undo(kept))
    {
        out.insert(Quantity::Bounce, own);
    }
    out
}

fn by_mass(job: &Job, all: &[Sum], reach: crate::Reach) -> Recipe {
    let (mut lo, mut hi) = (reach.lo.ln(), reach.hi.ln());
    let mut best = None::<(f64, f64, Recipe)>;
    for _ in 0..4 {
        let wide = hi - lo;
        for n in 0..=24 {
            let at = lo + wide * f64::from(n) / 24.0;
            if let Some((off, recipe)) = swing_of(job, all, at.exp())
                && best.as_ref().is_none_or(|b| off < b.0)
            {
                best = Some((off, at, recipe));
            }
        }
        let Some((_, at, _)) = &best else { break };
        (lo, hi) = (at - wide / 20.0, at + wide / 20.0);
    }
    best.map_or_else(Recipe::new, |(_, at, mut recipe)| {
        recipe.insert(Quantity::Mass, at.exp());
        recipe
    })
}

/// Something that slides: a floor holds it back the same however fast it
/// goes, and the air more the faster it is.
fn slide(job: &Job) -> Recipe {
    let seeks = |q| job.sought.iter().any(|(s, _)| *s == q);
    let drag = seeks(Quantity::Drag);
    let rub = seeks(Quantity::Friction);
    let held = job.now.get(&Quantity::Drag).copied().unwrap_or(0.0);
    let trials = job.learn.len();
    let mut rows = Vec::new();
    for (which, (case, body)) in job.learn.iter().zip(&job.bodies).enumerate() {
        let points: Vec<(f64, f64)> = case
            .points
            .iter()
            .map(|(at, v)| (at / case.rate, *v))
            .collect();
        // Up to where it lies still, or so nearly that nobody can tell.
        let speed = |n: usize| {
            let (a, b) = (
                points[n.saturating_sub(2)],
                points[(n + 2).min(points.len() - 1)],
            );
            (b.1 - a.1) / (b.0 - a.0).max(1e-9)
        };
        let most = (0..points.len())
            .map(|n| speed(n).abs())
            .fold(0.0, f64::max);
        let still = |n: usize| speed(n).abs() < (0.06 * most).max(case.near * 0.5);
        let whole = (1..points.len())
            .find(|n| still(*n) && still((*n + 3).min(points.len() - 1)))
            .unwrap_or(points.len());
        let points = &points[..whole];
        if points.len() < 6 {
            continue;
        }
        let way: Vec<(f64, f64)> = (0..points.len())
            .map(|n| (points[n].0, speed(n).signum()))
            .collect();
        let rubbed: Vec<_> = way.iter().zip(area(&way)).map(|(p, v)| (p.0, v)).collect();
        let rubbed = area(&rubbed);
        let (t0, first) = points[0];
        let gone: Vec<_> = points.iter().map(|(t, v)| (*t, v - first)).collect();
        let since = area(&gone);
        for (n, (t, v)) in gone.iter().enumerate().skip(1) {
            let t = t - t0;
            let mut to = v - job.share * body.along * t * t / 2.0;
            let mut row = Vec::new();
            if rub {
                row.push(-job.share * body.press * rubbed[n]);
            }
            if drag {
                row.push(-since[n]);
            } else {
                to += held * since[n];
            }
            for other in 0..trials {
                let own = f64::from(u8::from(other == which));
                row.extend([own * t, own]);
            }
            row.push(to);
            rows.push(row);
        }
    }
    // A trial nothing was made of leaves columns without a number in them.
    let wide = rows.first().map_or(0, Vec::len);
    let used: Vec<usize> = (0..wide)
        .filter(|n| n + 1 == wide || rows.iter().any(|r| r[*n] != 0.0))
        .collect();
    let rows: Vec<Vec<f64>> = rows
        .iter()
        .map(|r| used.iter().map(|n| r[*n]).collect())
        .collect();
    let mut out = Recipe::new();
    let Some(found) = least(&rows) else {
        return out;
    };
    if rub && let Some(own) = job.ground.undo_friction(found[0].max(0.0)) {
        out.insert(Quantity::Friction, own);
    }
    if drag {
        out.insert(Quantity::Drag, found[usize::from(rub)]);
    }
    out
}

/// What can be read off the learning trials, kept in reach. A setting they
/// say nothing of is left out.
pub fn read(job: &Job) -> Recipe {
    let found = match job.follows {
        Follows::Height => fall(job),
        Follows::Turn | Follows::Spring => swing(job),
        Follows::Slide => slide(job),
    };
    let reach = |q: Quantity| job.sought.iter().find(|(s, _)| *s == q).map(|s| s.1);
    found
        .into_iter()
        .filter(|(_, v)| v.is_finite())
        .filter_map(|(q, v)| reach(q).map(|r| (q, crate::round(v.clamp(r.lo, r.hi)))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toy;

    #[test]
    fn slides_springs_and_hits_can_be_read_off() {
        let truth = [(Quantity::Friction, 0.34)];
        near(&read(&toy::slide(&truth, &[3.0, 2.0], 2.0)), &truth, 0.02);
        let truth = [(Quantity::Friction, 0.2), (Quantity::Drag, 0.5)];
        near(&read(&toy::slide(&truth, &[4.0, 2.0], 3.0)), &truth, 0.05);
        let truth = [
            (Quantity::Stiffness, 90.0),
            (Quantity::Damping, 1.4),
            (Quantity::Mass, 1.7),
        ];
        let goes = [(0.15, 0.0), (0.1, 1.0)];
        near(&read(&toy::spring(&truth, &goes, 3.0)), &truth, 0.05);
        let truth = [
            (Quantity::Stiffness, 1.2),
            (Quantity::Damping, 0.05),
            (Quantity::Bounce, 0.55),
        ];
        let job = toy::lantern(&truth, &[(40.0, 0.0), (25.0, 0.0)], 4.0, Some(-8.0));
        assert!(
            job.learn[0].landed.as_ref().is_some_and(|l| l.len() > 1),
            "{:?}",
            job.learn[0].landed
        );
        near(&read(&job), &truth, 0.2);
    }

    fn near(found: &Recipe, truth: &[(Quantity, f64)], by: f64) {
        for (q, v) in truth {
            let own = found.get(q).copied().unwrap_or(f64::NAN);
            assert!(
                (own - v).abs() <= by * v.abs().max(0.1),
                "{q:?} {own} for {v}"
            );
        }
    }

    #[test]
    fn a_bounce_is_read_off_its_flights() {
        let truth = [(Quantity::Bounce, 0.72), (Quantity::Drag, 0.25)];
        let job = toy::bounce(&truth, &[2.0, 1.2], 3.0);
        near(&read(&job), &truth, 0.05);
        let mut deaf = job.clone();
        deaf.learn.iter_mut().for_each(|c| c.landed = None);
        near(&read(&deaf), &truth, 0.08);
    }

    #[test]
    fn a_swing_is_read_off_with_a_known_weight() {
        let truth = [
            (Quantity::Mass, 2.0),
            (Quantity::Stiffness, 6.0),
            (Quantity::Damping, 0.25),
        ];
        let job = toy::swing(&truth, &[(25.0, 0.0), (20.0, 1.5)], 4.0);
        near(&read(&job), &truth, 0.03);
        // Without the weight the mass stays as it is, and the rest with it.
        let job = toy::swing(&truth, &[(25.0, 0.0)], 4.0);
        let found = read(&job);
        assert!(!found.contains_key(&Quantity::Mass), "{found:?}");
    }

    #[test]
    fn the_ground_has_its_say() {
        let over = |bounce, mix, kept| {
            Ground {
                bounce,
                mix,
                ..Ground::default()
            }
            .undo(kept)
        };
        assert_eq!(over(0.0, Mix::Average, 0.3), Some(0.6));
        assert_eq!(over(0.5, Mix::Times, 0.3), Some(0.6));
        assert_eq!(over(0.5, Mix::Higher, 0.5), None);
        assert_eq!(over(0.5, Mix::Lower, 0.5), None);
        assert_eq!(over(0.0, Mix::Times, 0.3), None);
    }
}

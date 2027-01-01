//! What somebody would say of two motions beside each other: whether they
//! swing in time, lose as much from one swing to the next, hit things in the
//! same order, and answer a hit alike. None of it decides whether a match
//! passes. It says in what way one is off.

use crate::Run;
use crate::example::Follows;
use crate::hold::{Case, apart};
use serde::{Deserialize, Serialize};

/// Seconds, and then what it was there, in the scene's units or degrees.
type Spot = (f64, f64);

/// Two numbers of a kind: what was seen, and what the game did.
type Both = [f64; 2];

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Beat {
    /// Turning points both have, and those only one of them has.
    pub peaks: usize,
    pub lone: usize,
    /// How much later the game's turning points come, in seconds: on the
    /// whole, and the one that is farthest off.
    pub late: f64,
    pub latest: f64,
    /// The farthest off a turning point is, in units or degrees.
    pub size: f64,
    /// Seconds from a turning point to the next on the same side.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period: Option<Both>,
    /// How much of a swing is left in the next, from 0 to 1. Swings that end
    /// in a hit don't count.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<Both>,
    /// When it hit something, in order, in seconds.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hits: Vec<Both>,
    /// How far it came back after each of those.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub back: Vec<Both>,
    /// When it came to rest, and where.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rest: Option<[Both; 2]>,
}

/// Where it turned back, by at least so much. The ends aren't any.
fn peaks(points: &[Spot], least: f64) -> Vec<Spot> {
    let (mut out, mut best, mut up) = (vec![], 0, None::<bool>);
    for (n, p) in points.iter().enumerate() {
        let gone = p.1 - points[best].1;
        match up {
            None if gone.abs() > least => (up, best) = (Some(gone > 0.0), n),
            Some(rising) if (gone > 0.0) == rising && gone != 0.0 => best = n,
            Some(rising) if gone.abs() > least => {
                out.push(top(points, best));
                (up, best) = (Some(!rising), n);
            }
            _ => {}
        }
    }
    out
}

/// The top of a curve through a point and the ones beside it.
fn top(points: &[Spot], n: usize) -> Spot {
    let p = points[n];
    let (Some(a), Some(b)) = (n.checked_sub(1).map(|n| points[n]), points.get(n + 1)) else {
        return p;
    };
    let (before, after) = (p.0 - a.0, b.0 - p.0);
    let bend = a.1 - 2.0 * p.1 + b.1;
    if (before - after).abs() > 1e-6 || bend.abs() < 1e-12 {
        return p;
    }
    let by = ((a.1 - b.1) / (2.0 * bend)).clamp(-1.0, 1.0);
    (p.0 + by * after, p.1 - (a.1 - b.1) * by / 4.0)
}

fn mean(all: &[f64]) -> Option<f64> {
    (!all.is_empty()).then(|| all.iter().sum::<f64>() / all.len() as f64)
}

/// Seconds between turning points on the same side.
fn period(peaks: &[Spot]) -> Option<f64> {
    let gaps: Vec<f64> = peaks.windows(3).map(|w| w[2].0 - w[0].0).collect();
    mean(&gaps)
}

/// How much of a swing is left in the next one.
fn left(peaks: &[Spot], hits: &[f64]) -> Option<f64> {
    let all: Vec<f64> = peaks
        .windows(3)
        .filter(|w| !hits.iter().any(|t| *t > w[0].0 && *t <= w[2].0 + 0.05))
        .map(|w| ((w[2].1 - w[1].1) / (w[1].1 - w[0].1)).abs())
        .filter(|v| *v > 0.0 && v.is_finite())
        .map(f64::ln)
        .collect();
    mean(&all).map(f64::exp)
}

/// How far it comes back after a hit: from there to where it turns next.
fn back(points: &[Spot], peaks: &[Spot], hit: f64) -> Option<f64> {
    let from = points
        .iter()
        .filter(|p| p.0 >= hit - 1e-6)
        .take(2)
        .last()?
        .1;
    let to = peaks.iter().find(|p| p.0 > hit + 0.05)?;
    Some((to.1 - from).abs())
}

/// When and where it comes to lie still, if it does before the end.
fn rest(points: &[Spot], near: f64) -> Option<Spot> {
    let last = points.last()?;
    let n = points
        .iter()
        .rposition(|p| (p.1 - last.1).abs() > near / 4.0)?;
    let at = points.get(n + 1)?;
    (last.0 - at.0 > 0.2).then_some((at.0, last.1))
}

/// Puts two motions beside each other.
pub fn beat(case: &Case, run: &Run) -> Option<Beat> {
    let end = case.points.last()?.0;
    let seen: Vec<Spot> = unwound(
        case.follows,
        case.points.iter().map(|(at, v)| (at / case.rate, *v)),
    );
    let mine: Vec<Spot> = unwound(
        case.follows,
        run.values
            .iter()
            .enumerate()
            .filter(|(n, v)| *n as f64 <= end && v.is_finite())
            .map(|(n, v)| (n as f64 / case.rate, f64::from(*v))),
    );
    if seen.len() < 5 || mine.len() < 5 {
        return None;
    }
    let mut out = Beat::default();
    if case.follows == Follows::Slide {
        let both = rest(&seen, case.near).zip(rest(&mine, case.near));
        out.rest = both.map(|(a, b)| [[a.0, b.0], [a.1, b.1]]);
        return Some(out);
    }
    let (a, b) = (peaks(&seen, case.near), peaks(&mine, case.near));
    out.peaks = a.len().min(b.len());
    out.lone = a.len().max(b.len()) - out.peaks;
    let both: Vec<(&Spot, &Spot)> = a.iter().zip(&b).collect();
    let gaps: Vec<f64> = both.iter().map(|(a, b)| b.0 - a.0).collect();
    out.late = mean(&gaps).unwrap_or(0.0);
    for (gap, (a, b)) in gaps.iter().zip(&both) {
        if gap.abs() > out.latest.abs() {
            out.latest = *gap;
        }
        out.size = out.size.max((a.1 - b.1).abs());
    }
    out.period = period(&a).zip(period(&b)).map(|(a, b)| [a, b]);
    let least = (crate::HOP * case.rate).round() as u32;
    let own: Vec<f64> = run
        .landings
        .iter()
        .filter(|l| l.1 >= least && f64::from(l.0) <= end)
        .map(|l| f64::from(l.0) / case.rate)
        .collect();
    let heard: Vec<f64> = case
        .landed
        .iter()
        .flatten()
        .map(|t| t / case.rate)
        .collect();
    if case.follows.held() {
        let both = left(&a, &heard).zip(left(&b, &own));
        out.left = both.map(|(a, b)| [a, b]);
    }
    for (t, u) in heard.iter().zip(&own) {
        out.hits.push([*t, *u]);
        if let Some((a, b)) = back(&seen, &a, *t).zip(back(&mine, &b, *u)) {
            out.back.push([a, b]);
        }
    }
    Some(out)
}

/// Turns go on past half way round, and don't jump back.
fn unwound(follows: Follows, points: impl Iterator<Item = Spot>) -> Vec<Spot> {
    let mut last = None::<f64>;
    points
        .map(|(t, v)| {
            let own = last.map_or(v, |last| last + apart(follows, v, last));
            last = Some(own);
            (t, own)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toy::{self, Toy};
    use crate::{Quantity, Recipe, Stage};

    #[test]
    fn a_softer_spring_comes_later_and_a_freer_hinge_keeps_more() {
        let truth = [(Quantity::Stiffness, 4.0), (Quantity::Damping, 0.05)];
        let job = toy::swing(&truth, &[(30.0, 0.0)], 4.0);
        let mut toy = Toy::of(&job, &truth);
        let mut go = |stiff: f64, hold: f64| {
            let all = [
                (Quantity::Stiffness, stiff),
                (Quantity::Damping, hold),
                (Quantity::Mass, 1.0),
            ];
            let runs = toy.play(&[Recipe::from(all)]).unwrap();
            beat(&job.learn[0], &runs[0][0]).unwrap()
        };
        let same = go(4.0, 0.05);
        assert!(same.latest.abs() < 1e-3 && same.size < 0.01 && same.lone == 0);
        let [seen, mine] = same.left.unwrap();
        assert!((seen - mine).abs() < 1e-3 && seen < 1.0 && seen > 0.7);
        let soft = go(3.0, 0.05);
        let [seen, mine] = soft.period.unwrap();
        assert!(mine > seen && soft.late > 0.0);
        let free = go(4.0, 0.01);
        let [seen, mine] = free.left.unwrap();
        assert!(mine > seen);
    }

    #[test]
    fn hits_are_put_beside_each_other_in_order() {
        let with = |bounce| {
            [
                (Quantity::Stiffness, 1.0),
                (Quantity::Damping, 0.03),
                (Quantity::Bounce, bounce),
            ]
        };
        let truth = with(0.6);
        let job = toy::lantern(&truth, &[(40.0, 0.0)], 4.0, Some(-8.0));
        let mut toy = Toy::of(&job, &[]);
        toy.wall = Some(-8.0);
        let dull = Recipe::from(with(0.3));
        let runs = toy.play(&[truth.into(), dull]).unwrap();
        let same = beat(&job.learn[0], &runs[0][0]).unwrap();
        assert!(same.hits.len() > 1 && same.hits.iter().all(|[a, b]| (a - b).abs() < 1e-6));
        let other = beat(&job.learn[0], &runs[1][0]).unwrap();
        let [seen, mine] = other.back[0];
        assert!(mine < seen * 0.8, "{seen} {mine}");
    }
}

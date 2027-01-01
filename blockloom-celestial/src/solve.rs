//! The two solvers. Each makes one [`Path`] at a time from a [`Front`], and
//! what it makes depends on nothing but that: not on who asks, how far, or
//! how often.
//!
//! *Careful* is an implicit method of order 15 on Gauss and Radau's nodes
//! (Everhart 1985; Rein and Spiegel, arXiv:1409.4779), with the length of a
//! step from how fast forces change (Pham, Rein and Spiegel, 2024). Written
//! from the papers. *Even* is kick, drift, kick.

use crate::doc::Solver;
use crate::field::{Base, EXTRA, Matter, PLACE, TooClose, change};
use crate::path::{Front, Last, Path, TERMS, Terms, gained, gone, three};
use crate::time::{Fine, floor, long};
use std::sync::{Arc, OnceLock};

/// Gauss and Radau's nodes for eight points, the first at 0: the others are
/// the roots of `(P7 + P8) / (1 + x)` moved to 0..1.
#[allow(clippy::excessive_precision)]
pub const NODES: [f64; 8] = [
    0.0,
    0.056_262_560_536_922_146_465_652_191_032,
    0.180_240_691_736_892_364_987_579_942_809,
    0.352_624_717_113_169_637_373_907_770_171,
    0.547_153_626_330_555_383_001_448_557_652,
    0.734_210_177_215_410_531_523_210_608_306,
    0.885_320_946_839_095_768_090_359_762_932,
    0.977_520_613_561_287_501_891_174_500_429,
];

/// How small the last term of a step is kept against the whole, in the sense
/// of Rein and Spiegel.
const SMALL: f64 = 1e-9;
/// Goes over the corrections at most this often.
const ROUNDS: usize = 12;
/// A step may get this many times longer than the one before, and is made
/// again when it ought to have been this much shorter.
const SHORTER: f64 = 0.25;

/// No step is longer, however empty a system is: about thirty years.
const LONGEST: f64 = 1e9;

/// Why a solver can't go on from where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stuck {
    /// Two bodies too close for any step it can count.
    Close(usize, usize),
    /// Something grew past what numbers hold.
    Lost,
}

impl From<TooClose> for Stuck {
    fn from(close: TooClose) -> Self {
        Self::Close(close.0, close.1)
    }
}

/// What the work of a step is counted in: pairs of bodies looked at.
pub type Work = u64;

fn pairs(n: usize) -> Work {
    (n * n.saturating_sub(1) / 2).max(1) as Work
}

/// One step from `front`, never past `limit`.
pub fn step(
    solver: Solver,
    matter: &[Matter],
    front: &Arc<Front>,
    limit: Fine,
) -> Result<(Path, Front, Work), Stuck> {
    debug_assert!(limit > front.at);
    match solver {
        Solver::Careful => careful(matter, front, limit),
        Solver::Even { seconds } => {
            let long = floor(seconds).filter(|t| *t > 0).ok_or(Stuck::Lost)?;
            even(matter, front, long, limit)
        }
    }
}

/// Powers of `s (s - h1) (s - h2) ..` for each node, which turn differences
/// into terms.
fn powers() -> &'static [[f64; TERMS]; TERMS] {
    static MADE: OnceLock<[[f64; TERMS]; TERMS]> = OnceLock::new();
    MADE.get_or_init(|| {
        let mut all = [[0.0; TERMS]; TERMS];
        all[0][0] = 1.0;
        for n in 1..TERMS {
            for k in 0..=n {
                let up = if k > 0 { all[n - 1][k - 1] } else { 0.0 };
                all[n][k] = up - NODES[n] * all[n - 1][k];
            }
        }
        all
    })
}

/// `n` over `k`, for the few that are needed.
fn choose(n: usize, k: usize) -> f64 {
    (0..k).fold(1.0, |c, i| c * (n - i) as f64 / (i + 1) as f64)
}

/// The terms of the next step if everything went on as in the last one.
fn guess(last: &Last, next: Fine) -> Option<Terms> {
    let ratio = next as f64 / last.long as f64;
    // Far past what it was made from a guess is worse than none.
    if !(ratio < 20.0) {
        return None;
    }
    #[allow(clippy::needless_range_loop)]
    Some(std::array::from_fn(|k| {
        let power = (0..=k).fold(1.0, |p, _| p * ratio);
        let mut out = vec![0.0; last.terms[0].len()];
        for j in k..TERMS {
            let share = choose(j + 1, k + 1) * power;
            for (o, b) in out.iter_mut().zip(&last.terms[j]) {
                *o += share * b;
            }
        }
        out
    }))
}

/// How hard all others pull on each body, added up without directions, so
/// that one in balance isn't mistaken for one nobody pulls.
fn strain(matter: &[Matter], base: &Base) -> Vec<f64> {
    let mut out = vec![0.0; matter.len()];
    for a in 0..matter.len() {
        for b in a + 1..matter.len() {
            let r2 = base.between(a, b).length_squared();
            out[a] += matter[b].pull() / r2;
            out[b] += matter[a].pull() / r2;
        }
    }
    out
}

/// A first step, well inside the shortest time anything takes.
fn first_step(matter: &[Matter], base: &Base, speed: &[f64]) -> Option<Fine> {
    let mut least = f64::MAX;
    for a in 0..matter.len() {
        for b in a + 1..matter.len() {
            let far = base.between(a, b).length();
            let pull = matter[a].pull() + matter[b].pull();
            let fall = (far * far * far / pull).sqrt();
            let pass = far / (three(speed, a * PLACE) - three(speed, b * PLACE)).length();
            least = least.min(fall * 0.02).min(pass * 0.05);
        }
    }
    // Alone one goes straight on, for as long as it likes.
    floor(least.min(LONGEST)).map(|t| t.max(1))
}

fn tidal(matter: &[Matter]) -> bool {
    matter.iter().any(|m| m.drag != 0.0)
}

fn careful(
    matter: &[Matter],
    start: &Arc<Front>,
    limit: Fine,
) -> Result<(Path, Front, Work), Stuck> {
    let base = Base::new(&start.places).ok_or(Stuck::Lost)?;
    let (n, places) = (matter.len(), matter.len() * PLACE);
    let tides = tidal(matter);
    let all = places + if tides { n * EXTRA } else { 0 };
    let scale = strain(matter, &base);
    let mut work = pairs(n);
    let (mut moved, mut speed) = (vec![0.0; places], start.speed.clone());
    let mut extra = if tides {
        start.extra.clone()
    } else {
        Vec::new()
    };
    let mut first = vec![0.0; all];
    change(matter, &base, &moved, &speed, &extra, &mut first)?;
    work += pairs(n);
    let wish = match start.next {
        Some(next) => next,
        None => first_step(matter, &base, &start.speed).ok_or(Stuck::Lost)?,
    };
    let mut wish = wish.max(1);
    let powers = powers();
    let mut now = vec![0.0; all];
    loop {
        let size = wish.min(limit - start.at);
        let dt = long(size);
        let mut terms: Terms = (start.last.as_ref())
            .and_then(|last| guess(last, size))
            .unwrap_or_else(|| std::array::from_fn(|_| vec![0.0; all]));
        // Differences that belong to those terms, from the top down.
        let mut steps = terms.clone();
        for k in 0..all {
            for t in (0..TERMS).rev() {
                let mut v = terms[t][k];
                for above in t + 1..TERMS {
                    v -= powers[above][t] * steps[above][k];
                }
                steps[t][k] = v;
            }
        }
        let mut was = f64::MAX;
        for round in 0..ROUNDS {
            let mut off = 0.0f64;
            for node in 1..=TERMS {
                let s = NODES[node];
                for (k, m) in moved.iter_mut().enumerate() {
                    *m = gone(s, dt, start.speed[k], first[k], &terms, k);
                }
                if tides {
                    for (k, v) in speed.iter_mut().enumerate() {
                        *v = start.speed[k] + gained(s, dt, first[k], &terms, k);
                    }
                    for (k, v) in extra.iter_mut().enumerate() {
                        let k2 = places + k;
                        *v = start.extra[k] + gained(s, dt, first[k2], &terms, k2);
                    }
                }
                change(matter, &base, &moved, &speed, &extra, &mut now)?;
                work += pairs(n);
                for k in 0..all {
                    let mut v = (now[k] - first[k]) / s;
                    for before in 1..node {
                        v = (v - steps[before - 1][k]) / (s - NODES[before]);
                    }
                    let by = v - steps[node - 1][k];
                    steps[node - 1][k] = v;
                    for t in 0..node {
                        terms[t][k] += by * powers[node - 1][t];
                    }
                    if node == TERMS && k < places {
                        off = off.max(by.abs() / scale[k / PLACE].max(f64::MIN_POSITIVE));
                    }
                }
            }
            if !off.is_finite() {
                return Err(Stuck::Lost);
            }
            // As good as it gets, or no longer getting better.
            if off < 1e-16 || round > 1 && off >= was {
                break;
            }
            was = off;
        }
        let ideal = match ideal(&scale, &first, &terms, dt) {
            Some(ideal) => floor(ideal.min(LONGEST)).ok_or(Stuck::Lost)?,
            None => size
                .saturating_mul(4)
                .min(floor(LONGEST).ok_or(Stuck::Lost)?),
        };
        if (ideal as f64) < size as f64 * SHORTER {
            if size <= 1 || ideal < 1 {
                let (a, b) = closest(&base, n);
                return Err(Stuck::Close(a, b));
            }
            wish = ideal;
            continue;
        }
        let path = Path {
            start: start.clone(),
            to: start.at + size,
            unsure: (0..n)
                .map(|k| dt * dt * three(&terms[TERMS - 1], k * PLACE).length() / 72.0)
                .collect(),
            first,
            terms,
        };
        let mut front = path.front(path.to).ok_or(Stuck::Lost)?;
        // One cut short by a limit says little about the next.
        front.next = Some(ideal.min(size.max(wish).saturating_mul(4)).max(1));
        front.last = Some(Arc::new(Last {
            long: size,
            terms: path.terms.clone(),
        }));
        return Ok((path, front, work));
    }
}

/// The step that keeps every body's last term small, in seconds. None when
/// nothing changes at all.
fn ideal(scale: &[f64], first: &[f64], terms: &Terms, dt: f64) -> Option<f64> {
    let mut least = f64::MAX;
    for (body, scale) in scale.iter().enumerate() {
        let k = body * PLACE;
        let (mut jerk, mut snap) = (glam::DVec3::ZERO, glam::DVec3::ZERO);
        for (t, term) in terms.iter().enumerate() {
            let term = three(term, k);
            jerk += term * (t + 1) as f64;
            snap += term * ((t + 1) * t) as f64;
        }
        let whole = scale.max(three(first, k).length());
        let changes = jerk.length_squared() + snap.length() * whole;
        if whole > 0.0 && changes > 0.0 {
            least = least.min(2.0 * whole * whole / changes);
        }
    }
    // (5040 ε)^(1/7), from the size of a seventh derivative's term.
    (least < f64::MAX).then(|| dt * least.sqrt() * libm::pow(5040.0 * SMALL, 1.0 / 7.0))
}

fn closest(base: &Base, n: usize) -> (usize, usize) {
    let mut best = (0, 0, f64::MAX);
    for a in 0..n {
        for b in a + 1..n {
            let far = base.between(a, b).length_squared();
            if far < best.2 {
                best = (a, b, far);
            }
        }
    }
    (best.0, best.1)
}

fn even(
    matter: &[Matter],
    start: &Arc<Front>,
    size: Fine,
    limit: Fine,
) -> Result<(Path, Front, Work), Stuck> {
    let size = size.min(limit - start.at);
    let dt = long(size);
    let base = Base::new(&start.places).ok_or(Stuck::Lost)?;
    let all = matter.len() * PLACE;
    let mut first = vec![0.0; all];
    let still = vec![0.0; all];
    change(matter, &base, &still, &start.speed, &[], &mut first)?;
    let moved: Vec<f64> = (0..all)
        .map(|k| (start.speed[k] + first[k] * (dt * 0.5)) * dt)
        .collect();
    let mut then = vec![0.0; all];
    change(matter, &base, &moved, &start.speed, &[], &mut then)?;
    // The one curve that has the places, speeds and accelerations of both
    // ends, as terms of the acceleration.
    let mut terms: Terms = std::array::from_fn(|_| vec![0.0; all]);
    for k in 0..all {
        let a = first[k];
        let place = (moved[k] - start.speed[k] * dt) / (dt * dt) - a * 0.5;
        let speed = (first[k] + then[k]) * 0.5 - a;
        let change = then[k] - a;
        // b0/6 + b1/12 + b2/20, b0/2 + b1/3 + b2/4 and b0 + b1 + b2.
        terms[0][k] = 60.0 * place - 24.0 * speed + 3.0 * change;
        terms[1][k] = -180.0 * place + 84.0 * speed - 12.0 * change;
        terms[2][k] = 120.0 * place - 60.0 * speed + 10.0 * change;
    }
    let path = Path {
        start: start.clone(),
        to: start.at + size,
        unsure: (0..matter.len())
            .map(|k| (three(&then, k * PLACE) - three(&first, k * PLACE)).length() * dt * dt / 12.0)
            .collect(),
        first: first.clone(),
        terms,
    };
    let mut front = path.front(path.to).ok_or(Stuck::Lost)?;
    // Both ends by the method itself. The curve between them has the same
    // but for its rounding, which would add up.
    for (k, place) in front.places.iter_mut().enumerate() {
        let to = start.places[k].offset(three(&moved, k * PLACE));
        *place = to.ok_or(Stuck::Lost)?;
    }
    for k in 0..all {
        let more = (first[k] + then[k]) * (dt * 0.5) + start.slip[k];
        front.speed[k] = start.speed[k] + more;
        front.slip[k] = more - (front.speed[k] - start.speed[k]);
    }
    if front.speed.iter().any(|v| !v.is_finite()) {
        return Err(Stuck::Lost);
    }
    Ok((path, front, pairs(matter.len()) * 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nodes_are_roots_of_the_polynomial_they_come_from() {
        // Legendre by its recurrence, in double precision.
        let p = |n: usize, x: f64| {
            let (mut a, mut b) = (1.0, x);
            for k in 1..n {
                let next = ((2 * k + 1) as f64 * x * b - k as f64 * a) / (k + 1) as f64;
                (a, b) = (b, next);
            }
            b
        };
        for h in NODES {
            let x = 2.0 * h - 1.0;
            let f = p(7, x) + p(8, x);
            assert!(f.abs() < 2e-14, "{h}: {f}");
        }
        assert!(NODES.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a_curve_through_both_ends_has_what_both_ends_have() {
        let matter = [1.0e17, 2.0e16].map(|mass| Matter {
            mass,
            radius: 1.0,
            inertia: 1.0,
            drag: 0.0,
        });
        let place = |x| blockloom_planet::place::Place::from_metres(glam::DVec3::X * x).unwrap();
        let start = Arc::new(Front {
            at: 0,
            places: vec![place(0.0), place(9000.0)],
            speed: vec![0.0, 0.0, 0.0, 0.0, 3.0, 20.0],
            slip: vec![0.0; 6],
            extra: vec![0.0; 8],
            turns: vec![glam::DQuat::IDENTITY; 2],
            next: None,
            last: None,
        });
        let (path, front, _) = even(&matter, &start, 1 << 24, Fine::MAX).unwrap();
        let mut then = vec![0.0; 6];
        let base = Base::new(&front.places).unwrap();
        change(&matter, &base, &[0.0; 6], &front.speed, &[], &mut then).unwrap();
        for k in 0..6 {
            let end: f64 = path.first[k] + path.terms.iter().map(|t| t[k]).sum::<f64>();
            assert!((end - then[k]).abs() < 1e-12, "{end} {}", then[k]);
            let want = start.speed[k] + (path.first[k] + then[k]) * 0.5 * path.long();
            assert!((front.speed[k] - want).abs() < 1e-12);
        }
    }
}

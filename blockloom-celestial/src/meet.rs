//! When two bodies touch, and what comes of it.
//!
//! A meeting is looked for along all of a step and not at its ends: a stretch
//! is only passed over when the two are further apart in the middle of it
//! than they could close in on either side. What can't be told apart from a
//! touch counts as one and says so.

use crate::doc::G;
use crate::field::{Base, EXTRA, Energy, Matter, PLACE};
use crate::path::{Curve, Front, Path, energy, momentum, three};
use crate::solve::Work;
use crate::time::Fine;
use glam::DVec3;
use serde::{Deserialize, Serialize};

/// Two bodies and the first moment of a step by which they touch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Meeting {
    pub a: usize,
    pub b: usize,
    pub at: Fine,
    /// False when they pass so close that the solver can't tell.
    pub sure: bool,
}

/// Looks at one stretch this often before it gives up.
const MOST: u32 = 200_000;

/// So many looks that the two must be gliding along each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tangled(pub usize, pub usize);

/// Radii may change evenly over the step: at its start, and by how much.
struct Gap {
    curve: Curve,
    near: f64,
    grows: f64,
    unsure: f64,
}

impl Gap {
    /// Metres between the two surfaces.
    fn at(&self, s: f64) -> f64 {
        self.curve.at(s).length() - self.near - self.grows * s
    }

    /// From a first touch on, whether they go into each other for certain
    /// and don't only graze: later in this step, or by going on straight.
    fn closes(&self, s: f64) -> bool {
        let sure = |gap: f64| gap < -self.unsure;
        let later = (0..40).any(|k| sure(self.at(s + (1.0 - s) * 0.5f64.powi(k))));
        let (from, way) = (self.curve.at(s), self.curve.goes(s));
        let t = -from.dot(way) / way.length_squared();
        let past = (from + way * t).length() - self.near - self.grows * s;
        later || t > 0.0 && sure(past)
    }
}

/// The first meetings of a step, all at one moment. `radii` are those at the
/// start and the end of it.
pub fn first(
    path: &Path,
    base: &Base,
    radii: &[[f64; 2]],
    work: &mut Work,
) -> Result<Vec<Meeting>, Tangled> {
    let n = path.start.len();
    let whole = path.to - path.start.at;
    let mut found: Vec<Meeting> = Vec::new();
    for a in 0..n {
        for b in a + 1..n {
            *work += 1;
            let curve = path.between(base, a, b);
            let [near, end] = [0, 1].map(|k| radii[a][k] + radii[b][k]);
            let gap = Gap {
                curve,
                near,
                grows: end - near,
                unsure: path.unsure[a] + path.unsure[b] + near * 1e-12,
            };
            if curve.0[0].length() - curve.widest() - near.max(end) > gap.unsure {
                continue;
            }
            let mut looks = 0;
            let limit = found.first().map_or(path.to, |m| m.at) - path.start.at;
            let hit = search(&gap, 0, limit, whole, &mut looks);
            *work += Work::from(looks);
            match hit {
                Err(()) => return Err(Tangled(a, b)),
                Ok(None) => {}
                Ok(Some((at, sure))) => {
                    let at = path.start.at + at;
                    if found.first().is_some_and(|m| at < m.at) {
                        found.clear();
                    }
                    found.push(Meeting { a, b, at, sure });
                }
            }
        }
    }
    Ok(found)
}

/// The first moment from `low` to `high` by which the gap is closed, on the
/// solver's own grid.
fn search(
    gap: &Gap,
    low: Fine,
    high: Fine,
    whole: Fine,
    looks: &mut u32,
) -> Result<Option<(Fine, bool)>, ()> {
    *looks += 1;
    if *looks > MOST {
        return Err(());
    }
    let share = |at: Fine| at as f64 / whole as f64;
    let (s0, s1) = (share(low), share(high));
    let fastest = gap.curve.fastest(s1) + gap.grows.abs();
    let middle = gap.at((s0 + s1) * 0.5);
    if middle - fastest * (s1 - s0) * 0.5 > gap.unsure {
        return Ok(None);
    }
    if high - low <= 1 {
        // Under a millionth of a second it is a straight line, but for how
        // far it bends.
        let (p, q) = (gap.curve.at(s0), gap.curve.at(s1));
        let way = q - p;
        let t = (-p.dot(way) / way.length_squared()).clamp(0.0, 1.0);
        let t = if t.is_finite() { t } else { 0.0 };
        let near = (p + way * t).length() - gap.near - gap.grows * (s0 + (s1 - s0) * t);
        let bend = gap.curve.sharpest(s1) * (s1 - s0) * (s1 - s0) / 8.0;
        if near > gap.unsure + bend {
            return Ok(None);
        }
        let at = if gap.at(s0) <= gap.unsure { low } else { high };
        return Ok(Some((at, gap.closes(s0))));
    }
    let half = low + (high - low) / 2;
    match search(gap, low, half, whole, looks)? {
        Some(hit) => Ok(Some(hit)),
        None => search(gap, half, high, whole, looks),
    }
}

/// What a collision did, to the last joule that is accounted for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Merged {
    /// What is left, and what went into it.
    pub into: String,
    pub gone: Vec<String>,
    pub sure: bool,
    pub mass: f64,
    pub before: Energy,
    pub after: Energy,
    /// Joules of falling and turning that became warmth. It is booked with
    /// the heat of the body that is left.
    pub warmed: f64,
    /// Joules of pull between those that met, which is now inside one body
    /// and no longer counted.
    pub inside: f64,
    /// Joules of pull to everybody else that changed because their masses
    /// are now in one place.
    pub moved: f64,
}

/// Why two that met can't become one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Apart {
    /// It would turn with more energy than there is.
    Energy { needs: f64, has: f64 },
    /// It would turn so fast that it couldn't hold itself.
    Spin,
}

/// Puts some bodies together into the heaviest one. Mass, drift and turning
/// are kept; what is lost of motion is warmth. None of it is a model of rock.
pub fn merge(
    matter: &[Matter],
    front: &Front,
    which: &[usize],
    names: &[String],
    grounded: &[bool],
    sure: bool,
) -> Result<(Vec<Matter>, Front, Merged), Apart> {
    let heavy = *(which.iter())
        .max_by(|a, b| {
            let by_ground = grounded[**a].cmp(&grounded[**b]);
            let by_mass = matter[**a].mass.total_cmp(&matter[**b].mass);
            by_ground.then(by_mass).then(names[**b].cmp(&names[**a]))
        })
        .expect("something met");
    let before = energy(matter, front);
    let from = front.places[heavy];
    let way = |k: usize| front.places[k].from(&from, f64::MAX).unwrap_or(DVec3::NAN);
    let mass: f64 = which.iter().map(|k| matter[*k].mass).sum();
    let share = |f: &dyn Fn(usize) -> DVec3| -> DVec3 {
        which.iter().map(|k| f(*k) * matter[*k].mass).sum::<DVec3>() / mass
    };
    let (middle, going) = (share(&way), share(&|k| front.speed_of(k)));
    let (mut round, mut has, mut inside) = (DVec3::ZERO, 0.0, 0.0);
    for (i, &k) in which.iter().enumerate() {
        let m = &matter[k];
        let off = front.speed_of(k) - going;
        round += (way(k) - middle).cross(off) * m.mass + front.spin_of(k) * m.inertia;
        has += 0.5 * m.mass * off.length_squared()
            + 0.5 * m.inertia * front.spin_of(k).length_squared();
        for &other in &which[i + 1..] {
            inside -= G * m.mass * matter[other].mass / (way(k) - way(other)).length();
        }
    }
    let was = matter[heavy];
    let radius = if grounded[heavy] {
        was.radius
    } else {
        libm::cbrt(which.iter().map(|k| cube(matter[*k].radius)).sum())
    };
    let inertia = was.inertia / (was.mass * was.radius * was.radius) * mass * radius * radius;
    let spin = round / inertia;
    let needs = 0.5 * inertia * spin.length_squared();
    if needs > has * (1.0 + 1e-12) {
        return Err(Apart::Energy { needs, has });
    }
    if spin.length_squared() * radius * radius * radius > G * mass {
        return Err(Apart::Spin);
    }
    let warmed = (has - needs).max(0.0);
    let (mut next, mut left) = (front.clone(), matter.to_vec());
    next.forget();
    next.places[heavy] = from.offset(middle).unwrap_or(from);
    for axis in 0..3 {
        next.speed[heavy * PLACE + axis] = going[axis];
        next.slip[heavy * PLACE + axis] = 0.0;
        next.extra[heavy * EXTRA + axis] = spin[axis];
    }
    next.extra[heavy * EXTRA + 3] = which.iter().map(|k| front.heat_of(*k)).sum::<f64>() + warmed;
    left[heavy] = Matter {
        mass,
        radius,
        inertia,
        drag: was.drag * libm::pow(radius / was.radius, 5.0),
    };
    let mut gone: Vec<usize> = which.iter().copied().filter(|k| *k != heavy).collect();
    gone.sort_unstable();
    for &k in gone.iter().rev() {
        drop_body(&mut next, k);
        left.remove(k);
    }
    let after = energy(&left, &next);
    let merged = Merged {
        into: names[heavy].clone(),
        gone: gone.iter().map(|k| names[*k].clone()).collect(),
        sure,
        mass,
        before,
        after,
        warmed,
        inside,
        moved: after.height - (before.height - inside),
    };
    Ok((left, next, merged))
}

/// Takes one body out of a front.
pub fn drop_body(front: &mut Front, k: usize) {
    front.places.remove(k);
    front.turns.remove(k);
    front.speed.drain(k * PLACE..(k + 1) * PLACE);
    front.slip.drain(k * PLACE..(k + 1) * PLACE);
    front.extra.drain(k * EXTRA..(k + 1) * EXTRA);
}

/// How much drift and turning two fronts differ by, against what there is.
pub fn kept(before: (&[Matter], &Front), after: (&[Matter], &Front)) -> (f64, f64) {
    let (a, b) = (momentum(before.0, before.1), momentum(after.0, after.1));
    let size: f64 = (before.0.iter().enumerate())
        .map(|(k, m)| m.mass * three(&before.1.speed, k * PLACE).length())
        .sum();
    let round = a.1.length().max(b.1.length());
    (
        (a.0 - b.0).length() / size.max(f64::MIN_POSITIVE),
        (a.1 - b.1).length() / round.max(f64::MIN_POSITIVE),
    )
}

fn cube(v: f64) -> f64 {
    v * v * v
}

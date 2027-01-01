//! One step of a solver, kept as the curves everything went along, so that
//! any moment in it can be asked for and asking changes nothing.

use crate::field::{Base, EXTRA, Matter, PLACE};
use crate::time::{Fine, long};
use blockloom_planet::place::Place;
use glam::{DQuat, DVec3};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Terms of an acceleration over a step, past the constant one.
pub const TERMS: usize = 7;

/// A term for every number of the solver, by power.
pub type Terms = [Vec<f64>; TERMS];

/// Everything a solver goes on from. Two that are equal go the same way, bit
/// for bit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Front {
    pub at: Fine,
    pub places: Vec<Place>,
    pub speed: Vec<f64>,
    /// What didn't fit into `speed` when it was added up.
    pub slip: Vec<f64>,
    /// Each body's turning, radians a second, and the heat of its tide.
    pub extra: Vec<f64>,
    pub turns: Vec<DQuat>,
    /// How long the solver wants its next step to be.
    pub next: Option<Fine>,
    /// How the last step went, to guess the next one from.
    pub last: Option<Arc<Last>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Last {
    pub long: Fine,
    pub terms: Terms,
}

impl Front {
    pub fn len(&self) -> usize {
        self.places.len()
    }

    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    pub fn speed_of(&self, k: usize) -> DVec3 {
        three(&self.speed, k * PLACE)
    }

    pub fn spin_of(&self, k: usize) -> DVec3 {
        three(&self.extra, k * EXTRA)
    }

    pub fn heat_of(&self, k: usize) -> f64 {
        self.extra[k * EXTRA + 3]
    }

    /// Goes on from here as if nothing was known of how it went before.
    pub fn forget(&mut self) {
        (self.next, self.last) = (None, None);
    }
}

pub(crate) fn three(v: &[f64], k: usize) -> DVec3 {
    DVec3::new(v[k], v[k + 1], v[k + 2])
}

/// The step from `start` on, and what every number did in it.
#[derive(Debug, Clone)]
pub struct Path {
    pub start: Arc<Front>,
    pub to: Fine,
    /// Accelerations at the start, and with tides what changed the extras.
    pub first: Vec<f64>,
    pub terms: Terms,
    /// How far a place may be off within this step, metres, as the solver
    /// judges it. Not a bound on the whole run.
    pub unsure: Vec<f64>,
}

/// Shares of each term in a place, a speed.
const IN_PLACE: [f64; TERMS] = [
    1.0 / 6.0,
    1.0 / 12.0,
    1.0 / 20.0,
    1.0 / 30.0,
    1.0 / 42.0,
    1.0 / 56.0,
    1.0 / 72.0,
];
const IN_SPEED: [f64; TERMS] = [
    1.0 / 2.0,
    1.0 / 3.0,
    1.0 / 4.0,
    1.0 / 5.0,
    1.0 / 6.0,
    1.0 / 7.0,
    1.0 / 8.0,
];

/// How far a number that starts at `speed` goes in a share `s` of `dt`.
#[inline]
pub(crate) fn gone(s: f64, dt: f64, speed: f64, first: f64, terms: &Terms, k: usize) -> f64 {
    let mut sum = 0.0;
    for t in (0..TERMS).rev() {
        sum = (sum + terms[t][k] * IN_PLACE[t]) * s;
    }
    s * dt * (speed + s * dt * (first * 0.5 + sum))
}

/// How much faster it is by then.
#[inline]
pub(crate) fn gained(s: f64, dt: f64, first: f64, terms: &Terms, k: usize) -> f64 {
    let mut sum = 0.0;
    for t in (0..TERMS).rev() {
        sum = (sum + terms[t][k] * IN_SPEED[t]) * s;
    }
    s * dt * (first + sum)
}

/// A turn by an angle given as a vector.
pub fn turned_by(angle: DVec3) -> DQuat {
    let size = angle.length();
    let half = size * 0.5;
    // sin(x)/x, which is 1 at nought.
    let share = if half < 1e-4 {
        0.5 - half * half / 12.0
    } else {
        libm::sin(half) / size
    };
    let v = angle * share;
    DQuat::from_xyzw(v.x, v.y, v.z, libm::cos(half))
}

impl Path {
    pub fn long(&self) -> f64 {
        long(self.to - self.start.at)
    }

    pub fn holds(&self, at: Fine) -> bool {
        self.start.at <= at && at <= self.to
    }

    /// The share of this step that has gone by then.
    pub fn share(&self, at: Fine) -> f64 {
        (at - self.start.at) as f64 / (self.to - self.start.at) as f64
    }

    pub fn moved(&self, k: usize, s: f64) -> DVec3 {
        let dt = self.long();
        DVec3::from_array(std::array::from_fn(|axis| {
            let k = k * PLACE + axis;
            gone(s, dt, self.start.speed[k], self.first[k], &self.terms, k)
        }))
    }

    pub fn place(&self, k: usize, s: f64) -> Option<Place> {
        self.start.places[k].offset(self.moved(k, s))
    }

    pub fn speed(&self, k: usize, s: f64) -> DVec3 {
        let dt = self.long();
        DVec3::from_array(std::array::from_fn(|axis| {
            let k = k * PLACE + axis;
            self.start.speed[k] + gained(s, dt, self.first[k], &self.terms, k)
        }))
    }

    fn tidal(&self) -> bool {
        self.first.len() > self.start.speed.len()
    }

    pub fn spin(&self, k: usize, s: f64) -> DVec3 {
        let was = self.start.spin_of(k);
        if !self.tidal() {
            return was;
        }
        let (dt, from) = (self.long(), self.start.speed.len());
        was + DVec3::from_array(std::array::from_fn(|axis| {
            let k = from + k * EXTRA + axis;
            gained(s, dt, self.first[k], &self.terms, k)
        }))
    }

    pub fn heat(&self, k: usize, s: f64) -> f64 {
        let was = self.start.heat_of(k);
        if !self.tidal() {
            return was;
        }
        let k = self.start.speed.len() + k * EXTRA + 3;
        was + gained(s, self.long(), self.first[k], &self.terms, k)
    }

    /// Its axes by then. With a tide its axis hardly leans within one step,
    /// so the angles are added up as one.
    pub fn turn(&self, k: usize, s: f64) -> DQuat {
        let (dt, spin) = (self.long(), self.start.spin_of(k));
        let angle = if self.tidal() {
            let from = self.start.speed.len() + k * EXTRA;
            DVec3::from_array(std::array::from_fn(|axis| {
                let k = from + axis;
                gone(s, dt, spin[axis], self.first[k], &self.terms, k)
            }))
        } else {
            spin * (s * dt)
        };
        (turned_by(angle) * self.start.turns[k]).normalize()
    }

    /// Everything at the end of this step, or part of the way.
    pub fn front(&self, at: Fine) -> Option<Front> {
        let s = self.share(at);
        let (n, dt) = (self.start.len(), self.long());
        let places = (0..n).map(|k| self.place(k, s)).collect::<Option<_>>()?;
        let mut speed = self.start.speed.clone();
        let mut slip = self.start.slip.clone();
        for k in 0..speed.len() {
            let more = gained(s, dt, self.first[k], &self.terms, k) + slip[k];
            let sum = speed[k] + more;
            slip[k] = more - (sum - speed[k]);
            speed[k] = sum;
        }
        let mut extra = self.start.extra.clone();
        if self.tidal() {
            let from = speed.len();
            for (k, v) in extra.iter_mut().enumerate() {
                *v += gained(s, dt, self.first[from + k], &self.terms, from + k);
            }
        }
        Some(Front {
            at,
            places,
            speed,
            slip,
            extra,
            turns: (0..n).map(|k| self.turn(k, s)).collect(),
            next: None,
            last: None,
        })
    }

    /// The way from one body to another as a curve over this step.
    pub fn between(&self, base: &Base, a: usize, b: usize) -> Curve {
        let dt = self.long();
        let pair = |v: &[f64]| three(v, b * PLACE) - three(v, a * PLACE);
        let mut c = [DVec3::ZERO; TERMS + 3];
        c[0] = base.between(b, a);
        c[1] = pair(&self.start.speed) * dt;
        c[2] = pair(&self.first) * (dt * dt * 0.5);
        for t in 0..TERMS {
            c[t + 3] = pair(&self.terms[t]) * (dt * dt * IN_PLACE[t]);
        }
        Curve(c)
    }

    /// Metres a second two bodies pass each other at, at most.
    pub fn fastest_between(&self, a: usize, b: usize) -> f64 {
        let dt = self.long();
        let pair = |v: &[f64]| (three(v, b * PLACE) - three(v, a * PLACE)).length();
        let terms: f64 = (self.terms.iter().enumerate())
            .map(|(t, term)| pair(term) * IN_SPEED[t])
            .sum();
        pair(&self.start.speed) + dt * (pair(&self.first) + terms)
    }

    pub fn base(&self) -> Option<Base> {
        Base::new(&self.start.places)
    }
}

/// A place that changes as a sum of powers of a share of a step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve(pub [DVec3; TERMS + 3]);

impl Curve {
    pub fn at(&self, s: f64) -> DVec3 {
        self.0.iter().rev().fold(DVec3::ZERO, |sum, c| sum * s + *c)
    }

    /// How it goes at `s`, in metres for a whole step.
    pub fn goes(&self, s: f64) -> DVec3 {
        (1..self.0.len())
            .rev()
            .fold(DVec3::ZERO, |sum, k| sum * s + self.0[k] * k as f64)
    }

    /// Never goes faster than this up to `s`, in metres for a whole step.
    pub fn fastest(&self, s: f64) -> f64 {
        let mut sum = 0.0;
        for k in (1..self.0.len()).rev() {
            sum = sum * s + self.0[k].length() * k as f64;
        }
        sum
    }

    /// Its speed never changes faster than this up to `s`.
    pub fn sharpest(&self, s: f64) -> f64 {
        let mut sum = 0.0;
        for k in (2..self.0.len()).rev() {
            sum = sum * s + self.0[k].length() * (k * (k - 1)) as f64;
        }
        sum
    }

    /// Never further from where it began than this.
    pub fn widest(&self) -> f64 {
        self.0[1..].iter().map(|c| c.length()).sum()
    }
}

/// The energy of motion and turning of everything in a front, and its heat.
pub fn energy(matter: &[Matter], front: &Front) -> crate::field::Energy {
    let mut out = crate::field::Energy {
        height: crate::field::height(matter, &front.places),
        ..Default::default()
    };
    for (k, m) in matter.iter().enumerate() {
        out.motion += 0.5 * m.mass * front.speed_of(k).length_squared();
        out.turning += 0.5 * m.inertia * front.spin_of(k).length_squared();
        out.heat += front.heat_of(k);
    }
    out
}

/// What a whole system has that only its author can change: how it drifts,
/// and how it goes round its own middle of mass, turning included.
pub fn momentum(matter: &[Matter], front: &Front) -> (DVec3, DVec3) {
    let mass: f64 = matter.iter().map(|m| m.mass).sum();
    let (mut drift, mut round) = (DVec3::ZERO, DVec3::ZERO);
    let Some(from) = front.places.first() else {
        return (drift, round);
    };
    let way = |k: usize| front.places[k].from(from, f64::MAX).unwrap_or(DVec3::NAN);
    let mut middle = DVec3::ZERO;
    for (k, m) in matter.iter().enumerate() {
        drift += front.speed_of(k) * m.mass;
        middle += way(k) * m.mass;
    }
    let (middle, going) = (middle / mass, drift / mass);
    for (k, m) in matter.iter().enumerate() {
        round += (way(k) - middle).cross(front.speed_of(k) - going) * m.mass;
        round += front.spin_of(k) * m.inertia;
    }
    (drift, round)
}

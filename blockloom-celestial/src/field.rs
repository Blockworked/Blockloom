//! What bodies do to each other: every pair pulls, and a late tide drags.
//!
//! Both halves of a pair come from one number, so what one gains the other
//! loses, to the last bit that sums keep.

use crate::doc::G;
use blockloom_planet::place::{Place, SECTOR};
use glam::DVec3;

/// What about a body its motion depends on.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Matter {
    pub mass: f64,
    pub radius: f64,
    /// Kilograms times square metres.
    pub inertia: f64,
    /// `3 k τ G R⁵` of its tide, 0 without one.
    pub drag: f64,
}

impl Matter {
    pub fn pull(&self) -> f64 {
        G * self.mass
    }
}

/// Numbers a body has in the solver: three for its place, then for its
/// turning and the heat of its tide.
pub const PLACE: usize = 3;
pub const EXTRA: usize = 4;

/// Places at the start of a step, taken apart so that subtracting two is as
/// exact however far out both are.
#[derive(Debug, Clone, Default)]
pub struct Base {
    sector: Vec<DVec3>,
    rest: Vec<DVec3>,
}

impl Base {
    pub fn new(places: &[Place]) -> Option<Self> {
        // Counted from the first one's sector, so large numbers cancel as
        // whole numbers.
        let from = places.first().map_or([0; 3], |p| p.sector());
        let mut base = Self::default();
        for place in places {
            let mut near = DVec3::ZERO;
            for axis in 0..3 {
                let far = i128::from(place.sector()[axis]) - i128::from(from[axis]);
                if far.unsigned_abs() > 1 << 53 {
                    return None;
                }
                near[axis] = far as f64 * SECTOR;
            }
            base.sector.push(near);
            base.rest.push(place.rest());
        }
        Some(base)
    }

    pub fn len(&self) -> usize {
        self.rest.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    /// From `b` to `a`.
    #[inline]
    pub fn between(&self, a: usize, b: usize) -> DVec3 {
        (self.sector[a] - self.sector[b]) + (self.rest[a] - self.rest[b])
    }
}

/// Two bodies so close that the pull between them is no number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooClose(pub usize, pub usize);

fn three(v: &[f64], k: usize) -> DVec3 {
    DVec3::new(v[k], v[k + 1], v[k + 2])
}

fn add(v: &mut [f64], k: usize, by: DVec3) {
    v[k] += by.x;
    v[k + 1] += by.y;
    v[k + 2] += by.z;
}

/// How everything changes: accelerations, then with tides what changes each
/// turning and heats each body. `moved` is how far each is from its base.
#[allow(clippy::needless_range_loop)]
pub fn change(
    matter: &[Matter],
    base: &Base,
    moved: &[f64],
    speed: &[f64],
    spin: &[f64],
    out: &mut [f64],
) -> Result<(), TooClose> {
    out.fill(0.0);
    let n = matter.len();
    for a in 0..n {
        let (at, pull) = (three(moved, a * 3), matter[a].pull());
        let mut sum = DVec3::ZERO;
        for b in a + 1..n {
            let way = (three(moved, b * 3) - at) + base.between(b, a);
            let r2 = way.length_squared();
            let inverse = 1.0 / (r2 * r2.sqrt());
            if !(inverse.is_finite() && inverse > 0.0) {
                return Err(TooClose(a, b));
            }
            sum += way * (matter[b].pull() * inverse);
            add(out, b * 3, way * (-pull * inverse));
        }
        add(out, a * 3, sum);
    }
    if !spin.is_empty() {
        tides(matter, base, moved, speed, spin, out);
    }
    Ok(())
}

/// A tide that comes a fixed time late, in the form of Mignard: one force
/// along the pair and across it, and the turning it takes that from.
fn tides(
    matter: &[Matter],
    base: &Base,
    moved: &[f64],
    speed: &[f64],
    spin: &[f64],
    out: &mut [f64],
) {
    let n = matter.len();
    let extra = n * PLACE;
    for a in 0..n {
        if matter[a].drag == 0.0 {
            continue;
        }
        let turning = three(spin, a * EXTRA);
        for b in 0..n {
            if a == b {
                continue;
            }
            // From the body with the tide to the one that raises it.
            let way = (three(moved, b * 3) - three(moved, a * 3)) + base.between(b, a);
            let going = three(speed, b * 3) - three(speed, a * 3);
            let r2 = way.length_squared();
            let slip = going - turning.cross(way);
            let hard = matter[a].drag * matter[b].mass * matter[b].mass / (r2 * r2 * r2 * r2 * r2);
            let along = way.dot(going);
            let force = (way * (2.0 * along) + slip * r2) * -hard;
            add(out, b * 3, force / matter[b].mass);
            add(out, a * 3, -force / matter[a].mass);
            add(
                out,
                extra + a * EXTRA,
                way.cross(force) * (-1.0 / matter[a].inertia),
            );
            // What the motion loses, as squares, so it never rounds to
            // nothing or to a gain close to lockstep.
            out[extra + a * EXTRA + 3] += hard * (2.0 * along * along + r2 * slip.length_squared());
        }
    }
}

/// Energy of a system, by where it is.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Energy {
    pub motion: f64,
    pub height: f64,
    pub turning: f64,
    pub heat: f64,
}

impl Energy {
    pub fn all(&self) -> f64 {
        self.motion + self.height + self.turning + self.heat
    }
}

/// The pull between all pairs, as energy. Never above 0.
pub fn height(matter: &[Matter], places: &[Place]) -> f64 {
    let Some(base) = Base::new(places) else {
        return f64::NAN;
    };
    let mut sum = 0.0;
    for a in 0..matter.len() {
        for b in a + 1..matter.len() {
            sum -= matter[a].pull() * matter[b].mass / base.between(a, b).length();
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(at: &[DVec3]) -> Vec<Place> {
        at.iter().map(|p| Place::from_metres(*p).unwrap()).collect()
    }

    #[test]
    fn a_pair_gives_what_it_takes_and_far_out_as_near() {
        let matter = [1.0e17, 3.0e16, 7.0e15].map(|mass| Matter {
            mass,
            ..Matter::default()
        });
        let at = [
            DVec3::new(10.0, 2.0, -5.0),
            DVec3::new(9000.0, 1.0, 40.0),
            DVec3::new(-70.0, 8000.0, 9.5),
        ];
        let far = DVec3::new(1.5e11, -2.0e11, 1024.0 * 77.0);
        let run = |by: DVec3| {
            let places: Vec<Place> = places(&at).iter().map(|p| p.offset(by).unwrap()).collect();
            let base = Base::new(&places).unwrap();
            let mut out = [0.0; 9];
            change(&matter, &base, &[0.0; 9], &[0.0; 9], &[], &mut out).unwrap();
            out
        };
        let near = run(DVec3::ZERO);
        for axis in 0..3 {
            let sum: f64 = (0..3).map(|k| near[k * 3 + axis] * matter[k].mass).sum();
            let most = (0..3)
                .map(|k| (near[k * 3 + axis] * matter[k].mass).abs())
                .fold(0.0, f64::max);
            assert!(sum.abs() <= most * 1e-15, "{sum} of {most}");
        }
        // Moved by 2.5e11 m, whole sectors of it: not one bit changes.
        let sectors = (far / SECTOR).round() * SECTOR;
        assert_eq!(near, run(sectors));
    }

    #[test]
    fn a_tide_keeps_momentum_and_takes_energy_even_close_to_lockstep() {
        let matter = [
            Matter {
                mass: 5.0e17,
                radius: 2000.0,
                inertia: 0.4 * 5.0e17 * 4.0e6,
                drag: 3.0 * 0.3 * 2.0 * G * 2000f64.powi(5),
            },
            Matter {
                mass: 2.0e16,
                radius: 600.0,
                inertia: 0.4 * 2.0e16 * 3.6e5,
                drag: 3.0 * 0.5 * 9.0 * G * 600f64.powi(5),
            },
        ];
        let places = places(&[DVec3::ZERO, DVec3::new(9000.0, 300.0, 50.0)]);
        let base = Base::new(&places).unwrap();
        let way = base.between(1, 0);
        for off in [0.3, 1e-3, 1e-9, 1e-12] {
            let round = DVec3::Y * 0.007;
            // Turning with the orbit but for `off` of it.
            let speed = round.cross(way);
            let speed = [0.0, 0.0, 0.0, speed.x, speed.y, speed.z];
            let w = round * (1.0 + off);
            let spin = [w.x, w.y, w.z, 0.0, w.x, w.y, w.z, 0.0];
            // By itself: next to the pull its last digits would be lost.
            let tide = |spin: &[f64]| {
                let mut out = [0.0; 14];
                tides(&matter, &base, &[0.0; 6], &speed, spin, &mut out);
                out
            };
            let out = tide(&spin);
            let force = [0, 1].map(|k| three(&out, k * 3) * matter[k].mass);
            let size = force[0].length();
            assert!((force[0] + force[1]).length() < size * 1e-12);
            let twist = [0, 1].map(|k| three(&out, 6 + k * 4) * matter[k].inertia);
            let all = way.cross(force[1]) + twist[0] + twist[1];
            assert!(all.length() < (twist[0].length() + twist[1].length()) * 1e-12);
            // What the motion loses is what gets warm. The rest of the sum
            // is far larger than it, so only the large slips can show it.
            let heat = out[9] + out[13];
            assert!(heat > 0.0, "{off}: {heat}");
            let lost = -(three(&speed, 3).dot(force[1]) + w.dot(twist[0]) + w.dot(twist[1]));
            if off > 1e-4 {
                assert!((lost / heat - 1.0).abs() < 1e-6, "{off}: {lost} {heat}");
            }
            // It goes with the square of the slip, all the way down.
            let want = heat / (off * off);
            let first = {
                let w = round * 1.3;
                let out = tide(&[w.x, w.y, w.z, 0.0, w.x, w.y, w.z, 0.0]);
                (out[9] + out[13]) / 0.09
            };
            assert!((want / first - 1.0).abs() < 2e-3, "{off}: {want} {first}");
        }
    }

    #[test]
    fn two_in_one_place_are_refused_and_not_softened() {
        let matter = [Matter {
            mass: 1.0,
            ..Matter::default()
        }; 2];
        let here = places(&[DVec3::ZERO, DVec3::ZERO]);
        let base = Base::new(&here).unwrap();
        let mut out = [0.0; 6];
        let got = change(&matter, &base, &[0.0; 6], &[0.0; 6], &[], &mut out);
        assert_eq!(got, Err(TooClose(0, 1)));
        // So far apart that the square is no number: not a pull of nothing.
        let far = Base {
            sector: vec![DVec3::ZERO, DVec3::X * 1e200],
            rest: vec![DVec3::ZERO; 2],
        };
        let got = change(&matter, &far, &[0.0; 6], &[0.0; 6], &[], &mut out);
        assert_eq!(got, Err(TooClose(0, 1)));
    }
}

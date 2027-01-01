//! Orbits as people write them, and places and speeds as a solver needs them.

use crate::doc::{Body, G, Orbit, Spin, Start, System};
use crate::field::{EXTRA, Matter, PLACE};
use crate::path::Front;
use blockloom_planet::place::Place;
use glam::{DQuat, DVec3};
use std::f64::consts::{PI, TAU};

/// Longest chain of bodies round one another.
pub const DEEPEST: usize = 8;

fn about(axis: DVec3, angle: f64) -> DQuat {
    let (s, c) = (libm::sin(angle * 0.5), libm::cos(angle * 0.5));
    DQuat::from_xyzw(axis.x * s, axis.y * s, axis.z * s, c)
}

/// The angle from the middle of an ellipse for a share of a round.
pub fn eccentric(mean: f64, stretch: f64) -> f64 {
    let mean = mean.rem_euclid(TAU);
    // Between two bounds that always hold, so it can't run away.
    let (mut low, mut high) = (0.0, TAU);
    let mut e = if mean < PI {
        mean + stretch * 0.5
    } else {
        mean - stretch * 0.5
    };
    for _ in 0..200 {
        let f = e - stretch * libm::sin(e) - mean;
        if f > 0.0 {
            high = e;
        } else {
            low = e;
        }
        let next = e - f / (1.0 - stretch * libm::cos(e));
        let next = if next > low && next < high {
            next
        } else {
            (low + high) * 0.5
        };
        if next == e || (next - e).abs() < 1e-16 * TAU {
            return next;
        }
        e = next;
    }
    e
}

/// Takes the flat axes of an orbit to the system's. From +Y it goes round
/// the way a clock doesn't.
fn plane(orbit: &Orbit) -> DQuat {
    about(DVec3::Y, orbit.node.to_radians())
        * about(DVec3::NEG_Z, orbit.tilt.to_radians())
        * about(DVec3::Y, orbit.nearest.to_radians())
}

/// The way from what it goes round, and how fast, for the pull of both.
pub fn state(orbit: &Orbit, pull: f64) -> (DVec3, DVec3) {
    let (a, e) = (orbit.size, orbit.stretch);
    let angle = eccentric(orbit.along.rem_euclid(1.0) * TAU, e);
    let (sin, cos) = (libm::sin(angle), libm::cos(angle));
    let flat = ((1.0 - e) * (1.0 + e)).sqrt();
    let near = 1.0 - e * cos;
    let pace = (pull / a).sqrt() / near;
    // The nearest point is towards -Z.
    let (ahead, side) = (DVec3::NEG_Z, DVec3::NEG_X);
    let way = ahead * (a * (cos - e)) + side * (a * flat * sin);
    let speed = ahead * (-pace * sin) + side * (pace * flat * cos);
    let plane = plane(orbit);
    (plane * way, plane * speed)
}

/// Seconds to go round once.
pub fn round(size: f64, pull: f64) -> f64 {
    TAU * (size * size * size / pull).sqrt()
}

/// What an orbit would be from here on if nobody else pulled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    /// Under 0 when it never comes back.
    pub size: f64,
    pub stretch: f64,
    /// Degrees out of the level plane.
    pub tilt: f64,
    pub nearest: f64,
    /// None when it never comes back.
    pub farthest: Option<f64>,
    pub round: Option<f64>,
}

pub fn shape(way: DVec3, speed: DVec3, pull: f64) -> Shape {
    let far = way.length();
    let energy = speed.length_squared() * 0.5 - pull / far;
    let turning = way.cross(speed);
    let pull_way = speed.cross(turning) / pull - way / far;
    let stretch = pull_way.length();
    let size = -pull / (2.0 * energy);
    let bound = energy < 0.0;
    // Right also where a circle makes 1 - e lose its digits.
    let nearest = turning.length_squared() / (pull * (1.0 + stretch));
    Shape {
        size,
        stretch,
        tilt: libm::acos(turning.normalize_or(DVec3::Y).y.clamp(-1.0, 1.0)).to_degrees(),
        nearest,
        farthest: bound.then_some(size * (1.0 + stretch)),
        round: bound.then(|| round(size, pull)),
    }
}

pub fn matter(body: &Body) -> Matter {
    let spread = body.mass * body.radius * body.radius;
    Matter {
        mass: body.mass,
        radius: body.radius,
        inertia: body.spin.inertia * spread,
        drag: body.tide.map_or(0.0, |t| {
            let r = body.radius;
            3.0 * t.gives * t.late * G * r * r * r * r * r
        }),
    }
}

/// Which way a body's axes are at the start, and how it turns.
pub fn turning(spin: &Spin) -> (DQuat, DVec3) {
    let axis = about(DVec3::Y, spin.towards.to_radians()) * about(DVec3::X, spin.lean.to_radians());
    let turn = axis * about(DVec3::Y, spin.start.rem_euclid(1.0) * TAU);
    let pace = if spin.day == 0.0 { 0.0 } else { TAU / spin.day };
    (turn.normalize(), axis * DVec3::Y * pace)
}

/// Where everything is when a run starts. Something that goes round another
/// goes round the middle of that one and all that is closer in, so each pair
/// starts on exactly the orbit that was written.
pub fn begin(system: &System) -> Result<Front, String> {
    let n = system.bodies.len();
    let mut at = vec![DVec3::ZERO; n];
    let mut speed = vec![DVec3::ZERO; n];
    // What lies together is added up before it is put far out, where adding
    // would round it.
    let mut base = vec![DVec3::ZERO; n];
    for (k, body) in system.bodies.iter().enumerate() {
        if let Start::Placed { at: here, velocity } = &body.start {
            family(system, k, 0, &mut at, &mut speed)?;
            // Laid out round its own middle of mass: the body itself goes
            // where it was put.
            let (by, faster) = (at[k], DVec3::from_array(*velocity) - speed[k]);
            for m in members(system, k)? {
                at[m] -= by;
                speed[m] += faster;
                base[m] = DVec3::from_array(*here);
            }
        }
    }
    let mut shift = DVec3::ZERO;
    if system.centered && n > 0 {
        let mass: f64 = system.bodies.iter().map(|b| b.mass).sum();
        let middle = |v: &dyn Fn(usize) -> DVec3| -> DVec3 {
            (0..n).map(|k| v(k) * system.bodies[k].mass).sum::<DVec3>() / mass
        };
        shift = -middle(&|k| base[k] + at[k]);
        let drift = middle(&|k| speed[k]);
        speed.iter_mut().for_each(|v| *v -= drift);
    }
    let turns: Vec<_> = system.bodies.iter().map(|b| turning(&b.spin)).collect();
    let mut extra = vec![0.0; n * EXTRA];
    for (k, (_, spin)) in turns.iter().enumerate() {
        extra[k * EXTRA..k * EXTRA + 3].copy_from_slice(&spin.to_array());
    }
    let places = (0..n)
        .map(|k| {
            Place::from_metres(base[k])
                .and_then(|p| p.offset(at[k])?.offset(shift))
                .ok_or_else(|| format!("{} is too far out to say where", system.bodies[k].name))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Front {
        at: 0,
        places,
        speed: speed.iter().flat_map(|v| v.to_array()).collect(),
        slip: vec![0.0; n * PLACE],
        extra,
        turns: turns.iter().map(|(t, _)| *t).collect(),
        next: None,
        last: None,
    })
}

fn rounders<'a>(system: &'a System, id: &'a str) -> impl Iterator<Item = (usize, &'a Orbit)> {
    (system.bodies.iter().enumerate()).filter_map(move |(k, b)| match &b.start {
        Start::Orbit(orbit) if orbit.around == id => Some((k, orbit)),
        _ => None,
    })
}

/// A body and all that goes round it, near and far.
pub fn members(system: &System, top: usize) -> Result<Vec<usize>, String> {
    let mut all = vec![top];
    let mut next = 0;
    while next < all.len() {
        let id = &system.bodies[all[next]].id;
        all.extend(rounders(system, id).map(|(k, _)| k));
        next += 1;
        if all.len() > system.bodies.len() {
            return Err("something goes round itself".into());
        }
    }
    Ok(all)
}

/// Lays out a body and its rounders with their middle of mass at rest at the
/// origin. Gives their mass.
fn family(
    system: &System,
    top: usize,
    deep: usize,
    at: &mut [DVec3],
    speed: &mut [DVec3],
) -> Result<f64, String> {
    if deep > DEEPEST {
        return Err(format!("{} goes round itself", system.bodies[top].name));
    }
    (at[top], speed[top]) = (DVec3::ZERO, DVec3::ZERO);
    let mut inner = vec![top];
    let mut mass = system.bodies[top].mass;
    let mut round: Vec<(usize, &Orbit)> = rounders(system, &system.bodies[top].id).collect();
    round.sort_by(|a, b| a.1.size.total_cmp(&b.1.size).then(a.0.cmp(&b.0)));
    for (k, orbit) in round {
        let theirs = family(system, k, deep + 1, at, speed)?;
        let (way, going) = state(orbit, G * (mass + theirs));
        let outer = members(system, k)?;
        let all = mass + theirs;
        for m in &outer {
            at[*m] += way * (mass / all);
            speed[*m] += going * (mass / all);
        }
        for m in &inner {
            at[*m] -= way * (theirs / all);
            speed[*m] -= going * (theirs / all);
        }
        inner.extend(outer);
        mass = all;
    }
    Ok(mass)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_orbit_written_down_is_read_back() {
        let pull = 4.0e7;
        for (stretch, tilt) in [(0.0, 0.0), (0.3, 25.0), (0.95, 170.0)] {
            for along in [0.0, 0.2, 0.5, 0.93] {
                let orbit = Orbit {
                    size: 9000.0,
                    stretch,
                    tilt,
                    node: 40.0,
                    nearest: 77.0,
                    along,
                    ..Orbit::default()
                };
                let (way, speed) = state(&orbit, pull);
                let got = shape(way, speed, pull);
                assert!((got.size / 9000.0 - 1.0).abs() < 1e-12, "{got:?}");
                assert!((got.stretch - stretch).abs() < 1e-12, "{got:?}");
                assert!((got.tilt - tilt).abs() < 1e-6, "{got:?}");
                let near = 9000.0 * (1.0 - stretch);
                assert!((got.nearest / near - 1.0).abs() < 1e-11, "{got:?}");
            }
        }
    }

    #[test]
    fn the_angle_is_found_on_the_longest_orbits_too() {
        for stretch in [0.0, 0.5, 0.99, 0.999_999] {
            for k in 0..500 {
                let mean = f64::from(k) / 500.0 * TAU;
                let e = eccentric(mean, stretch);
                let back = e - stretch * libm::sin(e);
                assert!((back - mean).abs() < 1e-14 * TAU, "{stretch} {mean}: {e}");
            }
        }
    }

    #[test]
    fn a_moon_and_its_planet_each_start_on_the_orbit_that_was_written() {
        let orbit = |around: &str, size| {
            Start::Orbit(Orbit {
                around: around.into(),
                size,
                stretch: 0.1,
                ..Orbit::default()
            })
        };
        let body = |id: &str, mass, start| Body {
            id: id.into(),
            mass,
            start,
            ..Body::default()
        };
        let system = System {
            bodies: vec![
                body("moon", 2.0e16, orbit("planet", 11_000.0)),
                body("star", 3.0e19, Start::default()),
                body("planet", 6.0e17, orbit("star", 400_000.0)),
            ],
            ..System::default()
        };
        let front = begin(&system).unwrap();
        let way = |a: usize, b: usize| front.places[a].from(&front.places[b], f64::MAX).unwrap();
        let moon = shape(
            way(0, 2),
            front.speed_of(0) - front.speed_of(2),
            G * (2.0e16 + 6.0e17),
        );
        assert!((moon.size / 11_000.0 - 1.0).abs() < 1e-10, "{moon:?}");
        // The planet with its moon goes round the star, and not it alone.
        let (m, p) = (2.0e16, 6.0e17);
        let middle = (way(0, 1) * m + way(2, 1) * p) / (m + p);
        let going = (front.speed_of(0) * m + front.speed_of(2) * p) / (m + p) - front.speed_of(1);
        let both = shape(middle, going, G * (3.0e19 + m + p));
        assert!((both.size / 400_000.0 - 1.0).abs() < 1e-10, "{both:?}");
        assert!((both.stretch - 0.1).abs() < 1e-10, "{both:?}");
        let drift: DVec3 = (0..3)
            .map(|k| front.speed_of(k) * system.bodies[k].mass)
            .sum();
        assert!(drift.length() < 1e-9 * p * front.speed_of(2).length());
    }
}

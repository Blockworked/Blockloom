#![allow(dead_code)]
//! What the tests of a system share.

use blockloom_celestial::doc::*;
use blockloom_celestial::motion::{Answer, Epoch};
use blockloom_celestial::time::{self, RATE};
use blockloom_celestial::{Run, System};
use glam::DVec3;
use std::sync::Arc;

/// Metres to one of the units that references are written in, so that the
/// last digits of a place are far under what is compared.
pub const UNIT: f64 = 4096.0;

/// A point with mass `m` in units in which gravity's constant is 1.
pub fn point(id: &str, m: f64, at: [f64; 3], velocity: [f64; 3]) -> Body {
    Body {
        id: id.into(),
        name: id.into(),
        mass: m * UNIT * UNIT * UNIT / G,
        radius: 1e-6 * UNIT,
        start: Start::Placed {
            at: at.map(|v| v * UNIT),
            velocity: velocity.map(|v| v * UNIT),
        },
        ..Body::default()
    }
}

pub fn system(bodies: Vec<Body>) -> System {
    System {
        bodies,
        centered: false,
        ..System::default()
    }
}

pub fn run(system: System) -> Run {
    Run::new(Arc::new(system), Vec::new()).unwrap()
}

pub const PLENTY: u64 = u64::MAX / 4;

pub fn go(run: &mut Run, seconds: f64) {
    let steps = time::step(seconds).unwrap();
    let went = run.go(steps, PLENTY);
    assert_eq!(went.steps, steps, "{:?}", run.halted());
}

pub fn at(run: &Run, body: &str) -> DVec3 {
    match run.sample(body, run.epoch()) {
        Answer::Known(s) => s.at.from(&Default::default(), f64::MAX).unwrap() / UNIT,
        other => panic!("{other:?}"),
    }
}

pub fn speed(run: &Run, body: &str) -> DVec3 {
    match run.sample(body, run.epoch()) {
        Answer::Known(s) => s.velocity / UNIT,
        other => panic!("{other:?}"),
    }
}

pub fn epoch(seconds: f64) -> Epoch {
    Epoch::new((seconds * f64::from(RATE)).round() as i64, RATE)
}

/// Two bodies on an orbit of size 1 that takes 2π, one of them all but
/// without mass.
pub fn pair(stretch: f64) -> System {
    let far = 1.0 - stretch;
    let pace = ((1.0 + stretch) / (1.0 - stretch)).sqrt();
    let light = 1e-20;
    system(vec![
        point("sun", 1.0, [0.0; 3], [0.0; 3]),
        point("one", light, [0.0, 0.0, -far], [-pace, 0.0, 0.0]),
    ])
}

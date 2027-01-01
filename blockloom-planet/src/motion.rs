//! Where planets are and how they move: the boundary to whatever decides it.
//!
//! Nothing here works out an orbit from forces. A [`Mover`] answers for a
//! body at a time, and [`Sky::accept`] takes one answer for every body at
//! one time or none at all. What is drawn and what is stood on both read the
//! last one taken, so two players never see two skies.
//!
//! [`Turning`] is the mover that comes with the engine: bodies that turn and
//! go round as written down. A solver would be another.

use crate::place::{Frame, Place};
use glam::{DQuat, DVec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Raised when a field here changes what it means.
pub const CONTRACT: u32 = 1;

/// A time, counted in whole steps.
///
/// Steps of one clock can be told apart for good. Seconds as a double could
/// not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Epoch {
    pub step: i64,
    /// Steps to a second.
    pub rate: u32,
}

impl Epoch {
    pub fn new(step: i64, rate: u32) -> Self {
        Self { step, rate }
    }

    /// Whole seconds first, so a long run keeps its fractions.
    pub fn seconds(&self) -> f64 {
        let rate = i64::from(self.rate.max(1));
        self.step.div_euclid(rate) as f64 + self.step.rem_euclid(rate) as f64 / rate as f64
    }

    /// Where in a cycle of `period` seconds this is, from 0 up to 1.
    pub fn phase(&self, period: f64) -> f64 {
        let rate = i64::from(self.rate.max(1));
        // The whole seconds are reduced before the rest is added.
        let whole = (self.step.div_euclid(rate) as f64).rem_euclid(period);
        ((whole + self.step.rem_euclid(rate) as f64 / rate as f64) / period).rem_euclid(1.0)
    }
}

/// What a mover says of one body at one time. Metres, seconds and radians,
/// in the system's axes: right-handed, the same for every body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub body: String,
    pub epoch: Epoch,
    /// Goes up when the mover starts over or its own recipe is edited.
    pub generation: u64,
    pub at: Place,
    /// Takes the body's axes to the system's.
    pub turn: DQuat,
    /// Of the body's middle.
    pub velocity: DVec3,
    /// Radians a second about the system's axes.
    pub spin: DVec3,
}

impl Sample {
    /// How fast the spot `local`, in the body's axes, goes through the
    /// system.
    pub fn velocity_of(&self, local: DVec3) -> DVec3 {
        self.velocity + self.spin.cross(self.turn * local)
    }

    fn sound(&self) -> Result<(), Refused> {
        let bad = |why| {
            Err(Refused::Broken {
                body: self.body.clone(),
                why,
            })
        };
        if !self.velocity.is_finite() || !self.spin.is_finite() {
            return bad("its speed is no number");
        }
        if !self.turn.is_finite() || (self.turn.length() - 1.0).abs() > 1e-6 {
            return bad("its turn is no rotation");
        }
        if self.epoch.rate == 0 {
            return bad("its clock has no rate");
        }
        Ok(())
    }
}

/// What a mover answers when it is asked.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Known(Box<Sample>),
    /// It knows the body, but not at this time.
    OutOfRange {
        from: Epoch,
        to: Epoch,
    },
    /// It can't say, and this is why. Never the same as standing still.
    Unknown(String),
}

/// Whatever decides where bodies are.
pub trait Mover {
    /// The same for as long as its answers go together.
    fn generation(&self) -> u64;
    fn bodies(&self) -> Vec<String>;
    /// The same question always gets the same answer within a generation.
    fn sample(&self, body: &str, epoch: Epoch) -> Answer;
}

#[derive(Debug, Clone, PartialEq)]
pub enum Refused {
    /// Older than what was taken, or the same time again with other values.
    Stale {
        body: String,
    },
    /// Not all from the time that was asked for.
    Mixed {
        body: String,
    },
    /// Made by a mover that has started over since.
    Generation {
        body: String,
    },
    Missing {
        body: String,
        why: String,
    },
    Broken {
        body: String,
        why: &'static str,
    },
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Stale { body } => write!(f, "{body} came late: keep the newer one"),
            Self::Mixed { body } => write!(f, "{body} is from another time: ask for one time"),
            Self::Generation { body } => {
                write!(f, "{body} is from before its mover started over: ask again")
            }
            Self::Missing { body, why } => write!(f, "nobody knows where {body} is: {why}"),
            Self::Broken { body, why } => write!(f, "{body} can't be right: {why}"),
        }
    }
}

/// One time's samples on their way from one world to another.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Samples {
    pub generation: u64,
    pub epoch: Epoch,
    pub bodies: Vec<Sample>,
}

/// Every body at one time, as the world took it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Sky {
    epoch: Option<Epoch>,
    generation: u64,
    bodies: BTreeMap<String, Sample>,
    /// Goes up with each one taken.
    revision: u64,
    /// Why the last one wasn't, until one is.
    trouble: String,
}

impl Sky {
    pub fn epoch(&self) -> Option<Epoch> {
        self.epoch
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Why nobody knows where the bodies are now, or empty.
    pub fn trouble(&self) -> &str {
        &self.trouble
    }

    /// The body as last taken. None while that is not now.
    pub fn body(&self, id: &str) -> Option<&Sample> {
        self.trouble.is_empty().then(|| self.bodies.get(id))?
    }

    /// The body as last taken, current or not, to draw something old with.
    pub fn last(&self, id: &str) -> Option<&Sample> {
        self.bodies.get(id)
    }

    /// Asks `mover` for all its bodies at `epoch` and takes them together.
    /// When one can't be had, none is taken and the sky is out of date.
    pub fn accept(&mut self, mover: &dyn Mover, epoch: Epoch) -> Result<(), Refused> {
        let all = mover.bodies().into_iter().map(|body| {
            let missing = |why| Refused::Missing {
                body: body.clone(),
                why,
            };
            match mover.sample(&body, epoch) {
                Answer::Known(sample) => Ok(*sample),
                Answer::OutOfRange { .. } => Err(missing("it isn't known for this time".into())),
                Answer::Unknown(why) => Err(missing(why)),
            }
        });
        let all = all.collect::<Result<Vec<_>, _>>();
        let taken = all.and_then(|all| self.take(mover.generation(), epoch, all));
        self.trouble = match &taken {
            Ok(()) => String::new(),
            Err(why) => why.to_string(),
        };
        taken
    }

    /// Every body as last taken, to send to whoever follows.
    pub fn samples(&self) -> Option<Samples> {
        Some(Samples {
            generation: self.generation,
            epoch: self.epoch?,
            bodies: self.bodies.values().cloned().collect(),
        })
    }

    /// Nobody knows where the bodies are any more, and why.
    pub fn lose(&mut self, why: String) {
        self.trouble = why;
    }

    /// Takes samples that came some other way, such as from a server, by the
    /// same rules as from a mover. Ones that are refused change nothing.
    pub fn receive(&mut self, all: Samples) -> Result<(), Refused> {
        let taken = self.take(all.generation, all.epoch, all.bodies);
        if taken.is_ok() {
            self.trouble.clear();
        }
        taken
    }

    fn take(&mut self, generation: u64, epoch: Epoch, all: Vec<Sample>) -> Result<(), Refused> {
        let over = generation > self.generation;
        let mut next = BTreeMap::new();
        for sample in all {
            let body = || sample.body.clone();
            sample.sound()?;
            if sample.epoch != epoch {
                return Err(Refused::Mixed { body: body() });
            }
            if sample.generation != generation || generation < self.generation {
                return Err(Refused::Generation { body: body() });
            }
            if !over && let Some(last) = self.epoch {
                let (a, b) = (epoch, last);
                let order = (i128::from(a.step) * i128::from(b.rate))
                    .cmp(&(i128::from(b.step) * i128::from(a.rate)));
                let again = self.bodies.get(&sample.body) == Some(&sample);
                if order.is_lt() || order.is_eq() && !again {
                    return Err(Refused::Stale { body: body() });
                }
            }
            next.insert(sample.body.clone(), sample);
        }
        self.bodies = next;
        self.epoch = Some(epoch);
        self.generation = generation;
        self.revision += 1;
        Ok(())
    }

    /// Where `body` is in the axes of `ground`, whose own middle is at its
    /// origin. None when they are more than `reach` metres apart.
    pub fn seen_from(&self, ground: &str, body: &str, reach: f64) -> Option<Frame> {
        let (here, there) = (self.body(ground)?, self.body(body)?);
        let back = here.turn.inverse();
        Some(Frame {
            at: back * there.at.from(&here.at, reach)?,
            turn: back * there.turn,
        })
    }
}

/// How a planet turns and goes round, as its author wrote it down.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Motion {
    /// Seconds to one turn. 0 stands still and leaves the sun to the scene.
    pub day: f64,
    /// How far its axis leans over, degrees.
    pub lean: f64,
    /// Where in its first day it starts, 0 to 1. Noon at longitude 0 is 0.
    pub start: f64,
    /// The body it goes round, by id. Empty for the star.
    pub around: String,
    /// Seconds to go round that once. 0 stays put.
    pub year: f64,
    /// Metres from it.
    pub distance: f64,
    /// Where on its way round it starts, 0 to 1.
    pub along: f64,
    /// How far its way round leans over, degrees.
    pub slant: f64,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            day: 0.0,
            lean: 12.0,
            start: 0.0,
            around: String::new(),
            year: 0.0,
            distance: 1.5e11,
            along: 0.0,
            slant: 0.0,
        }
    }
}

/// Bodies that turn and go round a star at the system's middle, or round
/// each other, as written down. Made up on purpose: no forces, no pull between them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Turning {
    pub generation: u64,
    pub bodies: BTreeMap<String, Motion>,
}

/// Longest chain of bodies that go round one another.
const DEEPEST: usize = 8;

impl Turning {
    /// Where a body's middle is and how fast it goes, and how far round it
    /// is, which its day is counted against.
    fn place(&self, body: &str, epoch: Epoch, deep: usize) -> Result<(Place, DVec3, f64), String> {
        let Some(motion) = self.bodies.get(body) else {
            return Err(format!("{body} isn't one of this mover's"));
        };
        if deep > DEEPEST {
            return Err("it goes round itself".into());
        }
        let (middle, drift) = if motion.around.is_empty() {
            (Place::ZERO, DVec3::ZERO)
        } else {
            let (at, drift, _) = self.place(&motion.around, epoch, deep + 1)?;
            (at, drift)
        };
        let (phase, pace) = round(motion.year, epoch);
        let along = phase + motion.along.rem_euclid(1.0) * FULL;
        let (sin, cos) = (libm::sin(along), libm::cos(along));
        let plane = about(DVec3::Z, motion.slant.to_radians());
        // What it goes round is towards +Z from where a year starts.
        let out = plane * DVec3::new(-sin, 0.0, -cos) * motion.distance;
        let at = middle.offset(out).ok_or("it is too far out to say")?;
        let speed = plane * DVec3::new(-cos, 0.0, sin) * (motion.distance * pace);
        Ok((at, drift + speed, along))
    }
}

const FULL: f64 = std::f64::consts::TAU;

/// How far round something is that takes `period` seconds, and how fast it
/// goes, in radians. 0 seconds stands still.
fn round(period: f64, epoch: Epoch) -> (f64, f64) {
    if period > 0.0 {
        (epoch.phase(period) * FULL, FULL / period)
    } else {
        (0.0, 0.0)
    }
}

impl Mover for Turning {
    fn generation(&self) -> u64 {
        self.generation
    }

    fn bodies(&self) -> Vec<String> {
        self.bodies.keys().cloned().collect()
    }

    fn sample(&self, body: &str, epoch: Epoch) -> Answer {
        let Some(motion) = self.bodies.get(body) else {
            return Answer::Unknown("it isn't one of this mover's".into());
        };
        let (at, velocity, along) = match self.place(body, epoch, 0) {
            Ok(place) => place,
            Err(why) => return Answer::Unknown(why),
        };
        let pace = round(motion.year, epoch).1;
        let axis = about(DVec3::X, motion.lean.to_radians());
        let (turned, spin) = round(motion.day, epoch);
        // A day is one turn against what it goes round, so the year is taken
        // along. With no day of its own it always shows that the same side.
        let turned = turned + motion.start.rem_euclid(1.0) * FULL + along;
        let pole = axis * DVec3::Y;
        Answer::Known(Box::new(Sample {
            body: body.to_string(),
            epoch,
            generation: self.generation,
            at,
            turn: (axis * about(DVec3::Y, turned)).normalize(),
            velocity,
            spin: pole * (spin + pace),
        }))
    }
}

fn about(axis: DVec3, angle: f64) -> DQuat {
    let (s, c) = (libm::sin(angle * 0.5), libm::cos(angle * 0.5));
    DQuat::from_xyzw(axis.x * s, axis.y * s, axis.z * s, c)
}

/// Which way the star at the system's middle is from a body, in the body's
/// axes.
pub fn star_from(sample: &Sample) -> Option<DVec3> {
    let way = Place::ZERO.from(&sample.at, f64::MAX)?;
    let length = way.length();
    (length > 0.0).then(|| sample.turn.inverse() * (way / length))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> Turning {
        let near = Motion {
            day: 240.0,
            year: 7200.0,
            ..Motion::default()
        };
        let far = Motion {
            day: 97.0,
            year: 31_000.0,
            distance: 1.50004e11,
            lean: 40.0,
            ..Motion::default()
        };
        Turning {
            generation: 1,
            bodies: [("a".into(), near), ("b".into(), far)].into(),
        }
    }

    fn sample(mover: &Turning, body: &str, step: i64) -> Sample {
        match mover.sample(body, Epoch::new(step, 60)) {
            Answer::Known(s) => *s,
            other => panic!("{other:?}"),
        }
    }

    /// As the relativity plugin's `body sample of` writes one.
    #[test]
    fn a_sample_with_more_in_it_is_read_for_what_is_known_here() {
        let told = r#"{"contract": 1, "body": "plugin/ship", "actor": "ship",
            "epoch": {"step": 61, "rate": 60}, "generation": 3,
            "frame": {"id": "plugin/map", "origin": [0, 0, 0], "slices": "inertial"},
            "map": {"time": 1.5, "pace": 2.0}, "gravity_owner": "none", "trouble": "",
            "at": {"sector": ["-1", "0", "9007199254740993"], "rest": [964.0, 3.0, 0.5]},
            "turn": [0.0, 0.0, 0.0, 1.0], "velocity": [25.0, 0.0, 0.0],
            "spin": [0.0, 0.0, 0.0], "own_time": 1.2}"#;
        let sample: Sample = serde_json::from_str(told).unwrap();
        let mut sky = Sky::default();
        let samples = Samples {
            generation: 3,
            epoch: Epoch::new(61, 60),
            bodies: vec![sample.clone()],
        };
        sky.receive(samples).unwrap();
        assert_eq!(sky.body("plugin/ship"), Some(&sample));
        let again = serde_json::to_value(&sample).unwrap();
        assert_eq!(again["at"]["sector"][2], "9007199254740993");
    }

    #[test]
    fn a_moon_stays_with_its_planet_and_shows_it_one_side() {
        let mut sky = pair();
        sky.bodies.insert(
            "moon".into(),
            Motion {
                around: "a".into(),
                year: 500.0,
                distance: 3.0e5,
                slant: 20.0,
                lean: 0.0,
                ..Motion::default()
            },
        );
        let mut first: Option<DVec3> = None;
        for step in (0..120_000).step_by(3571) {
            let epoch = Epoch::new(step, 60);
            let get = |body: &str| match sky.sample(body, epoch) {
                Answer::Known(s) => *s,
                other => panic!("{other:?}"),
            };
            let (moon, planet) = (get("moon"), get("a"));
            let way = planet.at.from(&moon.at, f64::MAX).unwrap();
            assert!((way.length() - 3.0e5).abs() < 1e-3);
            // Its slant aside, its own axes see the planet in one place.
            let seen = moon.turn.inverse() * way / 3.0e5;
            let first = *first.get_or_insert(seen);
            assert!(seen.angle_between(first) < 0.75, "{seen}");
            // How fast it goes is how its place changes.
            let later = Epoch::new(step + 1, 60);
            let Answer::Known(next) = sky.sample("moon", later) else {
                panic!()
            };
            let moved = next.at.from(&moon.at, f64::MAX).unwrap() * 60.0;
            assert!((moved - moon.velocity).length() < moon.velocity.length() * 1e-3 + 50.0);
        }
        // Two that go round each other are nowhere.
        sky.bodies.get_mut("a").unwrap().around = "moon".into();
        let answer = sky.sample("moon", Epoch::new(0, 60));
        assert!(matches!(answer, Answer::Unknown(_)), "{answer:?}");
    }

    #[test]
    fn speeds_are_how_places_change() {
        let mover = pair();
        let e = 1.0 / 60.0;
        for body in ["a", "b"] {
            for step in [0, 999, 123_456, 9_999_999] {
                let (was, now, next) = (
                    sample(&mover, body, step - 1),
                    sample(&mover, body, step),
                    sample(&mover, body, step + 1),
                );
                let local = DVec3::new(300.0, 1900.0, -700.0);
                // Places first, the turning after: the sum would round away.
                let moved = next.at.from(&was.at, 1e12).unwrap() / (2.0 * e);
                let swung = (next.turn * local - was.turn * local) / (2.0 * e);
                assert!((moved - now.velocity).length() / now.velocity.length() < 1e-6);
                let whole = now.velocity_of(local) - now.velocity;
                assert!((swung - whole).length() < 0.02, "{swung} {whole}");
            }
        }
    }

    #[test]
    fn noon_comes_round_once_a_day_at_longitude_nought() {
        let mut mover = pair();
        mover.bodies.get_mut("a").unwrap().lean = 0.0;
        for day in 0..5 {
            let noon = star_from(&sample(&mover, "a", day * 240 * 60)).unwrap();
            assert!((noon - DVec3::Z).length() < 1e-6, "{noon}");
            let midnight = star_from(&sample(&mover, "a", (day * 240 + 120) * 60)).unwrap();
            assert!(midnight.z < -0.999);
        }
    }

    #[test]
    fn two_who_look_read_one_sky() {
        let mover = pair();
        let mut sky = Sky::default();
        sky.accept(&mover, Epoch::new(777, 60)).unwrap();
        // One stands on a, one on b: what each works out is the other's.
        let out = sky.seen_from("a", "b", 1e10).unwrap();
        let back = sky.seen_from("b", "a", 1e10).unwrap();
        let there = out.point(back.at);
        assert!(there.length() < 1e-4, "{there}");
        assert_eq!(sky.seen_from("a", "b", 1e3), None);
    }

    #[test]
    fn late_mixed_broken_and_missing_samples_leave_the_sky_as_it_was() {
        let mut mover = pair();
        let mut sky = Sky::default();
        sky.accept(&mover, Epoch::new(100, 60)).unwrap();
        let (was, revision) = (sky.last("a").cloned(), sky.revision());
        let late = sky.accept(&mover, Epoch::new(99, 60)).unwrap_err();
        assert!(matches!(late, Refused::Stale { .. }));
        // It can still be drawn, but nobody may stand on it.
        assert_eq!(sky.last("a").cloned(), was);
        assert_eq!(sky.body("a"), None);
        assert!(!sky.trouble().is_empty());
        // The very same answer again is fine.
        sky.accept(&mover, Epoch::new(100, 60)).unwrap();
        assert_eq!(sky.revision(), revision + 1);

        let mut all = vec![sample(&mover, "a", 200), sample(&mover, "b", 201)];
        let at = Epoch::new(200, 60);
        assert!(matches!(
            sky.take(1, at, all.clone()),
            Err(Refused::Mixed { .. })
        ));
        all[1] = sample(&mover, "b", 200);
        all[1].velocity.x = f64::NAN;
        assert!(matches!(
            sky.take(1, at, all.clone()),
            Err(Refused::Broken { .. })
        ));
        all[1] = sample(&mover, "b", 200);
        all[1].turn = DQuat::from_xyzw(0.0, 0.0, 0.0, 2.0);
        assert!(matches!(sky.take(1, at, all), Err(Refused::Broken { .. })));

        // Started over: time may begin again, and what the old one sends
        // afterwards is turned down.
        mover.generation = 2;
        sky.accept(&mover, Epoch::new(0, 60)).unwrap();
        mover.generation = 1;
        let old = sky.accept(&mover, Epoch::new(500, 60)).unwrap_err();
        assert!(matches!(old, Refused::Generation { .. }));

        struct Gone;
        impl Mover for Gone {
            fn generation(&self) -> u64 {
                3
            }
            fn bodies(&self) -> Vec<String> {
                vec!["a".into()]
            }
            fn sample(&self, _: &str, _: Epoch) -> Answer {
                Answer::Unknown("its server is away".into())
            }
        }
        let gone = sky.accept(&Gone, Epoch::new(1, 60)).unwrap_err();
        assert!(gone.to_string().contains("its server is away"));
        assert_eq!(sky.body("a"), None);
    }

    #[test]
    fn a_time_keeps_its_steps_however_long_it_runs() {
        let long = Epoch::new(i64::MAX / 2 - 7, 60);
        let next = Epoch::new(i64::MAX / 2 - 6, 60);
        assert_ne!(long, next);
        let day = Epoch::new(60 * 240 * 1_000_000_007 + 1, 60);
        assert!((day.phase(240.0) - 1.0 / (60.0 * 240.0)).abs() < 1e-9);
    }
}

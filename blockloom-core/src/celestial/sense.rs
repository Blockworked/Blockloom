//! A star system as a world shows it at one moment: what its picture, its
//! gravity and its blocks all read. The world with the authority makes it
//! from its run, and a world that follows one from what it was sent, so both
//! work the same numbers out from it.

use super::kernel::climate::{State, warm_at};
use super::kernel::glam::{DQuat, DVec3};
use super::kernel::light::{self, Spot, Still};
use super::kernel::place::{Frame, Place};
use super::kernel::star::Shine;
use crate::planet::kernel::motion::{Epoch, Sample};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// What there is to know of a body but for where it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct About {
    pub id: String,
    pub name: String,
    pub mass: f64,
    pub radius: f64,
    pub color: [f32; 3],
    /// Power, radius and heat, when it is a star.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shine: Option<[f64; 3]>,
    /// Degrees Celsius of its bands, south to north.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warm: Vec<f64>,
}

/// How a system goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Pace {
    /// Seconds of it in one of play, as asked for and as it got to lately.
    pub speed: u32,
    pub reached: f64,
    pub paused: bool,
    /// Why it stands still by itself, or empty.
    pub stopped: String,
    /// The last thing that happened, and how many did.
    pub news: String,
    pub happened: u64,
    /// The last beat that is settled.
    pub beat: i64,
}

/// What the world with the authority tells the others beside where bodies
/// are. It goes with the samples of the same generation and of no other.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Heard {
    pub generation: u64,
    pub pace: Pace,
    pub bodies: Vec<About>,
}

/// One body now.
#[derive(Debug, Clone)]
pub struct Body {
    pub about: About,
    pub sample: Sample,
}

/// The whole system now.
#[derive(Debug, Clone, Default)]
pub struct Now {
    pub epoch: Option<Epoch>,
    pub generation: u64,
    pub pace: Pace,
    pub bodies: Vec<Body>,
    /// The same bodies in the same order, as light wants them.
    still: Still,
}

impl Now {
    /// Puts what was told together with where bodies are. None when they
    /// aren't from one generation, which would be half of each.
    pub fn of(heard: &Heard, generation: u64, samples: &[Sample]) -> Option<Self> {
        if heard.generation != generation {
            return None;
        }
        let bodies = (heard.bodies.iter())
            .map(|about| {
                let sample = samples.iter().find(|s| s.body == about.id)?;
                Some(Body {
                    about: about.clone(),
                    sample: sample.clone(),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            epoch: bodies.first().map(|b| b.sample.epoch),
            generation,
            pace: heard.pace.clone(),
            still: Still(bodies.iter().map(spot).collect()),
            bodies,
        })
    }

    pub fn index(&self, body: &str) -> Option<usize> {
        self.bodies.iter().position(|b| b.about.id == body)
    }

    /// By id, or by name as blocks spell it.
    pub fn named(&self, name: &str) -> Option<&Body> {
        let same = |b: &&Body| b.about.name.eq_ignore_ascii_case(name.trim());
        (self.bodies.iter())
            .find(|b| b.about.id == name)
            .or_else(|| self.bodies.iter().find(same))
    }

    /// Watts a square metre at a place, as it is and with nothing before the
    /// stars. `up` for level ground of `ground`.
    pub fn light(&self, here: &Place, up: Option<DVec3>, ground: Option<&str>) -> Option<[f64; 2]> {
        let ground = ground.and_then(|g| self.index(g));
        light::at_place(&self.still, here, up, ground, 0)
    }

    /// The star that gives most light at a place.
    pub fn brightest(&self, here: &Place) -> Option<(&Body, Shine, DVec3)> {
        (self.bodies.iter())
            .filter_map(|b| {
                let shine = shine(&b.about)?;
                let way = b.sample.at.from(here, f64::MAX)?;
                Some((b, shine, way))
            })
            .max_by(|a, b| {
                let light = |v: &(&Body, Shine, DVec3)| light::flux(v.1.power, v.2.length());
                light(a).total_cmp(&light(b))
            })
    }
}

pub fn shine(about: &About) -> Option<Shine> {
    about.shine.map(|[power, radius, heat]| Shine {
        power,
        radius,
        heat,
    })
}

fn spot(body: &Body) -> Spot {
    let shine = shine(&body.about);
    Spot {
        at: body.sample.at,
        turn: body.sample.turn,
        radius: shine.map_or(body.about.radius, |s| s.radius),
        shine,
    }
}

/// What blocks ask about.
#[derive(Debug, Clone, Default)]
pub struct SystemSense {
    /// None while no system moves the planets, or nobody knows where it is.
    pub now: Option<Arc<Now>>,
    pub trouble: String,
    /// The body the scene stands on, where it is in the scene, and its
    /// ground's radius.
    pub home: Option<(String, Frame)>,
}

type Point = [f32; 3];

/// So many radii over the ground there is no level ground to speak of.
const LEVEL: f64 = 0.05;

impl SystemSense {
    /// A point of the scene in the system.
    pub fn place(&self, at: Point) -> Option<(Place, DVec3)> {
        let (now, (home, frame)) = (self.now.as_ref()?, self.home.as_ref()?);
        let sample = &now.bodies[now.index(home)?].sample;
        let local = frame.local(at.map(f64::from).into());
        let place = sample.at.offset(sample.turn * local)?;
        Some((place, sample.turn * local.normalize_or_zero()))
    }

    /// Where a body is in the scene.
    pub fn seen(&self, body: &Body) -> Option<Frame> {
        let (now, (home, frame)) = (self.now.as_ref()?, self.home.as_ref()?);
        if body.about.id == *home {
            return Some(*frame);
        }
        let here = &now.bodies[now.index(home)?].sample;
        let back = here.turn.inverse();
        let at = back * body.sample.at.from(&here.at, f64::MAX)?;
        Some(Frame {
            at: frame.point(at),
            turn: frame.turn * (back * body.sample.turn),
        })
    }

    /// How fast a body goes past the scene, metres a second in its axes.
    pub fn speed(&self, body: &Body) -> Option<DVec3> {
        let (now, (home, frame)) = (self.now.as_ref()?, self.home.as_ref()?);
        let here = &now.bodies[now.index(home)?].sample;
        let way = body.sample.at.from(&here.at, f64::MAX)?;
        let past = body.sample.velocity - here.velocity - here.spin.cross(way);
        Some(frame.turn * (here.turn.inverse() * past))
    }

    /// Light where an actor is, as it is and with nothing before the stars:
    /// on level ground, or high over it on whatever faces the star, where
    /// its planet is one more thing that can stand before it.
    pub fn light(&self, at: Point) -> [f64; 2] {
        let found = || {
            let (place, up) = self.place(at)?;
            let (now, (home, frame)) = (self.now.as_ref()?, self.home.as_ref()?);
            let radius = now.bodies[now.index(home)?].about.radius;
            let high = frame.local(at.map(f64::from).into()).length() - radius;
            if high > (radius * LEVEL).max(50.0) {
                return now.light(&place, None, None);
            }
            now.light(&place, Some(up), Some(home))
        };
        found().unwrap_or_default()
    }

    /// Degrees Celsius where an actor is, when its planet has a climate.
    pub fn warmth(&self, at: Point) -> Option<f64> {
        let (now, (home, frame)) = (self.now.as_ref()?, self.home.as_ref()?);
        let about = &now.bodies[now.index(home)?].about;
        if about.warm.is_empty() {
            return None;
        }
        let way = frame.local(at.map(f64::from).into()).try_normalize()?;
        let state = State {
            warm: about.warm.clone(),
            ice: Vec::new(),
            books: Vec::new(),
        };
        let latitude = super::kernel::planet::sphere::lat_lon(way)[0];
        Some(warm_at(&state, latitude))
    }
}

/// Turns what a point of one body's scene is into the same of another's, at
/// one moment: for handing over whoever flies from one to the other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crossing {
    /// From the first scene's axes to the second's.
    pub turn: DQuat,
    from: Frame,
    to: Frame,
    /// Where the first body's middle is from the second's, how fast it goes
    /// past it, and how both turn, all in the system's axes.
    apart: DVec3,
    past: DVec3,
    turns: [DQuat; 2],
    spins: [DVec3; 2],
}

impl Crossing {
    /// Between two bodies of one sky. None when they are from two moments or
    /// too far apart to say.
    pub fn new(from: (&Sample, Frame), to: (&Sample, Frame)) -> Option<Self> {
        let ((a, from), (b, to)) = (from, to);
        if a.epoch != b.epoch || a.generation != b.generation {
            return None;
        }
        Some(Self {
            turn: (to.turn * b.turn.inverse() * a.turn * from.turn.inverse()).normalize(),
            from,
            to,
            apart: a.at.from(&b.at, f64::MAX)?,
            past: a.velocity - b.velocity,
            turns: [a.turn, b.turn],
            spins: [a.spin, b.spin],
        })
    }

    /// A point of the first scene in the second.
    pub fn point(&self, at: DVec3) -> DVec3 {
        let way = self.turns[0] * self.from.local(at);
        (self.to).point(self.turns[1].inverse() * (way + self.apart))
    }

    /// The speed of something there, which the first scene's ground turns
    /// under as the second's does.
    pub fn speed(&self, at: DVec3, speed: DVec3) -> DVec3 {
        let way = self.turns[0] * self.from.local(at);
        let through = self.turns[0] * (self.from.turn.inverse() * speed)
            + self.spins[0].cross(way)
            + self.past;
        let there = way + self.apart;
        self.to.turn * (self.turns[1].inverse() * (through - self.spins[1].cross(there)))
    }

    /// How fast it turns, from one turning ground to the other.
    pub fn spin(&self, spin: DVec3) -> DVec3 {
        let through = self.turns[0] * (self.from.turn.inverse() * spin) + self.spins[0];
        self.to.turn * (self.turns[1].inverse() * (through - self.spins[1]))
    }
}

/// What a loose thing in a scene feels beside the pull of the ground's own
/// body: the other bodies, less what they do to the ground itself, and the
/// turning of the ground under it. Metres a second squared, in the scene.
pub fn adrift(now: &Now, home: &str, frame: &Frame, at: DVec3, speed: DVec3) -> Option<DVec3> {
    let here = now.index(home)?;
    let sample = &now.bodies[here].sample;
    let way = sample.turn * frame.local(at);
    let through = sample.turn * (frame.turn.inverse() * speed);
    let mut sum = DVec3::ZERO;
    for (k, body) in now.bodies.iter().enumerate() {
        if k == here {
            continue;
        }
        let there = body.sample.at.from(&sample.at, f64::MAX)?;
        let gm = super::kernel::doc::G * body.about.mass;
        let pull = |way: DVec3| {
            // Inside a body less and less of it pulls.
            let far = way.length().max(body.about.radius);
            way * (gm / (far * far * far))
        };
        sum += pull(there - way) - pull(there);
    }
    let spin = sample.spin;
    sum -= spin.cross(spin.cross(way)) + spin.cross(through) * 2.0;
    Some(frame.turn * (sample.turn.inverse() * sum))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planet::kernel::motion::Epoch;

    fn sample(body: &str, at: DVec3, velocity: DVec3, spin: DVec3, turn: DQuat) -> Sample {
        Sample {
            body: body.into(),
            epoch: Epoch::new(7, 1200),
            generation: 3,
            at: Place::from_metres(at).unwrap(),
            turn,
            velocity,
            spin,
        }
    }

    #[test]
    fn crossing_over_and_back_changes_nothing() {
        let a = sample(
            "a",
            DVec3::new(3.4e5, 20.0, -7.0),
            DVec3::new(1.0, 2.0, -80.0),
            DVec3::new(0.001, 0.005, 0.0),
            DQuat::from_rotation_y(0.7) * DQuat::from_rotation_x(0.2),
        );
        let b = sample(
            "b",
            DVec3::new(3.45e5, 200.0, 9000.0),
            DVec3::new(-3.0, 0.1, -20.0),
            DVec3::new(0.0, -0.002, 0.003),
            DQuat::from_rotation_z(2.1),
        );
        let frames = [
            Frame {
                at: DVec3::new(0.0, -2057.0, 0.0),
                turn: DQuat::from_rotation_x(1.1),
            },
            Frame {
                at: DVec3::new(5.0, -626.0, 1.0),
                turn: DQuat::from_rotation_y(0.4),
            },
        ];
        let over = Crossing::new((&a, frames[0]), (&b, frames[1])).unwrap();
        let back = Crossing::new((&b, frames[1]), (&a, frames[0])).unwrap();
        let (at, speed, spin) = (
            DVec3::new(300.0, 4000.0, 20.0),
            DVec3::new(4.0, 120.0, -7.0),
            DVec3::new(0.1, 0.2, 0.3),
        );
        let (there, pace) = (over.point(at), over.speed(at, speed));
        assert!((back.point(there) - at).length() < 1e-8);
        assert!((back.speed(there, pace) - speed).length() < 1e-10);
        assert!((back.spin(over.spin(spin)) - spin).length() < 1e-12);
        // The same place and speed in the system, whichever scene says it.
        let whole = |s: &Sample, f: &Frame, at: DVec3, speed: DVec3| {
            let local = f.local(at);
            let place = s.at.offset(s.turn * local).unwrap();
            let pace = s.velocity_of(local) + s.turn * (f.turn.inverse() * speed);
            (place, pace)
        };
        let (p, v) = whole(&a, &frames[0], at, speed);
        let (q, w) = whole(&b, &frames[1], there, pace);
        assert!(p.from(&q, 1e9).unwrap().length() < 1e-7);
        assert!((v - w).length() < 1e-9);
        // Two moments are no crossing.
        let late = Sample {
            epoch: Epoch::new(8, 1200),
            ..b
        };
        assert!(Crossing::new((&a, frames[0]), (&late, frames[1])).is_none());
    }

    #[test]
    fn what_was_told_of_another_generation_is_not_mixed_in() {
        let heard = Heard {
            generation: 2,
            pace: Pace::default(),
            bodies: Vec::new(),
        };
        assert!(Now::of(&heard, 3, &[]).is_none());
        assert!(Now::of(&heard, 2, &[]).is_some());
    }
}

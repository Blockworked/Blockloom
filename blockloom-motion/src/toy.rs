//! A made-up world for tests: falls and swings worked out finely by the book
//! and not by the game. Good for the sums, no proof of anything played.

use crate::direct::{Body, Ground, Mix};
use crate::example::{Follows, Load, Role};
use crate::hold::Case;
use crate::search::Job;
use crate::{Quantity, Recipe, Run, Stage, landings};

pub const RATE: f64 = 60.0;
const G: f64 = 9.81;
/// About the hinge, and how far down it balances, for a kilogram.
const OWN: f64 = 0.2;
const ARM: f64 = 0.4;
const FAR: f64 = 0.7;

/// One go, let go from here.
#[derive(Clone)]
pub struct Go {
    pub start: f64,
    pub load: Option<Load>,
    pub steps: u32,
    pub speed: f64,
}

pub struct Toy {
    pub follows: Follows,
    pub goes: Vec<Go>,
    pub now: Recipe,
    /// How often it was asked to play one.
    pub played: usize,
    /// Something in its way that no setting says anything of: no farther
    /// down than this height or turn.
    pub stop: Option<f64>,
    /// What something that is held hits, and bounces off as its settings say.
    pub wall: Option<f64>,
}

impl Toy {
    pub fn of(job: &Job, truth: &[(Quantity, f64)]) -> Self {
        let mut now = job.now.clone();
        now.extend(truth.iter().copied());
        let goes = job.learn.iter().map(|c| Go {
            start: c.start,
            load: c.load,
            steps: c.last,
            speed: c.speed,
        });
        Self {
            follows: job.follows,
            goes: goes.collect(),
            now,
            played: 0,
            stop: None,
            wall: None,
        }
    }

    fn one(&self, recipe: &Recipe, go: &Go) -> Run {
        let get = |q: Quantity, or: f64| {
            let own = recipe.get(&q).or_else(|| self.now.get(&q));
            own.copied().unwrap_or(or)
        };
        let fine = 40;
        let dt = 1.0 / RATE / f64::from(fine);
        let mut run = Run::default();
        let (mut x, mut v) = (go.start, go.speed);
        let mut touches = vec![];
        run.values.push(x as f32);
        if self.follows == Follows::Turn {
            (x, v) = (x.to_radians(), v.to_radians());
        }
        for step in 1..=go.steps {
            for _ in 0..fine {
                match self.follows {
                    Follows::Height => {
                        let floor = self.stop.unwrap_or(0.0);
                        let a = -G * get(Quantity::Gravity, 1.0) - get(Quantity::Drag, 0.0) * v;
                        v += a * dt;
                        x += v * dt;
                        if x < floor && v < 0.0 {
                            x = floor;
                            v = -v * get(Quantity::Bounce, 0.0);
                            touches.extend([(step, true), (step, false)]);
                        }
                    }
                    Follows::Turn => {
                        let m = get(Quantity::Mass, 1.0);
                        let (w, far) = go.load.map_or((0.0, 0.0), |l| (l.mass, FAR));
                        let pull = get(Quantity::Stiffness, 0.0)
                            * (x - get(Quantity::Rest, 0.0).to_radians());
                        let a = -(pull
                            + get(Quantity::Damping, 0.0) * v
                            + (m * ARM + w * far) * G * x.sin())
                            / (m * OWN + w * far * far);
                        v += a * dt;
                        x += v * dt;
                        if let Some(stop) = self.stop.map(f64::to_radians)
                            && x < stop
                        {
                            (x, v) = (stop, -0.3 * v);
                        }
                    }
                    Follows::Slide => {
                        // A floor never pushes it the other way.
                        let hold = get(Quantity::Friction, 0.0) * G * dt;
                        v -= get(Quantity::Drag, 0.0) * v * dt;
                        v = if v.abs() <= hold {
                            0.0
                        } else {
                            v - hold * v.signum()
                        };
                        x += v * dt;
                    }
                    Follows::Spring => {
                        let m = get(Quantity::Mass, 1.0);
                        let w = go.load.map_or(0.0, |l| l.mass);
                        let pull = get(Quantity::Stiffness, 0.0) * (x - get(Quantity::Rest, 0.0));
                        v += (-(pull + get(Quantity::Damping, 0.0) * v) / (m + w) - G) * dt;
                        x += v * dt;
                    }
                }
                let plain = |v: f64| match self.follows {
                    Follows::Turn => v.to_radians(),
                    _ => v,
                };
                if let Some(wall) = self.wall.map(plain)
                    && x < wall
                    && v < 0.0
                {
                    (x, v) = (wall, -v * get(Quantity::Bounce, 0.0));
                    touches.extend([(step, true), (step, false)]);
                }
            }
            let out = match self.follows {
                Follows::Turn => x.to_degrees(),
                _ => x,
            };
            run.values.push(out as f32);
        }
        run.landings = landings(&touches, RATE);
        run
    }
}

impl Stage for Toy {
    fn play(&mut self, recipes: &[Recipe]) -> Result<Vec<Vec<Run>>, String> {
        self.played += recipes.len();
        let all = recipes.iter();
        Ok(all
            .map(|r| self.goes.iter().map(|go| self.one(r, go)).collect())
            .collect())
    }
}

/// What was seen of goes with these settings.
pub fn cases(toy: &Toy) -> Vec<Case> {
    let all = toy.goes.iter().enumerate();
    all.map(|(n, go)| {
        let run = toy.one(&Recipe::new(), go);
        let values = run.values.iter().enumerate();
        Case {
            trial: n.to_string(),
            name: format!("Trial {n}"),
            role: Role::Learn,
            follows: toy.follows,
            rate: RATE,
            points: values.map(|(n, v)| (n as f64, f64::from(*v))).collect(),
            near: crate::hold::usual_near(toy.follows, false),
            fuzz: 0.0,
            last: go.steps,
            capped: false,
            heed: crate::hold::STEP_NEAR,
            faint: 0.0,
            landed: (toy.follows == Follows::Height || toy.wall.is_some())
                .then(|| run.landings.iter().map(|l| f64::from(l.0)).collect()),
            missed: vec![],
            start: go.start,
            speed: go.speed,
            load: go.load,
            notes: vec![],
        }
    })
    .collect()
}

fn job(
    follows: Follows,
    truth: &[(Quantity, f64)],
    goes: Vec<Go>,
    now: Recipe,
    wall: Option<f64>,
) -> Job {
    let mut job = Job {
        follows,
        sought: truth.iter().map(|(q, _)| (*q, q.usual())).collect(),
        now,
        bodies: goes
            .iter()
            .map(|go| Body {
                mass: 1.0,
                inertia: OWN,
                arm: ARM,
                load_arm: go.load.map_or(0.0, |_| FAR),
                gravity: G,
                along: if follows == Follows::Spring { -G } else { 0.0 },
                press: G,
                ..Body::default()
            })
            .collect(),
        ground: Ground {
            mix: Mix::Higher,
            friction_mix: Mix::Higher,
            ..Ground::default()
        },
        share: 1.0,
        ..Job::default()
    };
    let mut toy = Toy {
        goes,
        wall,
        ..Toy::of(&job, truth)
    };
    job.learn = cases(&toy);
    toy.now = job.now.clone();
    job
}

/// A ball dropped from some heights.
pub fn bounce(truth: &[(Quantity, f64)], from: &[f64], seconds: f64) -> Job {
    let goes = from.iter().map(|h| Go {
        start: *h,
        load: None,
        steps: (seconds * RATE) as u32,
        speed: 0.0,
    });
    let now = Recipe::from([(Quantity::Bounce, 0.2), (Quantity::Drag, 0.0)]);
    job(Follows::Height, truth, goes.collect(), now, None)
}

/// A sign let go at some turns, each with a weight or none.
pub fn swing(truth: &[(Quantity, f64)], from: &[(f64, f64)], seconds: f64) -> Job {
    lantern(truth, from, seconds, None)
}

/// The same with something in its way at a turn.
pub fn lantern(
    truth: &[(Quantity, f64)],
    from: &[(f64, f64)],
    seconds: f64,
    wall: Option<f64>,
) -> Job {
    let goes = from.iter().map(|(turn, weight)| Go {
        start: *turn,
        load: (*weight > 0.0).then_some(Load {
            mass: *weight,
            at: [0.0, -FAR, 0.0],
        }),
        steps: (seconds * RATE) as u32,
        speed: 0.0,
    });
    let now = Recipe::from([
        (Quantity::Mass, 1.0),
        (Quantity::Stiffness, 1.0),
        (Quantity::Damping, 1.0),
    ]);
    job(Follows::Turn, truth, goes.collect(), now, wall)
}

/// Something pushed over a floor at some speeds.
pub fn slide(truth: &[(Quantity, f64)], speeds: &[f64], seconds: f64) -> Job {
    let goes = speeds.iter().map(|speed| Go {
        start: 0.0,
        load: None,
        steps: (seconds * RATE) as u32,
        speed: *speed,
    });
    let now = Recipe::from([(Quantity::Friction, 0.6), (Quantity::Drag, 0.0)]);
    job(Follows::Slide, truth, goes.collect(), now, None)
}

/// Something on a spring, pulled out so far and let go, with a weight or none.
pub fn spring(truth: &[(Quantity, f64)], from: &[(f64, f64)], seconds: f64) -> Job {
    let goes = from.iter().map(|(out, weight)| Go {
        start: *out,
        load: (*weight > 0.0).then_some(Load {
            mass: *weight,
            at: [0.0; 3],
        }),
        steps: (seconds * RATE) as u32,
        speed: 0.0,
    });
    let now = Recipe::from([
        (Quantity::Mass, 1.0),
        (Quantity::Stiffness, 200.0),
        (Quantity::Damping, 1.0),
    ]);
    job(Follows::Spring, truth, goes.collect(), now, None)
}

//! Clipless creature pose cost: how long one creature's tick of
//! `creature_motion` (and, for the walker, its foot plants) takes, at 1, 10
//! and 100 creatures. Run with `cargo bench -p blockloom-core --bench
//! creatures`. Study 083's budget is 0.05 ms (50,000 ns) a creature-tick on
//! one core.
//!
//! No bench framework: each case is timed over a fixed batch of ticks,
//! repeated, and the median batch is reported as nanoseconds per
//! creature-tick.

use blockloom_core::creature_motion::{
    Flight, FlightInput, FlightSettings, Gait, GaitInput, GaitSettings, Leg, Tail, TailInput,
    TailSettings, Vec3,
};
use blockloom_core::foot_plant::{
    Affine3A, FootInput, FootPlanter, GroundHit, PlantSettings, Support,
};
use std::hint::black_box;
use std::time::Instant;

const TICKS: usize = 600;
const SAMPLES: usize = 15;
const DT: f32 = 1.0 / 60.0;

/// A dog: four legs walking on foot plants and an eight-joint tail.
struct Walker {
    gait: Gait,
    planter: FootPlanter,
    tail: Tail,
    z: f32,
}

impl Walker {
    fn new() -> Self {
        let legs = Leg::quadruped([
            Vec3::new(-0.12, -0.37, -0.25),
            Vec3::new(0.12, -0.37, -0.25),
            Vec3::new(-0.12, -0.37, 0.25),
            Vec3::new(0.12, -0.37, 0.25),
        ]);
        Walker {
            gait: Gait::new(legs),
            planter: FootPlanter::new(4),
            tail: Tail::new(8),
            z: 0.0,
        }
    }

    fn tick(&mut self, gait: &GaitSettings, plants: &PlantSettings, tail: &TailSettings, i: usize) {
        let speed = 0.6 + 0.4 * ((i as f32) * 0.01).sin();
        let turn = 0.3 * ((i as f32) * 0.007).cos();
        self.z -= speed * DT;
        let steps = self.gait.tick(
            gait,
            DT,
            &GaitInput {
                speed,
                turn_rate: turn,
                ..Default::default()
            },
        );
        let body = Vec3::new(0.0, 0.4, self.z);
        let inputs: Vec<FootInput> = steps
            .iter()
            .zip(self.gait.legs())
            .map(|(step, leg)| {
                let at = body + step.foot;
                FootInput {
                    animated: Vec3::new(at.x, step.foot.y - leg.rest.y, at.z),
                    in_stance: step.in_stance,
                    ground: Some(GroundHit {
                        point: Vec3::new(at.x, 0.0, at.z),
                        normal: Vec3::Y,
                        support: Support::WORLD,
                    }),
                }
            })
            .collect();
        black_box(
            self.planter
                .tick(plants, DT, body, Vec3::Y, true, &inputs, &|_| {
                    Some(Affine3A::IDENTITY)
                }),
        );
        black_box(self.tail.tick(
            tail,
            DT,
            &TailInput {
                turn_rate: turn,
                vertical_accel: 0.0,
                wag: 1.0,
            },
        ));
    }
}

/// A bird: two flapping wings and a two-joint tail.
struct Flyer {
    flight: Flight,
    tail: Tail,
}

impl Flyer {
    fn new() -> Self {
        Flyer {
            flight: Flight::new(),
            tail: Tail::new(2),
        }
    }

    fn tick(&mut self, flight: &FlightSettings, tail: &TailSettings, i: usize) {
        let turn = ((i as f32) * 0.005).sin();
        let climb = ((i as f32) * 0.003).cos();
        black_box(self.flight.tick(
            flight,
            DT,
            &FlightInput {
                speed: 4.0,
                turn_rate: turn,
                climb,
                effort: (0.5 + climb * 0.5).clamp(0.0, 1.0),
                airborne: i % 1200 < 1000,
            },
        ));
        black_box(self.tail.tick(
            tail,
            DT,
            &TailInput {
                turn_rate: turn,
                vertical_accel: 0.0,
                wag: 0.2,
            },
        ));
    }
}

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(|a, b| a.total_cmp(b));
    samples[samples.len() / 2]
}

fn time(count: usize, mut batch: impl FnMut(usize)) -> f64 {
    let mut samples = Vec::with_capacity(SAMPLES);
    let mut at = 0;
    // One warm-up batch, then the timed ones.
    for sample in 0..=SAMPLES {
        let start = Instant::now();
        for _ in 0..TICKS {
            batch(at);
            at += 1;
        }
        if sample > 0 {
            samples.push(start.elapsed().as_nanos() as f64 / (TICKS * count) as f64);
        }
    }
    median(samples)
}

fn main() {
    let (gait, tail, flight) = (
        GaitSettings::default(),
        TailSettings::default(),
        FlightSettings::default(),
    );
    let plants = PlantSettings::default();
    println!("creatures  walker ns/creature-tick  flyer ns/creature-tick");
    for count in [1usize, 10, 100] {
        let mut walkers: Vec<Walker> = (0..count).map(|_| Walker::new()).collect();
        let walker = time(count, |i| {
            for w in &mut walkers {
                w.tick(&gait, &plants, &tail, i);
            }
        });
        let mut flyers: Vec<Flyer> = (0..count).map(|_| Flyer::new()).collect();
        let flyer = time(count, |i| {
            for f in &mut flyers {
                f.tick(&flight, &tail, i);
            }
        });
        println!("{count:>9}  {walker:>23.0}  {flyer:>22.0}");
    }
}

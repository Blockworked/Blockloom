//! Measures both solvers: how wrong they get, what they keep, and what they
//! cost. `cargo run --release -p blockloom-celestial --example measure`

use blockloom_celestial::doc::*;
use blockloom_celestial::field::Matter;
use blockloom_celestial::motion::Answer;
use blockloom_celestial::path::Front;
use blockloom_celestial::place::Place;
use blockloom_celestial::time::{Fine, RATE, step};
use blockloom_celestial::{Run, orbit, solve};
use glam::{DQuat, DVec3};
use std::f64::consts::TAU;
use std::sync::Arc;
use std::time::Instant;

const UNIT: f64 = 4096.0;

fn point(id: &str, m: f64, at: DVec3, velocity: DVec3) -> Body {
    Body {
        id: id.into(),
        name: id.into(),
        mass: m * UNIT * UNIT * UNIT / G,
        radius: 1e-6 * UNIT,
        start: Start::Placed {
            at: (at * UNIT).to_array(),
            velocity: (velocity * UNIT).to_array(),
        },
        ..Body::default()
    }
}

fn pair(solver: Solver, stretch: f64, light: f64) -> Run {
    let far = 1.0 - stretch;
    let pace = ((1.0 + light) * (1.0 + stretch) / (1.0 - stretch)).sqrt();
    let at = DVec3::new(0.0, 0.0, -far);
    let velocity = DVec3::new(-pace, 0.0, 0.0);
    let share = light / (1.0 + light);
    let system = System {
        solver,
        centered: false,
        bodies: vec![
            point("sun", 1.0, at * -share, velocity * -share),
            point("one", light, at * (1.0 - share), velocity * (1.0 - share)),
        ],
        ..System::default()
    };
    Run::new(Arc::new(system), Vec::new()).expect("it holds")
}

fn way(run: &Run) -> DVec3 {
    let at = |id: &str| match run.sample(id, run.epoch()) {
        Answer::Known(s) => s.at,
        other => panic!("{other:?}"),
    };
    at("one").from(&at("sun"), f64::MAX).expect("near") / UNIT
}

fn by_formula(stretch: f64, pull: f64, t: f64) -> DVec3 {
    let mean = t * pull.sqrt();
    let e = orbit::eccentric(mean % TAU, stretch);
    DVec3::new(
        -(1.0 - stretch * stretch).sqrt() * e.sin(),
        0.0,
        -(e.cos() - stretch),
    )
}

fn accuracy() {
    println!("## Two bodies against the formula, masses 1 and 0.01\n");
    println!(
        "| Stretch | Solver | Rounds | Off, share of size | Late, degrees | Energy | Push | Turning | Pairs a round |"
    );
    println!("|---|---|---|---|---|---|---|---|---|");
    for (stretch, rounds) in [
        (0.0, 100),
        (0.3, 100),
        (0.9, 100),
        (0.99, 20),
        (0.3, 10_000),
    ] {
        for solver in [
            Solver::Careful,
            Solver::Even {
                seconds: TAU / 256.0,
            },
            Solver::Even {
                seconds: TAU / 4096.0,
            },
        ] {
            if rounds > 1000 && matches!(solver, Solver::Even { seconds } if seconds < 0.01) {
                continue;
            }
            let light = 0.01;
            let mut run = pair(solver, stretch, light);
            let pull = 1.0 + light;
            let first = run.health().expect("known");
            let round = TAU / f64::sqrt(pull);
            let (mut off, mut late, mut drift) = (0.0f64, 0.0f64, 0.0f64);
            let looks = 7 * rounds.min(200);
            let total = step(round * f64::from(rounds)).expect("fits");
            for k in 1..=looks {
                let target = total * i64::from(k) / i64::from(looks);
                run.go(target - run.epoch().step, u64::MAX / 4);
                let want = by_formula(stretch, pull, run.epoch().seconds());
                let got = way(&run);
                off = off.max((got - want).length());
                late = late.max(got.angle_between(want).to_degrees());
                drift = drift.max(run.health().expect("known").amiss.abs());
            }
            if run.epoch().step < total {
                let Solver::Even { seconds } = solver else {
                    panic!("{:?}", run.halted());
                };
                println!(
                    "| {stretch} | Even, {:.0} a round | {rounds} | stops after {:.1}: they touch | | | | | |",
                    TAU / seconds,
                    run.epoch().seconds() / round
                );
                continue;
            }
            let last = run.health().expect("known");
            let size = 0.01 * UNIT * UNIT * UNIT * UNIT / G;
            let name = match solver {
                Solver::Careful => "Careful".to_string(),
                Solver::Even { .. } => {
                    let Solver::Even { seconds } = solver else {
                        unreachable!()
                    };
                    format!("Even, {:.0} a round", TAU / seconds)
                }
            };
            println!(
                "| {stretch} | {name} | {rounds} | {off:.1e} | {late:.1e} | {drift:.1e} | {:.1e} | {:.1e} | {:.0} |",
                (last.drift - first.drift).length() / size,
                (last.round - first.round).length() / first.round.length().max(f64::MIN_POSITIVE),
                last.work as f64 / f64::from(rounds),
            );
        }
    }
}

/// The next number of a plain made up row, the same every time.
fn next(seed: &mut u64) -> f64 {
    *seed = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*seed >> 11) as f64 / (1u64 << 53) as f64
}

/// Bodies as a case has them.
fn case(kind: &str, n: usize) -> (Vec<Matter>, Front) {
    let mut seed = 20_270_101;
    let (mut matter, mut places, mut speed) = (Vec::new(), Vec::new(), Vec::new());
    for k in 0..n {
        let (mass, at, going) = match kind {
            // One heavy body and light ones on rounds far apart.
            "sparse" | "contrast" => {
                if k == 0 {
                    (1e22, DVec3::ZERO, DVec3::ZERO)
                } else {
                    let far = 1e7 * (1.0 + 0.05 * k as f64);
                    let angle = TAU * next(&mut seed);
                    let pace = (G * 1e22 / far).sqrt();
                    let (s, c) = angle.sin_cos();
                    let light = if kind == "contrast" {
                        1e-6 * 10f64.powf(9.0 * next(&mut seed))
                    } else {
                        1e14
                    };
                    (
                        light,
                        DVec3::new(c * far, 2e5 * (next(&mut seed) - 0.5), s * far),
                        DVec3::new(-s * pace, 0.0, c * pace),
                    )
                }
            }
            // All alike in one ball.
            _ => {
                let mut ball = || DVec3::from_array([0; 3].map(|_| next(&mut seed) * 2.0 - 1.0));
                let mut at = ball();
                while at.length_squared() > 1.0 {
                    at = ball();
                }
                (1e20 / n as f64, at * 1e7, ball() * 10.0)
            }
        };
        matter.push(Matter {
            mass,
            radius: 1.0,
            inertia: 0.4 * mass,
            drag: 0.0,
        });
        places.push(Place::from_metres(at).expect("near"));
        speed.extend(going.to_array());
    }
    let front = Front {
        at: 0,
        slip: vec![0.0; n * 3],
        extra: vec![0.0; n * 4],
        turns: vec![DQuat::IDENTITY; n],
        next: None,
        last: None,
        places,
        speed,
    };
    (matter, front)
}

fn cost() {
    println!("\n## One step of a solver, on one core\n");
    println!(
        "| Case | Bodies | One pass of forces, ms | Even step, ms | Careful step, ms: middle, p95 | Careful step covers, s | Kept a step, KiB |"
    );
    println!("|---|---|---|---|---|---|---|");
    for kind in ["sparse", "contrast", "cluster"] {
        for n in [2usize, 8, 32, 128, 512, 2048, 8192] {
            let (matter, front) = case(kind, n);
            let steps = (4_000_000 / (n * n)).clamp(3, 200);
            let pass = {
                let base = blockloom_celestial::field::Base::new(&front.places).expect("near");
                let (still, mut out) = (vec![0.0; n * 3], vec![0.0; n * 3]);
                let start = Instant::now();
                for _ in 0..steps {
                    let speed = &front.speed;
                    let done = blockloom_celestial::field::change(
                        &matter,
                        &base,
                        &still,
                        speed,
                        &[],
                        &mut out,
                    );
                    done.unwrap_or_else(|_| panic!("too close"));
                    std::hint::black_box(&out);
                }
                start.elapsed().as_secs_f64() * 1e3 / steps as f64
            };
            let run = |solver: Solver| {
                let mut front = Arc::new(front.clone());
                let (mut took, mut covers, mut size) = (Vec::new(), 0.0, 0);
                for _ in 0..steps {
                    let start = Instant::now();
                    let made = solve::step(solver, &matter, &front, Fine::MAX / 4);
                    took.push(start.elapsed().as_secs_f64() * 1e3);
                    let (path, next, _) = made.expect("it goes on");
                    covers += path.long();
                    size = path.terms.iter().map(|t| t.len() * 8).sum::<usize>() + n * 250;
                    front = Arc::new(next);
                }
                took.sort_by(f64::total_cmp);
                (
                    took[steps / 2],
                    took[(steps * 95 / 100).min(steps - 1)],
                    covers / steps as f64,
                    size,
                )
            };
            let even = run(Solver::Even { seconds: 1.0 });
            let careful = run(Solver::Careful);
            println!(
                "| {kind} | {n} | {pass:.4} | {:.4} | {:.3}, {:.3} | {:.0} | {} |",
                even.0,
                careful.0,
                careful.1,
                careful.2,
                careful.3 / 1024
            );
        }
    }
}

/// A star, ten planets and moons round them, asked for at 60 ticks a second.
fn play() {
    println!("\n## A tick of play at 60 a second, everything worked out\n");
    println!(
        "| Bodies | Speed | Posts, climate | Tick, ms: middle, p95, p99 | Seconds of it a second |"
    );
    println!("|---|---|---|---|---|");
    for (bodies, speed, lit) in [
        (3, 1, true),
        (3, 1000, true),
        (11, 1, true),
        (11, 1000, true),
        (32, 1000, false),
        (128, 1000, false),
    ] {
        let mut system = System {
            speed,
            centered: true,
            bodies: vec![Body {
                id: "sun".into(),
                mass: 6e19,
                radius: 5200.0,
                star: Some(Star::default()),
                ..Body::default()
            }],
            ..System::default()
        };
        for k in 1..bodies {
            system.bodies.push(Body {
                id: format!("b{k}"),
                mass: 1e15,
                radius: 500.0,
                start: Start::Orbit(Orbit {
                    around: "sun".into(),
                    size: 1e5 * (1.0 + 0.2 * k as f64),
                    along: (k as f64 * 0.618) % 1.0,
                    tilt: (k % 7) as f64,
                    ..Orbit::default()
                }),
                spin: Spin {
                    day: 1200.0,
                    ..Spin::default()
                },
                climate: (lit && k == 1).then(Climate::default),
                ..Body::default()
            });
        }
        if lit {
            system.posts = (0..3)
                .map(|k| Post {
                    id: format!("p{k}"),
                    name: format!("p{k}"),
                    body: "b1".into(),
                    at: [20.0 * f64::from(k), 30.0],
                })
                .collect();
        }
        let mut run = Run::new(Arc::new(system), Vec::new()).expect("it holds");
        let ticks = 600;
        let mut took = Vec::new();
        let begun = run.epoch().step;
        for _ in 0..ticks {
            let start = Instant::now();
            run.tick(60, 200_000);
            took.push(start.elapsed().as_secs_f64() * 1e3);
        }
        let achieved = (run.epoch().step - begun) as f64 / f64::from(RATE) / 10.0;
        took.sort_by(f64::total_cmp);
        println!(
            "| {bodies} | {speed} | {} | {:.3}, {:.3}, {:.3} | {achieved:.0} |",
            if lit { "3 and 1" } else { "none" },
            took[ticks / 2],
            took[ticks * 95 / 100],
            took[ticks * 99 / 100]
        );
    }
}

fn main() {
    let only = std::env::args().nth(1);
    let parts: [(&str, fn()); 3] = [("accuracy", accuracy), ("cost", cost), ("play", play)];
    for (name, part) in parts {
        if only.as_deref().is_none_or(|o| o == name) {
            part();
        }
    }
}

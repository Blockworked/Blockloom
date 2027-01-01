//! The solver against what is known from elsewhere: an orbit's own formula,
//! and three bodies worked out by another method (`reference.py`).

// References as they were printed.
#![allow(clippy::excessive_precision)]

mod common;

use blockloom_celestial::Run;
use blockloom_celestial::doc::*;
use blockloom_celestial::motion::{Answer, Epoch, Mover};
use blockloom_celestial::orbit::{eccentric, shape};
use blockloom_celestial::time::{self, RATE};
use common::*;
use glam::DVec3;
use std::f64::consts::TAU;
use std::sync::Arc;

/// Where the small one of `pair` is by the formula of an orbit.
fn by_formula(stretch: f64, seconds: f64) -> DVec3 {
    let e = eccentric(seconds, stretch);
    let (x, y) = (
        libm::cos(e) - stretch,
        (1.0 - stretch * stretch).sqrt() * libm::sin(e),
    );
    DVec3::new(-y, 0.0, -x)
}

/// Worst distance from the formula over some rounds, looked at often.
fn worst(solver: Solver, stretch: f64, rounds: f64) -> f64 {
    let mut run = run(System {
        solver,
        ..pair(stretch)
    });
    let mut off = 0.0f64;
    let looks = (rounds * 37.0) as usize;
    for _ in 0..looks {
        go(&mut run, rounds * TAU / looks as f64);
        let t = run.epoch().seconds();
        let way = at(&run, "one") - at(&run, "sun");
        off = off.max((way - by_formula(stretch, t)).length());
    }
    off
}

#[test]
fn careful_steps_keep_to_the_formula_round_after_round() {
    for (stretch, rounds, most) in [
        (0.0, 100.0, 1e-10),
        (0.3, 100.0, 1e-10),
        (0.9, 100.0, 1e-9),
        (0.95, 20.0, 1e-9),
        (0.999, 5.0, 1e-7),
    ] {
        let off = worst(Solver::Careful, stretch, rounds);
        assert!(off < most, "stretch {stretch}: off by {off:e}");
    }
}

#[test]
fn even_steps_keep_energy_and_still_run_late() {
    let mut run = run(System {
        solver: Solver::Even {
            seconds: TAU / 400.0,
        },
        ..pair(0.3)
    });
    let round = |run: &Run| {
        let way = at(run, "one") - at(run, "sun");
        way.cross(speed(run, "one") - speed(run, "sun"))
    };
    let first = round(&run);
    let (mut drift, mut late) = (0.0f64, 0.0f64);
    for _ in 0..400 {
        go(&mut run, TAU / 4.0);
        let health = run.health().unwrap();
        drift = drift.max(health.amiss.abs());
        // Between two steps a curve stands in for them, as good as they are.
        let turned = (round(&run) - first).length() / first.length();
        assert!(turned < 3e-4, "{turned:e}");
        let way = at(&run, "one") - at(&run, "sun");
        late = late.max((way - by_formula(0.3, run.epoch().seconds())).length());
    }
    // Its energy looks fine, and it is somewhere else.
    assert!(drift < 1e-3, "{drift:e}");
    assert!(late > 0.01, "{late:e}");
    // Steps of half the length are four times as good.
    let [one, two] = [200.0, 400.0].map(|n| worst(Solver::Even { seconds: TAU / n }, 0.3, 3.0));
    assert!((3.5..4.6).contains(&(one / two)), "{one:e} {two:e}");
}

/// Three bodies in a plane, as `reference.py` begins them.
fn three(masses: [f64; 3], y: [f64; 18]) -> System {
    let v = |k: usize| [y[k], y[k + 1], y[k + 2]];
    system(
        (0..3)
            .map(|k| point(["a", "b", "c"][k], masses[k], v(3 * k), v(9 + 3 * k)))
            .collect(),
    )
}

fn off(run: &Run, want: [f64; 9]) -> f64 {
    (0..3)
        .map(|k| {
            let want = DVec3::new(want[3 * k], want[3 * k + 1], want[3 * k + 2]);
            (at(run, ["a", "b", "c"][k]) - want).length()
        })
        .fold(0.0, f64::max)
}

#[test]
fn three_equal_bodies_chase_each_other_round_an_eight() {
    let (x, v) = ([0.97000436, -0.24308753], [-0.93240737, -0.86473146]);
    let (a, b) = (-v[0] / 2.0, -v[1] / 2.0);
    let mut run = run(three(
        [1.0; 3],
        [
            x[0], x[1], 0.0, -x[0], -x[1], 0.0, 0.0, 0.0, 0.0, a, b, 0.0, a, b, 0.0, v[0], v[1],
            0.0,
        ],
    ));
    go(&mut run, 2.5);
    let want = [
        -0.39066894282654916,
        -0.2940134099084167,
        0.0,
        1.0744011383139197,
        -0.063453214550252114,
        0.0,
        -0.6837321954873705,
        0.35746662445866881,
        0.0,
    ];
    assert!(off(&run, want) < 1e-12, "{:e}", off(&run, want));
    go(&mut run, 4.0);
    let want = [
        1.0342009332141787,
        -0.16467407311986732,
        0.0,
        -0.86912456273783346,
        0.31151984631194372,
        0.0,
        -0.16507637047634529,
        -0.1468457731920764,
        0.0,
    ];
    assert!(off(&run, want) < 1e-12, "{:e}", off(&run, want));
}

#[test]
fn three_bodies_that_pass_very_close_come_out_where_they_should() {
    let start = [
        1.0, 3.0, 0.0, -2.0, -1.0, 0.0, 1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
    ];
    let system = three([3.0, 4.0, 5.0], start);
    let mut run = run(system.clone());
    let wants = [
        (
            2.0,
            [
                0.7528060535800366,
                1.9894753077040227,
                0.0,
                -0.67273434070280993,
                -0.55644239591710725,
                0.0,
                0.086503840414225984,
                -0.74853126788872782,
                0.0,
            ],
            1e-11,
        ),
        (
            3.0,
            [
                2.4691696670824922,
                -1.2278155641570122,
                0.0,
                -2.2782026968143569,
                -0.20544953872305414,
                0.0,
                0.34106035720199021,
                0.90104896947265065,
                0.0,
            ],
            1e-9,
        ),
        (
            5.0,
            [
                0.77848041013808549,
                0.14139230029008617,
                0.0,
                -2.0250924779781986,
                0.097219384146058397,
                0.0,
                1.1529857362997076,
                -0.16261088749089842,
                0.0,
            ],
            1e-7,
        ),
    ];
    for (more, want, most) in wants {
        go(&mut run, more);
        let off = off(&run, want);
        assert!(off < most, "after {more} more: {off:e}");
    }
    assert!(run.health().unwrap().amiss.abs() < 1e-11);
    // The cheap solver loses them at the first close pass, and its steps are
    // not what says so.
    let mut even = common::run(System {
        solver: Solver::Even { seconds: 0.001 },
        ..system
    });
    go(&mut even, 5.0);
    assert!(off(&even, wants[1].1) > 0.1);
}

#[test]
fn a_moon_its_sun_pulls_away_goes_where_it_should() {
    let start = [
        0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 10.3, 0.0, 0.05, 0.0, 0.0, 0.0, 0.0, 0.1, 10.0, 0.0, 1.7,
        11.5,
    ];
    let mut run = run(three([1000.0, 1.0, 0.01], start));
    go(&mut run, 1.0);
    let want = [
        0.0046375944464752359,
        1.8483160512350278e-5,
        0.001600555519254884,
        5.4159256500992847,
        0.096382792203641717,
        8.4304377416282361,
        4.9479903425479465,
        0.21340472840080045,
        8.4506739116879876,
    ];
    assert!(off(&run, want) < 1e-11, "{:e}", off(&run, want));
    go(&mut run, 5.0);
    let want = [
        0.00050811763086134901,
        0.00074298006131395156,
        0.063669090327355527,
        9.5549931266536427,
        -0.039619040686665675,
        -3.0312985145613511,
        3.9889242485008297,
        -0.13610206272858877,
        5.2708187205823876,
    ];
    assert!(off(&run, want) < 1e-9, "{:e}", off(&run, want));
}

/// A star, a planet with a tide, and its moon, of the size a game has.
pub fn pocket() -> System {
    let orbit = |around: &str, size: f64, stretch: f64, tilt: f64| {
        Start::Orbit(Orbit {
            around: around.into(),
            size,
            stretch,
            tilt,
            along: 0.3,
            ..Orbit::default()
        })
    };
    System {
        bodies: vec![
            Body {
                id: "sun".into(),
                mass: 6.0e19,
                radius: 5200.0,
                star: Some(Star::default()),
                ..Body::default()
            },
            Body {
                id: "home".into(),
                mass: 5.88e17,
                radius: 2000.0,
                start: orbit("sun", 340_000.0, 0.05, 0.0),
                spin: Spin {
                    day: 900.0,
                    lean: 20.0,
                    ..Spin::default()
                },
                ..Body::default()
            },
            Body {
                id: "moon".into(),
                mass: 2.4e16,
                radius: 620.0,
                start: orbit("home", 11_000.0, 0.02, 9.0),
                ..Body::default()
            },
        ],
        ..System::default()
    }
}

#[test]
fn how_it_is_asked_changes_nothing() {
    // The same hour in one go, by uneven bits, with time running fast and
    // slow, and with somebody looking all the time.
    let mut whole = run(pocket());
    go(&mut whole, 3600.0);
    let want = whole.fingerprint();
    let mut bits = run(pocket());
    let mut left = 3600 * i64::from(RATE);
    let mut k = 1;
    while left > 0 {
        let some = (k * k * 7919 % 4001 + 1).min(left);
        assert_eq!(bits.go(some, PLENTY).steps, some);
        left -= some;
        k += 1;
    }
    assert_eq!(bits.fingerprint(), want);
    let mut warped = run(pocket());
    let end = 3600 * i64::from(RATE);
    for speed in [1, 7, 1000, 60].into_iter().cycle() {
        warped.set_speed(speed);
        for _ in 0..25 {
            warped.tick(60, PLENTY);
        }
        if warped.epoch().step + 25 * 1000 * 20 > end {
            break;
        }
    }
    // Whatever a cap leaves for later is done later, not skipped.
    warped.set_speed(0);
    while warped.epoch().step < end {
        let want = end - warped.epoch().step;
        warped.go(want, 300);
    }
    let places = |run: &Run| ["sun", "home", "moon"].map(|b| run.sample(b, run.epoch()));
    assert_eq!(places(&warped), places(&whole));
    // Asking, looking ahead and measuring leave it where it was.
    for s in 0..200 {
        whole.sample("moon", epoch(f64::from(s) * 20.0));
    }
    blockloom_celestial::forecast::ahead(&whole, Some("home"), 5000.0, 64, PLENTY);
    whole.health();
    assert_eq!(whole.fingerprint(), want);
}

#[test]
fn it_goes_on_after_being_put_away_as_if_it_never_was() {
    let mut straight = run(pocket());
    let mut kept = run(pocket());
    for k in 0..40 {
        let some = (k * 1_299_709) % 200_003 + 1;
        straight.go(some, PLENTY);
        kept.go(some, PLENTY);
        let text = serde_json::to_string(&kept.keep()).unwrap();
        kept = Run::restore(
            Arc::new(pocket()),
            Vec::new(),
            serde_json::from_str(&text).unwrap(),
        )
        .unwrap();
        assert_eq!(kept.fingerprint(), straight.fingerprint(), "after {k}");
    }
    let now = straight.epoch();
    assert!(now.step > 0);
    for body in ["sun", "home", "moon"] {
        assert_eq!(kept.sample(body, now), straight.sample(body, now));
    }
    // Written by another law it is turned down, and so is a damaged one.
    let mut other = serde_json::to_value(kept.keep()).unwrap();
    other["law"] = 99.into();
    let back = |v: &serde_json::Value| {
        let kept = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
        Run::restore(Arc::new(pocket()), Vec::new(), kept).map_err(|e| e.to_string())
    };
    assert!(back(&other).unwrap_err().contains("law 99"));
    let mut short = serde_json::to_value(kept.keep()).unwrap();
    short["front"]["speed"].as_array_mut().unwrap().pop();
    assert!(back(&short).unwrap_err().contains("damaged"));
    let mut more = serde_json::to_value(kept.keep()).unwrap();
    more["more"] = 1.into();
    assert!(back(&more).is_err());
    let mut changed = pocket();
    changed.bodies[1].mass *= 1.01;
    let away = Run::restore(Arc::new(changed), Vec::new(), kept.keep());
    assert!(matches!(
        away,
        Err(blockloom_celestial::save::Unfit::Another)
    ));
}

#[test]
fn a_long_run_keeps_its_energy_and_its_turning() {
    let mut run = run(pocket());
    let first = run.health().unwrap();
    // Some 420 rounds of the moon.
    for _ in 0..60 {
        go(&mut run, 9000.0);
    }
    let now = run.health().unwrap();
    assert!(now.amiss.abs() < 1e-12, "{:e}", now.amiss);
    let round = (now.round - first.round).length() / first.round.length();
    assert!(round < 1e-12, "{round:e}");
    let mass = 6.0e19;
    assert!((now.drift - first.drift).length() / mass < 1e-10);
}

#[test]
fn far_from_the_middle_nothing_is_lost() {
    // The same three on their own, and 2e11 m out at 30 km a second.
    let near = pocket();
    let far = {
        let mut far = pocket();
        far.centered = false;
        far.bodies[0].start = Start::Placed {
            at: [1024.0 * 195_312_500.0, 0.0, -1024.0 * 97_656_250.0],
            velocity: [30_000.0, 0.0, 0.0],
        };
        far
    };
    let mut near = run(System {
        centered: false,
        ..near
    });
    let mut far = run(far);
    for _ in 0..20 {
        go(&mut near, 500.0);
        go(&mut far, 500.0);
    }
    let way = |run: &Run| {
        let place = |b: &str| match run.sample(b, run.epoch()) {
            Answer::Known(s) => s.at,
            other => panic!("{other:?}"),
        };
        place("moon").from(&place("home"), f64::MAX).unwrap()
    };
    let off = (way(&near) - way(&far)).length();
    assert!(off < 2e-6, "{off:e} m");
    // As plain numbers from the middle the far one is rounded to 30 µm, and
    // a moon would be worked out from that.
    assert!(200_000_000_000f64.next_up() - 200_000_000_000.0 > 3e-5);
}

#[test]
fn a_tide_takes_from_the_turning_what_it_gives_to_the_orbit() {
    let mut system = pocket();
    system.bodies.remove(0);
    system.bodies[0].start = Start::default();
    system.bodies[0].spin = Spin {
        day: 300.0,
        ..Spin::default()
    };
    system.bodies[0].tide = Some(Tide {
        gives: 0.9,
        late: 20.0,
    });
    if let Start::Orbit(o) = &mut system.bodies[1].start {
        (o.size, o.stretch, o.tilt) = (6000.0, 0.0, 0.0);
    }
    let mut run = run(system.clone());
    let (home, moon) = (&system.bodies[0], &system.bodies[1]);
    let first = run.health().unwrap();
    let pull = G * (home.mass + moon.mass);
    let orbit = |run: &Run| {
        let get = |b: &str| match run.sample(b, run.epoch()) {
            Answer::Known(s) => *s,
            other => panic!("{other:?}"),
        };
        let (a, b) = (get("home"), get("moon"));
        let way = b.at.from(&a.at, f64::MAX).unwrap();
        (shape(way, b.velocity - a.velocity, pull), a.spin)
    };
    let (was, spin) = orbit(&run);
    let seconds = 2000.0;
    go(&mut run, seconds);
    let (now, slower) = orbit(&run);
    // By the formula of a late tide on a round orbit.
    let pace = (pull / was.size.powi(3)).sqrt();
    let twist = 3.0 * 0.9 * 20.0 * G * moon.mass * moon.mass * home.radius.powi(5)
        / was.size.powi(6)
        * (TAU / 300.0 - pace);
    let inertia = 0.4 * home.mass * home.radius * home.radius;
    let lost = (spin.length() - slower.length()) / (twist * seconds / inertia);
    assert!((lost - 1.0).abs() < 0.01, "{lost}");
    let both = home.mass * moon.mass / (home.mass + moon.mass);
    let out = 2.0 * twist * seconds / (both * (pull / was.size).sqrt());
    assert!((now.size > was.size) && ((now.size - was.size) / out - 1.0).abs() < 0.02);
    let health = run.health().unwrap();
    assert!(health.energy.heat > 0.0);
    // All of it is somewhere: in the orbit, in the turning or as heat.
    let moved = (health.energy.turning - first.energy.turning).abs();
    let amiss = health.amiss * (health.energy.motion + health.energy.height.abs());
    assert!(amiss.abs() < moved * 1e-7, "{amiss:e} of {moved:e}");
    assert!((health.round - first.round).length() / first.round.length() < 1e-12);
}

#[test]
fn work_is_bounded_and_late_work_is_not_lost_work() {
    let mut run = run(pocket());
    run.set_speed(100_000);
    let went = run.tick(60, 1000);
    assert!(went.steps < went.wanted, "{went:?}");
    assert!(went.steps > 0);
    // One step of the solver may go over, and no more than that.
    assert!(went.work < 1000 + 2000, "{went:?}");
    let now = run.epoch();
    assert!(matches!(
        run.sample("home", Epoch::new(now.step + 1, RATE)),
        Answer::OutOfRange { .. }
    ));
    assert!(matches!(run.sample("home", now), Answer::Known(_)));
    assert!(matches!(run.sample("who", now), Answer::Unknown(_)));
}

#[test]
fn a_run_answers_as_a_mover_has_to() {
    let mut run = run(pocket());
    go(&mut run, 100.0);
    let mut sky = blockloom_celestial::motion::Sky::default();
    sky.accept(&run, run.epoch()).unwrap();
    assert_eq!(run.bodies().len(), 3);
    // How fast a place changes is its speed.
    let now = run.epoch().step;
    let get = |step: i64| match run.sample("moon", Epoch::new(step, RATE)) {
        Answer::Known(s) => *s,
        other => panic!("{other:?}"),
    };
    let (a, b, c) = (get(now - 2), get(now - 1), get(now));
    let moved = c.at.from(&a.at, f64::MAX).unwrap() * (f64::from(RATE) / 2.0);
    assert!((moved - b.velocity).length() < 1e-6 * b.velocity.length());
    // Another rate may ask for the same moments.
    let sixty = Epoch::new(now / 20, 60);
    assert!(matches!(run.sample("moon", sixty), Answer::Known(s) if s.epoch == sixty));
    assert_eq!(time::of(Epoch::new(1, 7)), None);
}

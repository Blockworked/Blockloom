//! Collisions: when they are, that none is missed, and where everything goes.

mod common;

use blockloom_celestial::doc::*;
use blockloom_celestial::motion::Answer;
use blockloom_celestial::run::{Change, Command, What};
use blockloom_celestial::time::RATE;
use blockloom_celestial::{Run, System};
use common::*;
use glam::DVec3;
use std::sync::Arc;

fn ball(id: &str, mass: f64, radius: f64, at: [f64; 3], velocity: [f64; 3]) -> Body {
    Body {
        id: id.into(),
        name: id.to_uppercase(),
        mass,
        radius,
        start: Start::Placed { at, velocity },
        ..Body::default()
    }
}

fn merging(bodies: Vec<Body>) -> System {
    System {
        touch: Touch::Merge,
        ..system(bodies)
    }
}

/// Seconds two bodies at rest take to fall from `far` to `near`.
fn falls_for(far: f64, near: f64, pull: f64) -> f64 {
    let x = near / far;
    (far * far * far / (2.0 * pull)).sqrt() * ((x * (1.0 - x)).sqrt() + libm::acos(x.sqrt()))
}

#[test]
fn two_that_fall_together_touch_when_they_should() {
    let (a, b) = (3.0e17, 1.0e17);
    for touch in [Touch::Hold, Touch::Merge] {
        let mut run = run(System {
            touch,
            ..system(vec![
                ball("a", a, 900.0, [0.0; 3], [0.0; 3]),
                ball("b", b, 600.0, [20_000.0, 0.0, 0.0], [0.0; 3]),
            ])
        });
        let want = falls_for(20_000.0, 1500.0, G * (a + b));
        run.go(i64::from(RATE) * 4000, PLENTY);
        if touch == Touch::Hold {
            let halt = run.halted().unwrap().clone();
            let at = run.epoch().seconds();
            assert!((at - want).abs() < 2.0 / f64::from(RATE), "{at} {want}");
            assert_eq!(
                halt.why,
                "A and B touch: change one of them, or let bodies merge"
            );
            // Time stands still there, and where everybody is stays known.
            assert_eq!(run.go(1000, PLENTY).steps, 0);
            assert!(matches!(run.sample("a", run.epoch()), Answer::Known(_)));
            continue;
        }
        let event = run.events().next().unwrap().clone();
        let at = blockloom_celestial::time::long(event.at);
        // To one part of the solver's own grid and the rounding of 300 s.
        assert!((at - want).abs() < 2e-6, "{at} {want}");
        let What::Merged(merged) = event.what else {
            panic!("{event:?}");
        };
        assert_eq!((merged.into.as_str(), merged.sure), ("a", true));
        // They fell from rest: what they had on the way is what got warm.
        let fell = G * a * b * (1.0 / 1500.0 - 1.0 / 20_000.0);
        // As exactly as the moment is, at 40 m a second.
        assert!((merged.warmed / fell - 1.0).abs() < 1e-7, "{merged:?}");
        assert!((merged.inside / (-G * a * b / 1500.0) - 1.0).abs() < 1e-7);
        assert!(merged.moved.abs() < fell * 1e-12);
        assert!(run.health().unwrap().amiss.abs() < 1e-12);
        let gone = run.sample("b", run.epoch());
        assert_eq!(gone, Answer::Unknown("it went into A".into()));
        // What is left is where the middle of both always was.
        let left = at_metres(&run, "a");
        assert!((left.x - 5000.0).abs() < 1e-6, "{left}");
        let big = run.present()[0].1;
        assert!((big.radius - (900f64.powi(3) + 600f64.powi(3)).cbrt()).abs() < 1e-9);
    }
}

fn at_metres(run: &Run, body: &str) -> DVec3 {
    at(run, body) * UNIT
}

#[test]
fn one_that_shoots_through_between_two_looks_is_caught() {
    // So fast that it is past the other side within one step of any solver
    // that only looks at where steps end.
    let small = |y: f64| {
        system(vec![
            ball("a", 1.0e10, 100.0, [0.0; 3], [0.0; 3]),
            ball("b", 1.0e6, 1.0, [-50_000.0, y, 0.0], [20_000.0, 0.0, 0.0]),
        ])
    };
    let mut by_ends = 0;
    for k in 0..40 {
        let y = 100.9 * f64::from(k) / 39.0;
        let mut run = run(System {
            solver: Solver::Even { seconds: 1.0 },
            ..small(y)
        });
        run.go(i64::from(RATE) * 6, PLENTY);
        let half = (101.0f64 * 101.0 - y * y).sqrt();
        let want = (50_000.0 - half) / 20_000.0;
        let halt = run.halted().unwrap_or_else(|| panic!("missed at {y}"));
        let at = blockloom_celestial::time::long(halt.at);
        assert!((at - want).abs() < 1e-5, "{y}: {at} {want}");
        // What a look at both ends of each step would have said.
        by_ends += usize::from((1..6).any(|s| {
            let x = -50_000.0 + 20_000.0 * f64::from(s);
            x.hypot(y) < 101.0
        }));
    }
    assert_eq!(by_ends, 0, "the ends see none of them");
    for y in [101.001, 102.0, 140.0] {
        let mut run = run(small(y));
        go(&mut run, 6.0);
        assert!(run.halted().is_none(), "{y}");
    }
}

#[test]
fn a_pass_too_close_to_tell_is_called_that() {
    // Grazes within a hair of a millionth of a millionth of their size.
    let mut run = run(system(vec![
        ball("a", 1e-9, 100.0, [0.0; 3], [0.0; 3]),
        ball("b", 1e-9, 1.0, [-1000.0, 101.0, 0.0], [10.0, 0.0, 0.0]),
    ]));
    run.go(i64::from(RATE) * 200, PLENTY);
    let halt = run.halted().expect("it counts as a touch");
    assert!(halt.why.contains("too close to tell apart"), "{}", halt.why);
    // Near the moment itself: along a circle it is as close for a while.
    let at = blockloom_celestial::time::long(halt.at);
    assert!((at - 100.0).abs() < 0.01, "{at}");
}

#[test]
fn merging_keeps_mass_drift_and_turning_and_refuses_what_cannot_be() {
    let mut off = vec![
        ball("a", 4.0e17, 1500.0, [0.0; 3], [1.0, 0.0, 0.0]),
        ball(
            "b",
            9.0e16,
            800.0,
            [9000.0, 900.0, 200.0],
            [-60.0, 3.0, 1.0],
        ),
        ball(
            "c",
            5.0e17,
            1500.0,
            [60_000.0, 0.0, 30_000.0],
            [0.0, 1.0, 0.0],
        ),
    ];
    off[0].spin.day = 2000.0;
    off[1].spin = Spin {
        day: -700.0,
        lean: 50.0,
        ..Spin::default()
    };
    let mut run = run(merging(off.clone()));
    let first = run.health().unwrap();
    go(&mut run, 200.0);
    let event = run.events().next().expect("they meet").clone();
    let What::Merged(merged) = &event.what else {
        panic!("{event:?}")
    };
    assert_eq!(merged.gone, ["b"]);
    let now = run.health().unwrap();
    assert!((now.drift - first.drift).length() / 1e18 < 1e-9);
    assert!((now.round - first.round).length() / first.round.length() < 1e-9);
    assert!(now.amiss.abs() < 1e-10, "{:e}", now.amiss);
    // The third one's pull is another now that both are in one place.
    assert!(merged.moved != 0.0 && merged.moved.abs() < merged.warmed);
    assert!(run.present()[0].0.body.id == "a");

    // Past each other so fast that as one body it couldn't hold together.
    off[1].start = Start::Placed {
        at: [3000.0, 2200.0, 0.0],
        velocity: [-3000.0, 0.0, 0.0],
    };
    off.truncate(2);
    let mut run = common::run(merging(off));
    run.go(i64::from(RATE) * 20, PLENTY);
    let halt = run.halted().unwrap();
    assert!(
        halt.why.contains("too fast to hold together"),
        "{}",
        halt.why
    );
    assert_eq!(run.present().len(), 2);
}

#[test]
fn a_body_with_ground_is_never_swallowed() {
    let bodies = vec![
        ball("heavy", 9.0e17, 800.0, [9000.0, 0.0, 0.0], [0.0; 3]),
        ball("ground", 1.0e17, 2000.0, [0.0; 3], [0.0; 3]),
    ];
    let system = Arc::new(merging(bodies));
    let mut run = Run::new(system.clone(), vec!["ground".into()]).unwrap();
    go(&mut run, 400.0);
    let (left, matter) = (run.present()[0].0.body.id.clone(), run.present()[0].1);
    // It keeps its size too, since its land is made for that.
    assert_eq!((left.as_str(), matter.radius), ("ground", 2000.0));
    assert_eq!(matter.mass, 1.0e18);
    let both = vec!["ground".into(), "heavy".into()];
    let mut run = Run::new(system, both).unwrap();
    run.go(i64::from(RATE) * 400, PLENTY);
    assert!(run.halted().unwrap().why.contains("both have ground"));
}

#[test]
fn three_that_meet_at_once_become_one_whatever_they_are_called() {
    // By symmetry both outer ones touch the middle one at one moment.
    let ends = |names: [&str; 3]| {
        let bodies = vec![
            ball(names[0], 1.0e17, 500.0, [-8000.0, 0.0, 0.0], [0.0; 3]),
            ball(names[1], 2.0e17, 500.0, [0.0; 3], [0.0; 3]),
            ball(names[2], 1.0e17, 500.0, [8000.0, 0.0, 0.0], [0.0; 3]),
        ];
        let mut run = run(merging(bodies));
        go(&mut run, 500.0);
        assert_eq!(run.present().len(), 1);
        assert!(run.health().unwrap().amiss.abs() < 1e-10);
        run.present()[0].1
    };
    let (one, other) = (ends(["a", "b", "c"]), ends(["z", "y", "x"]));
    assert_eq!(one.mass, 4.0e17);
    assert_eq!(one, other);
}

fn command(number: u64, change: Change) -> Command {
    Command {
        from: "test".into(),
        number,
        seen: None,
        change,
    }
}

#[test]
fn a_change_is_done_once_and_forgets_what_was_worked_out_past_it() {
    let bodies = vec![
        ball("sun", 1.0e19, 900.0, [0.0; 3], [0.0; 3]),
        ball(
            "one",
            1.0e12,
            100.0,
            [0.0, 0.0, -50_000.0],
            [-115.0, 0.0, 0.0],
        ),
    ];
    let mut run = run(system(bodies));
    go(&mut run, 50.0);
    let (was, place) = (run.generation(), at_metres(&run, "one"));
    let heavier = command(
        1,
        Change::Mass {
            body: "sun".into(),
            kilograms: 2.0e19,
        },
    );
    let receipt = run.command(&heavier).unwrap();
    assert_eq!(run.generation(), was + 1);
    // Nobody jumps when it happens.
    assert!((at_metres(&run, "one") - place).length() < 1e-8);
    let (print, health) = (run.fingerprint(), run.health().unwrap());
    assert!(health.amiss.abs() < 1e-12, "{health:?}");
    // The same again gives the same answer and does nothing.
    assert_eq!(run.command(&heavier).unwrap(), receipt);
    assert_eq!(run.fingerprint(), print);
    // Its number for something else, an older one, and one that was worked
    // out from how things were before are turned down.
    let other = Change::Push {
        body: "one".into(),
        by: [0.0, 5.0, 0.0],
    };
    assert!(run.command(&command(1, other.clone())).is_err());
    let late = Command {
        seen: Some(was),
        ..command(2, other.clone())
    };
    assert!(run.command(&late).unwrap_err().contains("look again"));
    assert_eq!(run.fingerprint(), print);
    run.command(&command(5, other.clone())).unwrap();
    assert!(run.command(&command(4, other)).is_err());
    // After being put away it still knows what was done.
    let text = serde_json::to_string(&run.keep()).unwrap();
    let system = run.system().clone();
    let mut back = Run::restore(system, vec![], serde_json::from_str(&text).unwrap()).unwrap();
    let print = back.fingerprint();
    assert_eq!(back.command(&heavier).unwrap(), receipt);
    assert_eq!(back.fingerprint(), print);
}

#[test]
fn what_changes_cannot_break_it() {
    let bodies = vec![
        ball("sun", 1.0e19, 900.0, [0.0; 3], [0.0; 3]),
        ball(
            "one",
            1.0e12,
            100.0,
            [0.0, 0.0, -50_000.0],
            [-115.0, 0.0, 0.0],
        ),
    ];
    let mut run = run(system(bodies));
    go(&mut run, 3.0);
    let print = run.fingerprint();
    let orbit = |around: &str| {
        Box::new(Body {
            id: "new".into(),
            start: Start::Orbit(Orbit {
                around: around.into(),
                size: 70_000.0,
                ..Orbit::default()
            }),
            ..Body::default()
        })
    };
    let bad = [
        Change::Mass {
            body: "sun".into(),
            kilograms: f64::NAN,
        },
        Change::Mass {
            body: "sun".into(),
            kilograms: -1.0,
        },
        Change::Mass {
            body: "who".into(),
            kilograms: 1.0,
        },
        Change::Power {
            body: "sun".into(),
            watts: 1.0,
        },
        Change::Push {
            body: "one".into(),
            by: [f64::INFINITY, 0.0, 0.0],
        },
        Change::Push {
            body: "one".into(),
            by: [1e300, 0.0, 0.0],
        },
        Change::Add { body: orbit("who") },
        Change::Add {
            body: Box::new(ball("new", 1.0, 1.0, [0.0; 3], [0.0; 3])),
        },
        Change::Add {
            body: Box::new(ball("one", 1.0, 1.0, [9e5, 0.0, 0.0], [0.0; 3])),
        },
        Change::Add {
            body: Box::new(ball("new", 0.0, 1.0, [9e5, 0.0, 0.0], [0.0; 3])),
        },
    ];
    for (k, change) in bad.into_iter().enumerate() {
        let got = run.command(&command(k as u64 + 1, change.clone()));
        assert!(got.is_err(), "{change:?}");
        assert_eq!(run.fingerprint(), print, "{change:?}");
    }
    run.command(&command(90, Change::Add { body: orbit("sun") }))
        .unwrap();
    assert_eq!(run.present().len(), 3);
    go(&mut run, 10.0);
    run.command(&command(91, Change::Remove { body: "one".into() }))
        .unwrap();
    go(&mut run, 10.0);
    assert_eq!(run.present().len(), 2);
    assert!(run.health().unwrap().amiss.abs() < 1e-11);
    // An id is never given to somebody else.
    let again = run.command(&command(
        92,
        Change::Add {
            body: Box::new(ball("one", 1.0e9, 1.0, [9e5, 0.0, 0.0], [0.0; 3])),
        },
    ));
    assert!(again.is_err());
}

#[test]
fn a_collision_that_was_coming_is_called_off_by_a_push() {
    let bodies = vec![
        ball("a", 3.0e17, 900.0, [0.0; 3], [0.0; 3]),
        ball("b", 1.0e15, 600.0, [20_000.0, 0.0, 0.0], [0.0; 3]),
    ];
    let mut run = run(merging(bodies));
    // Far enough that the solver has found the collision already.
    while run.health().unwrap().steps == 0 || run.events().count() == 0 {
        let was = run.clone();
        run.go(i64::from(RATE) / 4, PLENTY);
        if run.events().count() > 0 {
            run = was;
            break;
        }
    }
    let health = run.health().unwrap();
    assert!(
        health.amiss.abs() < 1e-12,
        "what lies ahead isn't booked yet"
    );
    run.command(&command(
        1,
        Change::Push {
            body: "b".into(),
            by: [300.0, 0.0, 0.0],
        },
    ))
    .unwrap();
    go(&mut run, 100.0);
    assert_eq!(run.present().len(), 2);
    assert!(run.events().all(|e| matches!(e.what, What::Changed { .. })));
    assert!(run.health().unwrap().amiss.abs() < 1e-12);
}

#[test]
fn a_plain_hit_is_never_called_too_close_to_tell() {
    for (radius, speed) in [(1.0e3, 1.0), (1.0e6, 1.0), (1.0e6, 10.0), (6.4e6, 20.0)] {
        let far = 2.0 * radius + speed * 100.0;
        let mut run = run(system(vec![
            ball("a", 1.0, radius, [0.0; 3], [0.0; 3]),
            ball("b", 1.0, radius, [far, 0.0, 0.0], [-speed, 0.0, 0.0]),
        ]));
        run.go(i64::from(RATE) * 200, PLENTY);
        let why = &run.halted().expect("they touch").why;
        assert!(why.contains(" touch:"), "{radius} {speed}: {why}");
    }
}

#[test]
fn what_comes_in_late_follows_the_same_rules() {
    let mut even = system(vec![ball("a", 1e20, 100.0, [0.0; 3], [0.0; 3])]);
    even.solver = Solver::Even { seconds: 0.5 };
    let mut run = run(even);
    go(&mut run, 1.0);
    let new = |id: &str| ball(id, 1.0, 1.0, [1.0e6, 0.0, 0.0], [0.0; 3]);
    let tidal = Body {
        tide: Some(Tide {
            gives: 0.3,
            late: 10.0,
        }),
        ..new("moon")
    };
    let add = |body: Body| Change::Add {
        body: Box::new(body),
    };
    let why = run.command(&command(1, add(tidal))).unwrap_err();
    assert!(why.contains("Tides need careful steps"), "{why}");
    // Many may come and go: those that left take no room.
    let mut number = 1;
    for k in 0..200 {
        number += 2;
        let id = format!("n{k}");
        run.command(&command(number, add(new(&id)))).unwrap();
        run.command(&command(number + 1, Change::Remove { body: id }))
            .unwrap();
    }
    assert_eq!(run.present().len(), 1);
}

#[test]
fn being_asked_for_all_of_time_does_not_end_it() {
    let mut run = run(system(vec![ball("a", 1e20, 100.0, [0.0; 3], [0.0; 3])]));
    run.go(i64::MAX, 10);
    assert!(run.halted().is_none());
    let was = run.epoch().step;
    run.go(1200, PLENTY);
    assert_eq!(run.epoch().step, was + 1200);
}

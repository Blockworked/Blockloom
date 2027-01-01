//! Light, eclipses, a star's life and climate against sums done another way.

mod common;

use blockloom_celestial::climate::{self, State};
use blockloom_celestial::doc::*;
use blockloom_celestial::forecast;
use blockloom_celestial::light::{self, Got, Moments};
use blockloom_celestial::run::{Change, Command, What};
use common::{PLENTY, go};
use glam::DVec3;
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

const LIGHT: f64 = 1000.0;
const FAR: f64 = 4.0e7;

fn star(radius: f64) -> Body {
    Body {
        id: "sun".into(),
        name: "Sun".into(),
        mass: 1e3,
        radius,
        star: Some(Star {
            power: LIGHT * 4.0 * PI * FAR * FAR,
            ..Star::default()
        }),
        ..Body::default()
    }
}

/// A star all but without mass far off, so that it stands still, and a ball
/// that turns.
fn still(day: f64, lean: f64, star_radius: f64) -> System {
    System {
        beat: if day > 0.0 { day } else { 1000.0 },
        posts: [("level", 0.0), ("north", 50.0), ("pole", 89.0)]
            .map(|(id, lat)| Post {
                id: id.into(),
                name: id.into(),
                body: "home".into(),
                at: [lat, 20.0],
            })
            .into(),
        ..common::system(vec![
            star(star_radius),
            Body {
                id: "home".into(),
                name: "Home".into(),
                mass: 1e3,
                radius: 1.0,
                start: Start::Placed {
                    at: [FAR, 0.0, 0.0],
                    velocity: [0.0; 3],
                },
                spin: Spin {
                    day,
                    lean,
                    ..Spin::default()
                },
                ..Body::default()
            },
        ])
    }
}

/// Joules in a day on level ground, by the formula for a point of a star.
fn by_formula(day: f64, latitude: f64, declination: f64) -> f64 {
    let (p, d) = (latitude.to_radians(), declination.to_radians());
    let x = -p.tan() * d.tan();
    let h = x.clamp(-1.0, 1.0).acos();
    LIGHT * day / PI * (h * p.sin() * d.sin() + p.cos() * d.cos() * h.sin())
}

#[test]
fn a_day_of_light_is_what_the_formula_says() {
    for lean in [0.0, 23.0, -23.0] {
        let mut run = common::run(still(600.0, lean, 1.0));
        // How high the star stands over the level line, from the run itself.
        let blockloom_celestial::motion::Answer::Known(s) = run.sample("home", run.epoch()) else {
            panic!()
        };
        let high = (s.turn.inverse() * -glam::DVec3::X).y.asin().to_degrees();
        assert!((high.abs() - f64::abs(lean)).abs() < 1e-9 || lean == 0.0 || high == 0.0);
        go(&mut run, 600.0);
        let beat = run.beats().back().unwrap();
        assert_eq!(beat.number, 1);
        for (id, latitude) in [("level", 0.0), ("north", 50.0), ("pole", 89.0)] {
            let (got, want) = (beat.posts[id].light, by_formula(600.0, latitude, high));
            assert!(
                (got - want).abs() < LIGHT * 600.0 * 1e-6,
                "{lean} {id}: {got} {want}"
            );
        }
    }
}

/// A moon that passes before the star on a straight line, seen from a post
/// that doesn't turn. Gives the system and when the middle of it is.
fn passing(speed: f64) -> (System, f64) {
    let middle = 400.0;
    let mut system = still(0.0, 0.0, 4.0e5);
    system.beat = 1000.0;
    system.posts = vec![Post {
        id: "post".into(),
        name: "Post".into(),
        body: "home".into(),
        // The star stands right over it: +X of a body that hasn't turned.
        at: [0.0, 0.0],
    }];
    system.bodies.push(Body {
        id: "moon".into(),
        name: "Moon".into(),
        mass: 1e3,
        radius: 2.0e4,
        start: Start::Placed {
            at: [FAR - 1.0e6, 0.0, -speed * middle],
            velocity: [0.0, 0.0, speed],
        },
        ..Body::default()
    });
    (system, middle)
}

/// Where the star is overhead at the start.
fn overhead(system: &mut System) {
    let run = common::run(system.clone());
    let blockloom_celestial::motion::Answer::Known(s) = run.sample("home", run.epoch()) else {
        panic!()
    };
    let way = s.turn.inverse() * -glam::DVec3::X;
    system.posts[0].at = blockloom_planet::sphere::lat_lon(way);
}

#[test]
fn an_eclipse_between_two_looks_takes_its_light() {
    // 80 km a second: over in under a second, in the middle of a beat.
    let (mut system, middle) = passing(8.0e4);
    overhead(&mut system);
    let mut run = common::run(system);
    let soon = forecast::next_eclipse(&run, "home", run.system().posts[0].at, 900.0, PLENTY);
    let soon = soon.unwrap().expect("there is one");
    // Edges meet when the middles are one sum of half widths apart.
    let [sun, moon] = [4.0e5 / (FAR - 1.0), 2.0e4 / (1.0e6 - 1.0)].map(f64::asin);
    let reach = (sun + moon).tan() * (1.0e6 - 1.0) / 8.0e4;
    assert!((soon.begins - (middle - reach)).abs() < 2e-3, "{soon:?}");
    assert!((soon.ends - (middle + reach)).abs() < 2e-3, "{soon:?}");
    assert_eq!(soon.left, 0.0);

    go(&mut run, 1000.0);
    let got = run.beats().back().unwrap().posts["post"];
    // Looking only at both ends of the beat would see none of it.
    let clear = LIGHT * 1000.0;
    assert!((got.clear / clear - 1.0).abs() < 1e-3);
    let lost = got.clear - got.light;
    // Counted by hand: small steps over the time it takes.
    let n = 200_000;
    let by_hand: f64 = (0..n)
        .map(|k| {
            let t = -reach + 2.0 * reach * (f64::from(k) + 0.5) / f64::from(n);
            let apart = (t * 8.0e4 / (1.0e6 - 1.0)).atan().abs();
            lens(sun, moon, apart) * 2.0 * reach / f64::from(n)
        })
        .sum::<f64>()
        * got.clear
        / 1000.0;
    assert!((lost / by_hand - 1.0).abs() < 2e-3, "{lost} {by_hand}");
}

/// Share of a disk `a` wide that one `b` wide covers, flat.
fn lens(a: f64, b: f64, d: f64) -> f64 {
    if d >= a + b {
        return 0.0;
    }
    if d <= (a - b).abs() {
        return if b >= a { 1.0 } else { (b / a).powi(2) };
    }
    let p = ((d * d + a * a - b * b) / (2.0 * d * a)).acos();
    let q = ((d * d + b * b - a * a) / (2.0 * d * b)).acos();
    (a * a * (p - (2.0 * p).sin() / 2.0) + b * b * (q - (2.0 * q).sin() / 2.0)) / (PI * a * a)
}

#[test]
fn light_adds_up_the_same_however_the_time_is_cut() {
    let (mut system, _) = passing(900.0);
    system.bodies[1].spin.day = 700.0;
    system.beat = 1000.0;
    let sum = |beat: f64| {
        let mut run = common::run(System {
            beat,
            ..system.clone()
        });
        go(&mut run, 1000.0);
        (run.beats().iter()).fold(Got::default(), |mut all, b| {
            all.light += b.posts["post"].light;
            all.clear += b.posts["post"].clear;
            all
        })
    };
    let whole = sum(1000.0);
    assert!(whole.light < whole.clear && whole.light > 0.0);
    for beat in [10.0, 62.5, 200.0] {
        let parts = sum(beat);
        assert!(
            (parts.light - whole.light).abs() < 1e-4 * whole.light,
            "{beat}: {parts:?} {whole:?}"
        );
    }
}

/// A star that flares at 437.5 s and dims at 437.75 s.
fn flaring() -> System {
    let mut system = still(0.0, 0.0, 1.0);
    system.beat = 100.0;
    overhead(&mut system);
    system.posts.truncate(1);
    let power = LIGHT * 4.0 * PI * FAR * FAR;
    let row = |age: f64, times: f64| Row {
        age,
        power: power * times,
        radius: 1.0,
        heat: 5000.0,
    };
    system.bodies[0].star = Some(Star {
        power,
        heat: 5000.0,
        life: Some(Life {
            age: 0.0,
            phases: vec![
                Phase {
                    name: "calm".into(),
                    rows: vec![row(0.0, 1.0), row(437.5, 1.5)],
                },
                Phase {
                    name: "flare".into(),
                    rows: vec![row(437.5, 1000.0), row(437.75, 500.0)],
                },
                Phase {
                    name: "dim".into(),
                    rows: vec![row(437.75, 0.25), row(1000.0, 0.25)],
                },
            ],
            stays: true,
        }),
    });
    system
}

#[test]
fn a_flash_inside_a_beat_is_counted_whole() {
    let mut run = common::run(flaring());
    go(&mut run, 600.0);
    let light: Vec<f64> = run.beats().iter().map(|b| b.posts["level"].light).collect();
    let calm = |a: f64, b: f64| (b - a) * (1.0 + 0.5 * (a + b) / 2.0 / 437.5);
    let want = [
        calm(0.0, 100.0),
        calm(100.0, 200.0),
        calm(200.0, 300.0),
        calm(300.0, 400.0),
        calm(400.0, 437.5) + 0.25 * 750.0 + 62.25 * 0.25,
        25.0,
    ];
    for (k, (got, want)) in light.iter().zip(want).enumerate() {
        let want = want * LIGHT;
        assert!((got / want - 1.0).abs() < 1e-5, "{k}: {got} {want}");
    }
    let phases: Vec<_> = (run.events())
        .filter_map(|e| match &e.what {
            What::Phase { phase, .. } => Some((e.at, phase.clone())),
            _ => None,
        })
        .collect();
    let at = |s: f64| blockloom_celestial::time::floor(s).unwrap();
    assert_eq!(
        phases,
        [(at(437.5), "flare".into()), (at(437.75), "dim".into())]
    );
}

#[test]
fn a_change_of_power_counts_from_the_moment_it_is_made() {
    let mut system = flaring();
    system.bodies[0].star.as_mut().unwrap().life = None;
    let mut run = common::run(system);
    go(&mut run, 130.0);
    let (seen, watts) = (run.generation(), 3.0 * LIGHT * 4.0 * PI * FAR * FAR);
    let command = Command {
        from: "test".into(),
        number: 1,
        seen: Some(seen),
        change: Change::Power {
            body: "sun".into(),
            watts,
        },
    };
    let first = run.command(&command).unwrap();
    // Told twice, done once.
    assert_eq!(run.command(&command).unwrap(), first);
    assert_eq!(run.generation(), seen + 1);
    // Worked out from how things were before.
    let late = Command {
        number: 2,
        ..command.clone()
    };
    assert!(run.command(&late).is_err());
    go(&mut run, 70.0);
    let light = run.beats().back().unwrap().posts["level"].light / LIGHT;
    assert!((light - (30.0 + 3.0 * 70.0)).abs() < 1e-3, "{light}");
}

#[test]
fn a_star_whose_life_ends_unwritten_stops_the_clock_there() {
    let mut system = flaring();
    let life = system.bodies[0].star.as_mut().unwrap();
    life.life.as_mut().unwrap().stays = false;
    let mut run = common::run(system);
    let went = run.go(2000 * 1200, PLENTY);
    assert_eq!(went.steps, 1000 * 1200);
    assert!(run.halted().unwrap().why.contains("life of Sun"));
}

/// Small steps of the plainest kind, with nothing of `climate` in it.
fn by_small_steps(c: &Climate, light: impl Fn(f64) -> Vec<f64>, seconds: f64) -> Vec<f64> {
    let n = c.bands as usize;
    let mut warm = vec![c.start; n];
    let mut ice = vec![c.start < c.freezes; n];
    let steps = 200_000;
    let dt = seconds / f64::from(steps);
    for k in 0..steps {
        let light = light((f64::from(k) + 0.5) * dt);
        let pace = |warm: &[f64]| -> Vec<f64> {
            (0..n)
                .map(|j| {
                    let back = if ice[j] { c.ice_reflects } else { c.reflects };
                    let mut w = light[j] * (1.0 - back) - c.sends - c.sends_more * warm[j];
                    if j > 0 {
                        w += c.passes * (warm[j - 1] - warm[j]);
                    }
                    if j + 1 < n {
                        w += c.passes * (warm[j + 1] - warm[j]);
                    }
                    w / c.holds
                })
                .collect()
        };
        let a = pace(&warm);
        let half: Vec<f64> = (0..n).map(|j| warm[j] + a[j] * dt / 2.0).collect();
        let b = pace(&half);
        for j in 0..n {
            warm[j] += b[j] * dt;
            if ice[j] && warm[j] >= c.thaws {
                ice[j] = false;
            } else if !ice[j] && warm[j] < c.freezes {
                ice[j] = true;
            }
        }
    }
    warm
}

/// A planet on a stretched orbit, so that it freezes far out and thaws near.
fn freezing() -> System {
    let mass = 1.0e22;
    let size = 3.0e7f64;
    let light = 1361.0;
    System {
        beat: 50.0,
        ..common::system(vec![
            Body {
                mass,
                star: Some(Star {
                    power: light * 4.0 * PI * size * size,
                    ..Star::default()
                }),
                ..star(1.0e6)
            },
            Body {
                id: "home".into(),
                name: "Home".into(),
                mass: 1e3,
                radius: 1.0e3,
                start: Start::Orbit(Orbit {
                    around: "sun".into(),
                    size,
                    stretch: 0.4,
                    ..Orbit::default()
                }),
                climate: Some(Climate {
                    bands: 6,
                    holds: 4.0e5,
                    start: -4.0,
                    ..Climate::default()
                }),
                ..Body::default()
            },
        ])
    }
}

#[test]
fn a_climate_follows_small_steps_through_ice_and_back() {
    let system = freezing();
    let round = TAU * (3.0e7f64.powi(3) / (G * 1.0e22)).sqrt();
    let climate = system.bodies[1].climate.clone().unwrap();
    let mut run = common::run(system);
    let seconds = (round * 2.0 / 50.0).floor() * 50.0;
    let mut flips = 0;
    for _ in 0..40 {
        go(&mut run, seconds / 40.0);
        flips = (run.events())
            .filter(|e| matches!(e.what, What::Ice { .. }))
            .count();
    }
    assert!(flips >= 4, "ice came and went {flips} times");
    // The same light by the plain formula of an orbit.
    let falls = |t: f64| {
        let mean = TAU * t / round;
        let mut e = mean;
        for _ in 0..60 {
            e -= (e - 0.4 * e.sin() - mean) / (1.0 - 0.4 * e.cos());
        }
        let far = 1.0 - 0.4 * e.cos();
        let light = 1361.0 / (far * far);
        // Bands of one area each on a ball that stands upright.
        let part = |x: f64| (x * (1.0 - x * x).max(0.0).sqrt() + x.asin()) / 2.0;
        (0..6)
            .map(|b| {
                let [a, z] = [b, b + 1].map(|k| -1.0 + f64::from(k) / 3.0);
                light * (part(z) - part(a)) / (z - a) / PI
            })
            .collect()
    };
    let want = by_small_steps(&climate, falls, seconds);
    let state = run.climate("home").unwrap();
    for (got, want) in state.warm.iter().zip(&want) {
        // Small steps can be late by one where ice comes.
        assert!((got - want).abs() < 0.02, "{:?} {want:?}", state.warm);
    }
    assert!(state.amiss(&climate) < 1e-2, "{}", state.amiss(&climate));
    // Taking the whole stretch with the ground as it was at first is wrong.
    let wrong = by_small_steps(
        &Climate {
            ice_reflects: climate.reflects,
            ..climate.clone()
        },
        falls,
        seconds,
    );
    assert!((wrong[0] - want[0]).abs() > 1.0);
}

#[test]
fn light_early_or_late_in_a_stretch_is_not_the_same() {
    // The same light in all, before or after half the time.
    let warm = |early: bool| {
        let mut system = flaring();
        system.posts.clear();
        let power = system.bodies[0].star.as_ref().unwrap().power;
        let row = |age: f64, times: f64| Row {
            age,
            power: power * times,
            radius: 1.0,
            heat: 5000.0,
        };
        let phase = |name: &str, a: f64, b: f64, times: f64| Phase {
            name: name.into(),
            rows: vec![row(a, times), row(b, times)],
        };
        let (a, b) = if early { (2.0, 0.5) } else { (0.5, 2.0) };
        system.bodies[0].star.as_mut().unwrap().life = Some(Life {
            age: 0.0,
            phases: vec![phase("a", 0.0, 2000.0, a), phase("b", 2000.0, 4000.0, b)],
            stays: true,
        });
        system.bodies[1].climate = Some(Climate {
            holds: 5.0e3,
            freezes: -300.0,
            thaws: -299.0,
            ..Climate::default()
        });
        system.beat = 4000.0;
        let mut run = common::run(system);
        go(&mut run, 4000.0);
        let state = run.climate("home").unwrap().clone();
        let came: f64 = state.books.iter().map(|b| b.came).sum();
        (state.mean(), came)
    };
    let (early, late) = (warm(true), warm(false));
    assert!((early.1 / late.1 - 1.0).abs() < 1e-9);
    assert!(late.0 > early.0 + 20.0, "{early:?} {late:?}");
}

#[test]
fn a_shadow_on_a_ball_takes_what_it_covers_and_no_more() {
    // A small moon before a small star: a sharp shadow as wide as the moon.
    let mut system = still(0.0, 0.0, 10.0);
    let far = 2.0e6;
    system.posts.clear();
    system.bodies[1].radius = 1.0e6;
    system.bodies.push(Body {
        id: "moon".into(),
        name: "Moon".into(),
        mass: 1.0,
        radius: 2.0e5,
        start: Start::Placed {
            at: [FAR - far, 0.0, 0.0],
            velocity: [0.0; 3],
        },
        ..Body::default()
    });
    let run = common::run({
        let mut run = system.clone();
        run.bodies[1].climate = Some(Climate::default());
        run
    });
    let mut run = run;
    go(&mut run, 1.0);
    let view = run.view().unwrap();
    let now = run.epoch().step * blockloom_celestial::time::PARTS;
    let with: f64 = climate::falls(&view, 1, 9, now)
        .unwrap()
        .iter()
        .sum::<f64>()
        / 9.0;
    // All a ball gets is what its shadow would be wide. Light comes from a
    // point here, so the moon's shadow has grown a little on the way.
    let all = LIGHT / 4.0;
    let grown = 2.0e5 / (FAR - far) * (FAR - 1.0e6);
    let lost = all * (grown / 1.0e6f64).powi(2);
    assert!(((all - with) / lost - 1.0).abs() < 0.05, "{with} {lost}");
}

#[test]
fn a_climate_by_itself_keeps_its_books() {
    let climate = Climate::default();
    let state = State::new(&climate);
    assert_eq!(state.amiss(&climate), 0.0);
    assert_eq!(state.band(-90.0), 0);
    assert_eq!(state.band(90.0), 8);
    let _ = (light::flux(1.0, 1.0), Arc::new(0));
}

/// A star, a big ball and a small one behind it, with a climate on that.
fn behind(ratio: f64, aside: f64, speed: f64) -> System {
    let big = 1.0e4;
    let mut system = still(0.0, 0.0, 1.0e3);
    system.posts.clear();
    system.bodies[1].radius = big / ratio;
    system.bodies[1].climate = Some(Climate::default());
    system.bodies.push(Body {
        id: "moon".into(),
        name: "Moon".into(),
        mass: 1.0,
        radius: big,
        start: Start::Placed {
            at: [FAR - big / ratio - 4.0 * big, 0.0, aside],
            velocity: [0.0, 0.0, speed],
        },
        ..Body::default()
    });
    system
}

#[test]
fn a_small_moon_in_a_wide_shadow_is_dark_all_over() {
    for ratio in [1.2, 3.3, 30.0] {
        let mut run = common::run(behind(ratio, 0.0, 0.0));
        go(&mut run, 1.0);
        let (view, now) = (run.view().unwrap(), run.fine_now());
        let falls = climate::falls(&view, 1, 9, now).unwrap();
        assert!(falls.iter().all(|w| *w < 1e-9), "{ratio}: {falls:?}");
    }
    // Half in it, against rays counted one by one over the whole ball.
    let mut run = common::run(behind(3.3, 1.0e4, 0.0));
    go(&mut run, 1.0);
    let (view, now) = (run.view().unwrap(), run.fine_now());
    let falls = climate::falls(&view, 1, 9, now).unwrap();
    let (home, n) = (view.spot(1, now).unwrap(), 450);
    let mut want = [0.0; 9];
    for i in 0..n {
        for j in 0..n {
            let [y, z] = [i, j].map(|k| (f64::from(k) + 0.5) / f64::from(n) * 2.0 - 1.0);
            if y * y + z * z >= 1.0 {
                continue;
            }
            let way = DVec3::new(-(1.0 - y * y - z * z).sqrt(), y, z);
            let here = home.at.offset(way * home.radius).unwrap();
            let got = light::at_place(&view, &here, None, Some(1), now).unwrap()[0];
            let band = (((y + 1.0) * 4.5) as usize).min(8);
            want[band] += got * 4.0 / f64::from(n * n) * 9.0 / (4.0 * PI);
        }
    }
    for (got, want) in falls.iter().zip(want) {
        assert!((got - want).abs() < LIGHT * 0.007, "{falls:?} {want}");
    }
    let [got, want] = [falls.iter().sum::<f64>(), want.iter().sum()];
    assert!((got / want - 1.0).abs() < 0.005, "{got} {want}");
}

#[test]
fn a_shadow_that_races_by_takes_what_it_should_from_a_climate() {
    for (ratio, speed, beat) in [(0.2, 500.0, 2000.0), (3.3, 500.0, 400.0), (0.2, 60.0, 10.0)] {
        let long = 4.0 * (1.0e4 + 1.0e4 / ratio) / speed;
        let mut system = behind(ratio, -speed * long * 0.5, speed);
        system.beat = beat;
        let mut run = common::run(system.clone());
        // The same by looking ten thousand times.
        let (mut sum, looks) = (0.0, 10_000);
        let step = (long * 1200.0) as i64 / looks;
        for _ in 0..looks {
            run.go(step, PLENTY);
            let falls = climate::falls(&run.view().unwrap(), 1, 9, run.fine_now()).unwrap();
            sum += falls.iter().sum::<f64>() * step as f64 / 1200.0;
        }
        let mut run = common::run(system);
        let seconds = (step * looks) as f64 / 1200.0;
        go(&mut run, (seconds / beat).ceil() * beat);
        let state = run.climate("home").unwrap();
        let came: f64 = state.books.iter().map(|b| b.came).sum();
        // Nothing is before the star after it has gone by.
        let clear = LIGHT / 4.0 * 9.0;
        let lost = clear * seconds - sum;
        let got = clear * run.epoch().seconds() - came;
        assert!(lost > clear * 0.1, "{lost}");
        assert!(
            (got / lost - 1.0).abs() < 0.01,
            "{ratio} {speed}: {got} {lost}"
        );
    }
}

#[test]
fn a_long_beat_is_paid_for_in_parts_and_comes_to_the_same() {
    let mut system = freezing();
    system.beat = 3600.0;
    system.posts = vec![Post {
        id: "p".into(),
        name: "P".into(),
        body: "home".into(),
        at: [10.0, 0.0],
    }];
    let mut whole = common::run(system.clone());
    go(&mut whole, 3600.0);
    let mut slow = common::run(system);
    let mut calls = 0;
    while slow.epoch().seconds() < 3600.0 {
        let left = 3600 * 1200 - slow.epoch().step;
        let went = slow.go(left, 2_000);
        // One more thing than it had room for, and no more.
        assert!(went.work < 400_000, "{went:?}");
        calls += 1;
        assert!(calls < 100_000);
    }
    assert!(calls > 20, "{calls}");
    assert_eq!(slow.beats(), whole.beats());
    assert_eq!(slow.climate("home"), whole.climate("home"));
}

#[test]
fn a_star_that_swallows_something_shines_and_shades_as_large_as_it_got() {
    let mut system = still(0.0, 0.0, 1.0e4);
    system.touch = Touch::Merge;
    system.bodies[0].mass = 1.0e20;
    let power = system.bodies[0].star.as_ref().unwrap().power;
    let row = |age: f64, radius: f64| Row {
        age,
        power,
        radius,
        heat: 5000.0,
    };
    system.bodies[0].star.as_mut().unwrap().life = Some(Life {
        age: 0.0,
        phases: vec![Phase {
            name: "a".into(),
            rows: vec![row(0.0, 1.0e4), row(100.0, 2.0e4), row(1.0e4, 2.0e4)],
        }],
        stays: true,
    });
    system.bodies.push(Body {
        id: "rock".into(),
        name: "Rock".into(),
        mass: 1.0e19,
        radius: 1.0e4,
        start: Start::Placed {
            at: [0.0, 0.0, 3.0e5],
            velocity: [0.0; 3],
        },
        ..Body::default()
    });
    let mut run = common::run(system);
    while !run.events().any(|e| matches!(e.what, What::Merged(_))) {
        go(&mut run, 10.0);
        assert!(run.epoch().seconds() < 1.0e4);
    }
    // Both as they were when they met, in one: a star of twice its size.
    let want = (2.0e4f64.powi(3) + 1.0e4f64.powi(3)).cbrt();
    let spot = run.view().unwrap().spot(0, run.fine_now()).unwrap();
    let solid = (run.present().iter())
        .find(|(e, _)| e.body.id == "sun")
        .map(|(_, m)| m.radius)
        .unwrap();
    for radius in [spot.radius, spot.shine.unwrap().radius, solid] {
        assert!((radius / want - 1.0).abs() < 1e-12, "{radius} {want}");
    }
    // And still so after it was put away.
    let kept = serde_json::to_string(&run.keep()).unwrap();
    let mut again = blockloom_celestial::Run::restore(
        run.system().clone(),
        Vec::new(),
        serde_json::from_str(&kept).unwrap(),
    )
    .unwrap();
    go(&mut again, 100.0);
    go(&mut run, 100.0);
    assert_eq!(again.fingerprint(), run.fingerprint());
}

#[test]
fn a_post_whose_body_is_gone_tells_no_warmth() {
    let mut system = freezing();
    system.beat = 10.0;
    system.posts = vec![Post {
        id: "p".into(),
        name: "P".into(),
        body: "home".into(),
        at: [10.0, 0.0],
    }];
    let mut run = common::run(system);
    go(&mut run, 20.0);
    assert!(run.beats().back().unwrap().warm.contains_key("p"));
    let gone = Command {
        from: "test".into(),
        number: 1,
        seen: None,
        change: Change::Remove {
            body: "home".into(),
        },
    };
    run.command(&gone).unwrap();
    go(&mut run, 10.0);
    let beat = run.beats().back().unwrap();
    assert_eq!((beat.number, beat.posts["p"]), (3, Got::default()));
    assert!(beat.warm.is_empty());
}

#[test]
fn ice_that_would_come_and_go_without_end_is_refused() {
    let mut system = freezing();
    let climate = system.bodies[1].climate.as_mut().unwrap();
    (climate.reflects, climate.ice_reflects) = (0.4, 0.1);
    (climate.freezes, climate.thaws) = (0.0, 0.0);
    let why = blockloom_celestial::Run::new(Arc::new(system.clone()), Vec::new()).unwrap_err();
    assert!(why.contains("thaw at least 0.1 degrees warmer"), "{why}");
    system.bodies[1].climate.as_mut().unwrap().thaws = 0.5;
    go(&mut common::run(system), 1.0);
}

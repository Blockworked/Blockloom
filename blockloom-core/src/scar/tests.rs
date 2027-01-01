use super::*;

const DEG: f64 = std::f64::consts::PI / 180.0;

/// What study 554's own probe (`scar.mjs`) prints. Nothing here made it.
fn study() -> serde_json::Value {
    serde_json::from_str(include_str!("study-554.json")).unwrap()
}

fn even(extent: f64) -> Cap {
    Cap {
        extent: extent * DEG,
        falloff: 0.0,
    }
}

const UNIT: Ball = Ball {
    center: DVec3::ZERO,
    radius: 1.0,
};

/// So far off that the rays run side by side.
const FAR: f64 = 1.0e6;

fn share(ball: Ball, cap: Cap, angle: f64, distance: f64) -> f64 {
    let towards = DVec3::new((angle * DEG).sin(), 0.0, (angle * DEG).cos());
    let eye = ball.center + DVec3::Z * distance;
    arriving(ball, cap, towards, eye, &[]).lux / face_on(ball, cap, eye)
}

#[test]
fn the_far_sum_matches_the_study() {
    let study = study();
    for sample in study["samples"].as_array().unwrap() {
        let angle = sample["deg"].as_f64().unwrap();
        let area = sample["area"].as_f64().unwrap();
        let disk = sample["disk"].as_f64().unwrap();
        let far = far_share(even(12.0), angle * DEG, 2048);
        assert!((far - area).abs() < 1e-8, "{angle}: {far} {area}");
        assert!((far - disk).abs() < 1e-4, "{angle}: {far} {disk}");
        // The sum a game runs, from a great distance.
        let game = share(UNIT, even(12.0), angle, FAR);
        assert!((game - area).abs() < 0.001, "{angle}: {game} {area}");
    }
}

#[test]
fn a_scar_centred_on_the_limb_keeps_its_crescent() {
    let limb = study()["limb"].as_f64().unwrap();
    let a = 12.0 * DEG;
    let exact = (a - a.sin() * a.cos()) / (std::f64::consts::PI * a.sin().powi(2));
    assert!((limb - exact).abs() < 1e-12);
    let game = share(UNIT, even(12.0), 90.0, FAR);
    assert!((game - 0.0447).abs() < 0.001, "{game}");
}

#[test]
fn every_angle_stays_inside_the_studys_error_and_leaks_nothing() {
    let (mut worst, mut leak, mut jump, mut last) = (0.0f64, 0.0f64, 0.0f64, 1.0f64);
    for i in 0..=720 {
        let angle = f64::from(i) * 0.25;
        let game = share(UNIT, even(12.0), angle, FAR);
        let truth = far_share(even(12.0), angle * DEG, 2048);
        worst = worst.max((game - truth).abs());
        if angle >= 102.0 {
            leak = leak.max(game);
        }
        jump = jump.max((last - game).abs());
        last = game;
    }
    println!("worst {worst:.6}, leak {leak:.6}, biggest quarter degree {jump:.6}");
    assert!(worst <= 0.005, "{worst}");
    assert!(leak <= 0.001, "{leak}");
    assert!(jump < 0.01, "{jump}");
}

#[test]
fn two_witnesses_see_the_studys_turn() {
    // One half-life a turn: the disappearance is not the cooling.
    let scar = ImpactScar {
        period: 360.0,
        half_life: 360.0,
        ..Default::default()
    };
    for row in study()["tape"].as_array().unwrap() {
        let clock = row[0].as_f64().unwrap();
        // The scar starts at the front, -Z, and one witness stands there.
        let turn = glam::DQuat::from_rotation_y(scar.turned(clock).to_radians());
        let towards = turn * DVec3::from(scar.local().map(f64::from));
        for (side, want) in [(-DVec3::Z, &row[1]), (DVec3::Z, &row[2])] {
            let eye = side * FAR;
            let seen = arriving(UNIT, scar.cap(), towards, eye, &[]).lux
                / face_on(UNIT, scar.cap(), eye)
                * scar.heat(clock);
            let want = want.as_f64().unwrap();
            assert!((seen - want).abs() < 0.001, "{clock}: {seen} {want}");
        }
    }
}

/// The same light by looking: rays through a fine grid over the body's disk,
/// with no scar coordinates in it.
fn by_looking(ball: Ball, cap: Cap, towards: DVec3, eye: DVec3, blocker: Option<Ball>) -> f64 {
    let middle = ball.center - eye;
    let axis = middle.normalize();
    let side = axis.any_orthonormal_vector();
    let up = axis.cross(side);
    let half = (ball.radius / middle.length()).asin().tan();
    let n = 1500;
    let step = 2.0 * half / f64::from(n);
    let hit = |way: DVec3, ball: Ball| {
        let to = ball.center - eye;
        let along = to.dot(way);
        let gap = ball.radius.powi(2) - (to - way * along).length_squared();
        (gap > 0.0 && along > 0.0).then(|| along - gap.sqrt())
    };
    let mut light = DVec3::ZERO;
    for i in 0..n {
        for k in 0..n {
            let x = (f64::from(i) + 0.5) * step - half;
            let y = (f64::from(k) + 0.5) * step - half;
            let ray = axis + side * x + up * y;
            let long = ray.length();
            let way = ray / long;
            let Some(t) = hit(way, ball) else { continue };
            if blocker.and_then(|b| hit(way, b)).is_some_and(|b| b < t) {
                continue;
            }
            let normal = (eye + way * t - ball.center) / ball.radius;
            let angle = normal.dot(towards).clamp(-1.0, 1.0).acos();
            light += way * cap.glow(angle) * step * step / long.powi(3);
        }
    }
    light.length()
}

#[test]
fn near_scars_light_by_what_is_seen_of_them() {
    let ball = Ball {
        center: DVec3::new(10.0, 300.0, -800.0),
        radius: 62.0,
    };
    let dim = Cap {
        extent: 20.0 * DEG,
        falloff: 0.7,
    };
    for (cap, distance) in [(even(12.0), 854.0), (dim, 854.0), (even(12.0), 140.0)] {
        let out = (-ball.center).normalize();
        let eye = ball.center + out * distance;
        let full = by_looking(ball, cap, out, eye, None);
        for angle in [0.0, 40.0, 70.0, 84.0, 90.0, 96.0] {
            let side = out.any_orthonormal_vector();
            let towards = out * (angle * DEG).cos() + side * (angle * DEG).sin();
            let looked = by_looking(ball, cap, towards, eye, None) / full;
            let summed = arriving(ball, cap, towards, eye, &[]).lux / full;
            assert!(
                (looked - summed).abs() < 0.002,
                "{distance} m, {angle}: {looked} {summed}"
            );
        }
    }
}

#[test]
fn a_body_in_the_way_hides_only_what_it_covers() {
    let ball = Ball {
        center: DVec3::new(0.0, 0.0, -1000.0),
        radius: 60.0,
    };
    let cap = even(12.0);
    let full = by_looking(ball, cap, DVec3::Z, DVec3::ZERO, None);
    for (x, radius) in [(40.0, 10.0), (9.0, 8.0), (4.0, 4.0), (0.0, 20.0)] {
        let other = Ball {
            center: DVec3::new(x, 0.0, -600.0),
            radius,
        };
        let looked = by_looking(ball, cap, DVec3::Z, DVec3::ZERO, Some(other)) / full;
        let summed = arriving(ball, cap, DVec3::Z, DVec3::ZERO, &[other]).lux / full;
        assert!((looked - summed).abs() < 0.01, "{x}: {looked} {summed}");
    }
    // Apart, in part, in front and all of it.
    let at = |x: f64, radius: f64| {
        let other = Ball {
            center: DVec3::new(x, 0.0, -600.0),
            radius,
        };
        arriving(ball, cap, DVec3::Z, DVec3::ZERO, &[other]).lux / full
    };
    assert!(at(40.0, 10.0) > 0.999);
    assert!(at(0.0, 20.0) == 0.0);
    // One behind it hides nothing.
    let behind = Ball {
        center: DVec3::new(0.0, 0.0, -2000.0),
        radius: 300.0,
    };
    let lit = arriving(ball, cap, DVec3::Z, DVec3::ZERO, &[behind]).lux / full;
    assert!(lit > 0.999, "{lit}");
}

#[test]
fn poles_and_the_back_seam_are_places_like_any_other() {
    for (latitude, longitude) in [(90.0, 0.0), (-90.0, 77.0), (0.0, 180.0), (0.0, -180.0)] {
        let scar = ImpactScar {
            latitude,
            longitude,
            ..Default::default()
        };
        let towards = DVec3::from(scar.local().map(f64::from)).normalize();
        let eye = towards * FAR;
        let share =
            arriving(UNIT, scar.cap(), towards, eye, &[]).lux / face_on(UNIT, scar.cap(), eye);
        assert!((share - 1.0).abs() < 1e-3);
    }
    let seam = |longitude: f32| {
        let scar = ImpactScar {
            longitude,
            ..Default::default()
        };
        DVec3::from(scar.local().map(f64::from))
    };
    assert!((seam(180.0) - seam(-180.0)).length() < 1e-5);
}

#[test]
fn it_hits_once_and_cools_by_the_clock_alone() {
    let scar = ImpactScar {
        impact_at: 50.0,
        half_life: 100.0,
        ..Default::default()
    };
    assert_eq!(scar.heat(49.9), 0.0);
    assert!(!scar.formed(49.9));
    assert_eq!(scar.heat(50.0), 1.0);
    assert!((scar.heat(150.0) - 0.5).abs() < 1e-12);
    // A jump lands where waiting would have.
    let mut clock = 0.0;
    for _ in 0..60 * 150 {
        clock += 1.0 / 60.0;
    }
    assert!((scar.heat(clock) - scar.heat(150.0)).abs() < 1e-9);
    // Cold is cold, and the crater stays.
    assert_eq!(scar.heat(1.0e5), 0.0);
    assert!(scar.formed(1.0e5));
    let never = ImpactScar {
        half_life: 0.0,
        ..scar
    };
    assert_eq!(never.heat(1.0e9), 1.0);
}

#[test]
fn a_turn_later_it_stands_where_it_stood() {
    let scar = ImpactScar {
        period: 180.0,
        phase: 20.0,
        ..Default::default()
    };
    assert!((scar.turned(0.0) - 20.0).abs() < 1e-9);
    assert!((scar.turned(45.0) - 110.0).abs() < 1e-9);
    for clock in [0.0, 33.3, 170.0] {
        let later = scar.turned(clock + 180.0);
        assert!((scar.turned(clock) - later).abs() < 1e-9);
        assert!((scar.heat(clock + 180.0) / scar.heat(clock) - 0.5).abs() < 1e-9);
    }
    let back = ImpactScar {
        period: -180.0,
        phase: 0.0,
        ..scar.clone()
    };
    assert!((back.turned(45.0) - 270.0).abs() < 1e-9);
    let still = ImpactScar {
        period: 0.0,
        ..scar
    };
    assert_eq!(still.turned(1234.0), 20.0);
}

#[test]
fn bad_numbers_come_back_into_range() {
    let mut scar = ImpactScar {
        period: f32::NAN,
        latitude: 200.0,
        longitude: 270.0,
        extent: 0.0,
        radiance: -1.0,
        half_life: f32::INFINITY,
        relief: 9.0,
        light_boost: -3.0,
        ..Default::default()
    };
    scar.normalize();
    assert_eq!(
        (scar.period, scar.latitude, scar.longitude),
        (180.0, 90.0, -90.0)
    );
    assert_eq!(
        (scar.extent, scar.radiance, scar.half_life),
        (0.5, 0.0, 180.0)
    );
    assert_eq!((scar.relief, scar.light_boost), (1.0, 0.0));
    let json = serde_json::to_string(&scar).unwrap();
    assert_eq!(serde_json::from_str::<ImpactScar>(&json).unwrap(), scar);
    assert_eq!(
        serde_json::from_str::<ImpactScar>("{}").unwrap(),
        ImpactScar::default()
    );
}

#[test]
fn facing_straight_on_it_comes_straight_on() {
    // Single precision leaves a direction a hair off unit length.
    let ball = Ball {
        center: DVec3::new(3.0, 450.0, -780.0),
        radius: 190.0,
    };
    let out = (-ball.center).normalize();
    let rough = out.as_vec3().as_dvec3() * (1.0 + 4e-8);
    let light = arriving(ball, even(12.0), rough, DVec3::ZERO, &[]);
    let full = by_looking(ball, even(12.0), out, DVec3::ZERO, None);
    assert!(light.towards.dot(-out) > 1.0 - 1e-9, "{:?}", light.towards);
    assert!(
        (light.lux / full - 1.0).abs() < 2e-3,
        "{}",
        light.lux / full
    );
}

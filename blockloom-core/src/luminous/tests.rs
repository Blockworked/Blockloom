use super::*;

const DEG: f64 = std::f64::consts::PI / 180.0;

/// What study 554's own probe (`scar.mjs`) prints. Nothing here made it.
fn study() -> serde_json::Value {
    serde_json::from_str(include_str!("study-554.json")).unwrap()
}

fn spot(extent: f64, falloff: f64) -> Shape {
    Shape::of(&event(extent as f32, falloff as f32))
}

fn event(extent: f32, falloff: f32) -> GlowEvent {
    GlowEvent {
        strokes: vec![line(&[[0.0, 0.0]], extent)],
        falloff,
        ..Default::default()
    }
}

fn line(points: &[[f32; 2]], width: f32) -> Stroke {
    Stroke {
        points: points.to_vec(),
        width,
        ..Default::default()
    }
}

/// A ball of `radius` at `center`, turned so that its front faces `towards`.
fn facing(center: DVec3, radius: f64, towards: DVec3) -> BodyFrame {
    BodyFrame {
        id: "moon".into(),
        center,
        radius,
        rotation: DQuat::from_rotation_arc(DVec3::NEG_Z, towards.normalize()),
        seconds: 0.0,
    }
}

/// So far off that the rays run side by side.
const FAR: f64 = 1.0e6;

fn share(shape: &Shape, angle: f64, distance: f64) -> f64 {
    let towards = DVec3::new((angle * DEG).sin(), 0.0, (angle * DEG).cos());
    let body = facing(DVec3::ZERO, 1.0, towards);
    let eye = DVec3::Z * distance;
    arriving(&body, shape, eye, &[]).lux / face_on(&body, shape, eye)
}

#[test]
fn the_far_sum_matches_the_study() {
    let study = study();
    let shape = spot(12.0, 0.0);
    for sample in study["samples"].as_array().unwrap() {
        let angle = sample["deg"].as_f64().unwrap();
        let area = sample["area"].as_f64().unwrap();
        let disk = sample["disk"].as_f64().unwrap();
        let far = far_share(12.0 * DEG, 0.0, angle * DEG, 2048);
        assert!((far - area).abs() < 1e-8, "{angle}: {far} {area}");
        assert!((far - disk).abs() < 1e-4, "{angle}: {far} {disk}");
        // The sum a game runs, from a great distance.
        let game = share(&shape, angle, FAR);
        assert!((game - area).abs() < 0.001, "{angle}: {game} {area}");
    }
}

#[test]
fn a_scar_centred_on_the_limb_keeps_its_crescent() {
    let limb = study()["limb"].as_f64().unwrap();
    let a = 12.0 * DEG;
    let exact = (a - a.sin() * a.cos()) / (std::f64::consts::PI * a.sin().powi(2));
    assert!((limb - exact).abs() < 1e-12);
    let game = share(&spot(12.0, 0.0), 90.0, FAR);
    assert!((game - 0.0447).abs() < 0.001, "{game}");
}

#[test]
fn every_angle_stays_inside_the_studys_error_and_leaks_nothing() {
    let shape = spot(12.0, 0.0);
    let (mut worst, mut leak, mut jump, mut last) = (0.0f64, 0.0f64, 0.0f64, 1.0f64);
    for i in 0..=720 {
        let angle = f64::from(i) * 0.25;
        let game = share(&shape, angle, FAR);
        let truth = far_share(12.0 * DEG, 0.0, angle * DEG, 2048);
        worst = worst.max((game - truth).abs());
        if angle >= 102.0 {
            leak = leak.max(game);
        }
        jump = jump.max((last - game).abs());
        last = game;
    }
    println!("worst {worst:.6}, leak {leak:.6}, biggest quarter degree {jump:.6}");
    assert!(worst <= 0.005, "{worst}");
    assert!(leak == 0.0, "{leak}");
    assert!(jump < 0.01, "{jump}");
}

#[test]
fn two_witnesses_see_the_studys_turn() {
    // One half-life a turn: the disappearance is not the cooling.
    let body = LuminousBody {
        period: 360.0,
        events: vec![GlowEvent {
            half_life: 360.0,
            ..event(12.0, 0.0)
        }],
        ..Default::default()
    };
    let shape = Shape::of(&body.events[0]);
    for row in study()["tape"].as_array().unwrap() {
        let clock = row[0].as_f64().unwrap();
        // The scar starts at the front, -Z, and one witness stands there.
        let frame = BodyFrame {
            rotation: DQuat::from_rotation_y(body.turned(clock).unwrap().to_radians()),
            ..facing(DVec3::ZERO, 1.0, DVec3::NEG_Z)
        };
        for (side, want) in [(-DVec3::Z, &row[1]), (DVec3::Z, &row[2])] {
            let eye = side * FAR;
            let seen = arriving(&frame, &shape, eye, &[]).lux / face_on(&frame, &shape, eye)
                * body.events[0].curve(clock);
            let want = want.as_f64().unwrap();
            assert!((seen - want).abs() < 0.001, "{clock}: {seen} {want}");
        }
    }
}

/// The same light by looking: rays through a fine grid over the body's disk,
/// which know nothing of the patches.
fn by_looking(body: &BodyFrame, region: &Region, eye: DVec3, blocker: Option<Ball>) -> f64 {
    let ball = body.ball();
    let inward = body.rotation.inverse();
    let middle = ball.center - eye;
    let axis = middle.normalize();
    let side = axis.any_orthonormal_vector();
    let up = axis.cross(side);
    let half = (ball.radius / middle.length()).asin().tan();
    let n = 1200;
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
            let normal = inward * ((eye + way * t - ball.center) / ball.radius);
            light += way * region.glow(region.near(normal)) * step * step / long.powi(3);
        }
    }
    light.length()
}

#[test]
fn near_glows_light_by_what_is_seen_of_them() {
    let center = DVec3::new(10.0, 300.0, -800.0);
    for (shape, distance) in [
        (spot(12.0, 0.0), 854.0),
        (spot(20.0, 0.7), 854.0),
        (spot(12.0, 0.0), 140.0),
    ] {
        let out = (-center).normalize();
        let eye = center + out * distance;
        let full = by_looking(&facing(center, 62.0, out), &shape.region, eye, None);
        for angle in [0.0, 40.0, 70.0, 84.0, 90.0, 96.0] {
            let side = out.any_orthonormal_vector();
            let towards = out * (angle * DEG).cos() + side * (angle * DEG).sin();
            let body = facing(center, 62.0, towards);
            let looked = by_looking(&body, &shape.region, eye, None) / full;
            let summed = arriving(&body, &shape, eye, &[]).lux / full;
            assert!(
                (looked - summed).abs() < 0.003,
                "{distance} m, {angle}: {looked} {summed}"
            );
        }
    }
}

/// A winding crack, thin at its ends, with a bite taken out.
fn fissure() -> GlowEvent {
    GlowEvent {
        strokes: vec![
            Stroke {
                taper: 0.7,
                ..line(
                    &[
                        [-20.0, -35.0],
                        [-4.0, -18.0],
                        [3.0, 2.0],
                        [17.0, 12.0],
                        [14.0, 34.0],
                    ],
                    3.0,
                )
            },
            line(&[[3.0, 2.0], [-15.0, 14.0]], 1.8),
            Stroke {
                erase: true,
                ..line(&[[10.0, 7.0]], 3.0)
            },
        ],
        ragged: 0.6,
        falloff: 0.5,
        ..Default::default()
    }
}

#[test]
fn a_winding_crack_lights_by_what_is_seen_of_it() {
    let shape = Shape::of(&fissure());
    let eye = DVec3::new(0.0, 0.0, 900.0);
    let out = DVec3::Z;
    let full = by_looking(&facing(DVec3::ZERO, 60.0, out), &shape.region, eye, None);
    let mut worst = 0.0f64;
    for angle in (0..=140).step_by(20) {
        let towards = DQuat::from_rotation_y(f64::from(angle) * DEG) * out;
        let body = facing(DVec3::ZERO, 60.0, towards);
        let looked = by_looking(&body, &shape.region, eye, None) / full;
        let summed = arriving(&body, &shape, eye, &[]).lux / full;
        worst = worst.max((looked - summed).abs());
        if looked == 0.0 {
            assert_eq!(summed, 0.0, "{angle}");
        }
    }
    println!("{} patches, worst {worst:.5}", shape.patches.len());
    assert!(worst <= 0.005, "{worst}");
}

#[test]
fn a_crack_is_as_big_as_it_is_drawn() {
    // Along a great circle, where the band has an exact size.
    let long = 50.0 * DEG;
    for width in [0.5, 2.0, 8.0] {
        let shape = Shape::of(&GlowEvent {
            strokes: vec![line(&[[0.0, -25.0], [0.0, 5.0], [0.0, 25.0]], width)],
            ..Default::default()
        });
        let half = f64::from(width) * DEG;
        let exact = 2.0 * long * half.sin() + std::f64::consts::TAU * (1.0 - half.cos());
        let area: f64 = shape.patches.iter().map(|p| p.weight).sum();
        assert!(
            (area / exact - 1.0).abs() < 0.005,
            "{width}: {area} {exact}"
        );
    }
}

#[test]
fn nothing_glows_past_its_edge() {
    for event in [fissure(), event(12.0, 0.0), event(0.2, 0.0)] {
        let shape = Shape::of(&event);
        for patch in &shape.patches {
            let near = shape.region.near(patch.normal);
            assert!(near.edge < 1e-9, "{}", near.edge);
            let off = patch.normal.dot(shape.region.middle).clamp(-1.0, 1.0);
            assert!(off.acos() <= shape.region.reach + 1e-9);
        }
    }
}

#[test]
fn the_picture_says_what_the_region_does() {
    for event in [fissure(), event(12.0, 0.3)] {
        let region = Region::of(&event);
        let width = region.picture_width();
        let picture = region.picture(width);
        let height = width / 2;
        let (mut worst, mut seen) = (0.0f64, 0);
        for lat in (-400..=400).step_by(7) {
            for lon in (-600..=600).step_by(7) {
                let at = [lat as f32 / 10.0, lon as f32 / 10.0];
                let near = region.near(place(at));
                if near.edge.abs() > region.thin {
                    continue;
                }
                let x = ((at[1] / 360.0 + 0.5) * width as f32) as usize;
                let y = ((0.5 - at[0] / 180.0) * height as f32) as usize;
                let drawn = picture[y * width + x];
                worst = worst.max((f64::from(drawn[0]) - near.edge).abs());
                seen += 1;
            }
        }
        // Within the pixel it was read from.
        let pixel = std::f64::consts::TAU / width as f64;
        assert!(seen > 100 && worst < pixel * 2.0, "{seen}: {worst} {pixel}");
    }
}

#[test]
fn a_body_in_the_way_hides_only_what_it_covers() {
    let center = DVec3::new(0.0, 0.0, -1000.0);
    let body = facing(center, 60.0, DVec3::Z);
    let shape = spot(12.0, 0.0);
    let full = by_looking(&body, &shape.region, DVec3::ZERO, None);
    let other = |x: f64, z: f64, radius: f64| Ball {
        center: DVec3::new(x, 0.0, z),
        radius,
    };
    for (x, radius) in [(40.0, 10.0), (9.0, 8.0), (4.0, 4.0), (0.0, 20.0)] {
        let other = other(x, -600.0, radius);
        let looked = by_looking(&body, &shape.region, DVec3::ZERO, Some(other)) / full;
        let summed = arriving(&body, &shape, DVec3::ZERO, &[other]).lux / full;
        assert!((looked - summed).abs() < 0.01, "{x}: {looked} {summed}");
    }
    // Apart, in part, in front and all of it.
    let at = |other: Ball| arriving(&body, &shape, DVec3::ZERO, &[other]).lux / full;
    assert!(at(other(40.0, -600.0, 10.0)) > 0.998);
    assert_eq!(at(other(0.0, -600.0, 20.0)), 0.0);
    // One behind it hides nothing.
    assert!(at(other(0.0, -2000.0, 300.0)) > 0.998);
}

#[test]
fn poles_and_the_back_seam_are_places_like_any_other() {
    for at in [
        [90.0, 0.0],
        [-90.0, 77.0],
        [0.0, 180.0],
        [0.0, -180.0],
        [35.0, 120.0],
    ] {
        let shape = Shape::of(&GlowEvent {
            strokes: vec![line(&[at], 12.0)],
            ..Default::default()
        });
        let body = facing(DVec3::ZERO, 1.0, DVec3::NEG_Z);
        let eye = place(at) * FAR;
        let share = arriving(&body, &shape, eye, &[]).lux / face_on(&body, &shape, eye);
        assert!((share - 1.0).abs() < 1e-3);
        let back = whereabouts(place(at));
        assert!((place(back) - place(at)).length() < 1e-5, "{at:?} {back:?}");
    }
    assert!((place([0.0, 180.0]) - place([0.0, -180.0])).length() < 1e-5);
    // East is the way it turns.
    let turned = DQuat::from_rotation_y(0.1) * place([0.0, 0.0]);
    assert!(whereabouts(turned)[1] > 5.0);
}

fn body(event: GlowEvent) -> LuminousBody {
    let mut body = LuminousBody {
        events: vec![event],
        ..Default::default()
    };
    body.normalize();
    body
}

#[test]
fn it_hits_once_and_cools_by_the_clock_alone() {
    let body = body(GlowEvent {
        at: 50.0,
        half_life: 100.0,
        ..Default::default()
    });
    let event = &body.events[0];
    let at = |clock: f64| {
        let mut history = History {
            clock,
            ..Default::default()
        };
        history.reach("moon", &body);
        (history.heat("moon", event), history.marked("moon", event))
    };
    assert_eq!(at(49.9), (0.0, 0.0));
    assert_eq!(at(50.0), (1.0, 1.0));
    // A jump lands where waiting would have.
    let mut history = History::default();
    let mut told = 0;
    for _ in 0..60 * 150 {
        history.clock += 1.0 / 60.0;
        told += usize::from(history.reach("moon", &body));
    }
    assert_eq!(told, 1);
    assert!((history.heat("moon", event) - 0.5).abs() < 1e-3);
    assert!((at(history.clock).0 - history.heat("moon", event)).abs() < 1e-12);
    // Cold is cold, and the crater stays.
    assert_eq!(at(1.0e5), (0.0, 1.0));
    // Back before it, it has not happened; on again, it happens there.
    history.clock = 10.0;
    assert!(!history.reach("moon", &body));
    assert_eq!(history.heat("moon", event), 0.0);
    assert_eq!(history.marked("moon", event), 0.0);
    history.clock = 50.0;
    assert_eq!(history.heat("moon", event), 1.0);
}

#[test]
fn one_on_cue_waits_and_can_start_again() {
    let body = body(GlowEvent {
        on_cue: true,
        rise: 10.0,
        half_life: 20.0,
        ..Default::default()
    });
    let event = &body.events[0];
    let mut history = History {
        clock: 500.0,
        ..Default::default()
    };
    assert!(!history.reach("moon", &body));
    assert_eq!(history.marked("moon", event), 0.0);
    history.start("moon", event);
    history.clock = 505.0;
    assert_eq!(history.heat("moon", event), 0.5);
    assert_eq!(history.marked("moon", event), 0.5);
    history.clock = 530.0;
    assert_eq!(history.heat("moon", event), 0.5);
    // Again, and never dimmer for it.
    history.start("moon", event);
    assert_eq!(history.heat("moon", event), 0.5);
    history.clock = 540.0;
    assert_eq!(history.heat("moon", event), 1.0);
    let kept: History = serde_json::from_str(&serde_json::to_string(&history).unwrap()).unwrap();
    assert_eq!(kept, history);
    history.forget("moon", Some("glow1"));
    assert_eq!(history.heat("moon", event), 0.0);
    assert!(history.started.is_empty());
}

#[test]
fn a_drawn_cooling_curve_is_followed() {
    let event = GlowEvent {
        rise: 10.0,
        cooling: vec![[10.0, 0.6], [30.0, 0.8], [50.0, 0.0]],
        ..Default::default()
    };
    for (age, want) in [
        (-1.0, 0.0),
        (5.0, 0.5),
        (10.0, 1.0),
        (15.0, 0.8),
        (20.0, 0.6),
        (30.0, 0.7),
        (50.0, 0.4),
        (60.0, 0.0),
        (1e6, 0.0),
    ] {
        assert!((event.curve(age) - want).abs() < 1e-6, "{age}");
    }
    let never = GlowEvent {
        half_life: 0.0,
        ..Default::default()
    };
    assert_eq!(never.curve(1.0e9), 1.0);
}

#[test]
fn a_turn_later_it_stands_where_it_stood() {
    let body = LuminousBody {
        period: 180.0,
        phase: 20.0,
        ..Default::default()
    };
    let turned = |clock| body.turned(clock).unwrap();
    assert!((turned(0.0) - 20.0).abs() < 1e-9);
    assert!((turned(45.0) - 110.0).abs() < 1e-9);
    for clock in [0.0, 33.3, 170.0] {
        assert!((turned(clock) - turned(clock + 180.0)).abs() < 1e-9);
    }
    let back = LuminousBody {
        period: -180.0,
        phase: 0.0,
        ..Default::default()
    };
    assert!((back.turned(45.0).unwrap() - 270.0).abs() < 1e-9);
    // Whatever else moves it does.
    let still = LuminousBody {
        period: 0.0,
        ..body
    };
    assert_eq!(still.turned(1234.0), None);
}

#[test]
fn bad_numbers_come_back_into_range() {
    let mut body = LuminousBody {
        period: f32::NAN,
        events: vec![
            GlowEvent {
                strokes: vec![
                    line(&[[200.0, 270.0], [f32::NAN, 0.0]], 0.0),
                    line(&[], 5.0),
                ],
                nits: -1.0,
                half_life: f32::INFINITY,
                light_boost: -3.0,
                cooling: vec![[9.0, 2.0], [3.0, -1.0]],
                ..Default::default()
            };
            10
        ],
        ..Default::default()
    };
    body.normalize();
    assert_eq!((body.period, body.events.len()), (180.0, EVENTS));
    let event = &body.events[0];
    assert_eq!(event.strokes.len(), 1);
    assert_eq!(event.strokes[0].points, [[90.0, -90.0]]);
    assert_eq!(event.strokes[0].width, 0.2);
    assert_eq!(
        (event.nits, event.half_life, event.light_boost),
        (0.0, 180.0, 0.0)
    );
    assert_eq!(event.cooling, [[3.0, 0.0], [9.0, 1.0]]);
    let ids: std::collections::BTreeSet<_> = body.events.iter().map(|e| &e.id).collect();
    assert_eq!(ids.len(), EVENTS);
    let json = serde_json::to_string(&body).unwrap();
    assert_eq!(serde_json::from_str::<LuminousBody>(&json).unwrap(), body);
    assert_eq!(
        serde_json::from_str::<LuminousBody>("{}").unwrap(),
        LuminousBody::default()
    );
    // Nothing drawn gives nothing off.
    let blank = Shape::of(&GlowEvent {
        strokes: Vec::new(),
        ..Default::default()
    });
    assert!(blank.patches.is_empty());
}

#[test]
fn a_line_drawn_by_hand_keeps_only_its_bends() {
    let wobbly: Vec<[f32; 2]> = (0..=60)
        .map(|i| {
            let x = i as f32;
            let bend = if x < 30.0 { x * 0.5 } else { 30.0 - x * 0.5 };
            [bend + (x * 2.1).sin() * 0.1, x]
        })
        .collect();
    let kept = simplify(&wobbly, 0.5);
    assert!((3..=6).contains(&kept.len()), "{kept:?}");
    assert_eq!((kept[0], kept[kept.len() - 1]), (wobbly[0], wobbly[60]));
    assert_eq!(simplify(&[[1.0, 2.0]], 0.5), [[1.0, 2.0]]);
}

#[test]
fn facing_straight_on_it_comes_straight_on() {
    // Single precision leaves a turn a hair off unit length.
    let center = DVec3::new(3.0, 450.0, -780.0);
    let out = (-center).normalize();
    let mut body = facing(center, 190.0, out);
    body.rotation = body.rotation.as_quat().as_dquat();
    let shape = spot(12.0, 0.0);
    let light = arriving(&body, &shape, DVec3::ZERO, &[]);
    let full = by_looking(&body, &shape.region, DVec3::ZERO, None);
    assert!(light.towards.dot(-out) > 1.0 - 1e-9, "{:?}", light.towards);
    assert!(
        (light.lux / full - 1.0).abs() < 2e-3,
        "{}",
        light.lux / full
    );
}

use super::*;
mod incline;
mod takeoff;

const G: Vec3 = Vec3::new(0., -9.81, 0.);

#[test]
fn sideways_landing_rebases_onto_the_receiving_deck_before_a_second_jump() {
    for hz in [30, 60, 120] {
        landing(hz, false, None);
        landing(hz, true, None);
    }
}

#[test]
fn landing_and_jumping_cannot_recover_spent_portal_momentum() {
    for hz in [30, 60, 120] {
        for idle in [0, 2] {
            landing(hz, false, Some(idle));
        }
    }
}

fn landing(hz: u32, jumped: bool, idle: Option<u32>) {
    let dt = 1. / hz as f32;
    let (mut p, _) = scene(Some([0., 0., 90.]), 4.5, Vec3::new(-0.317, 0.62, 0.));
    p.world.gravity = G.to_array();
    p.world.fixed_rate = hz as f32;
    p.add_actor(cuboid(
        "deck",
        [-0.717, -0.1, 0.],
        [1.5, 0.2, 1.],
        BodyKind::Kinematic,
    ));
    p.add_actor(cuboid(
        "landing",
        [20., -0.8, 2.],
        [4., 0.2, 3.4],
        BodyKind::Kinematic,
    ));
    let mut app = run(p);
    for _ in 0..12 {
        assert!(!tick(&mut app));
    }
    assert_eq!(motor::support_of("rider").as_deref(), Some("deck"));
    let source = id(&app, "deck");
    let destination = id(&app, "landing");
    let takeoff = (-2. * G.y * 0.3).sqrt();
    let sideways = if jumped {
        motor::run_op("rider", "jump", [0.; 3]).unwrap();
        -(takeoff - G.y * pos(&app, "rider").x / 3.)
    } else {
        0.
    };
    if idle.is_some() {
        // A push towards -Z leaves the turn pointing straight up.
        motor::run_op("rider", "push", [0., 0., -1.]).unwrap();
    }
    let mut crossed = false;
    let mut landed = false;
    for i in 0..hz {
        if i == 0 || (!crossed && !jumped) {
            drive_deck(&mut app, source, Vec3::X * (3. * dt));
        }
        let event = tick(&mut app);
        let state = motor::state_of("rider").unwrap();
        assert!(state.warning.is_none(), "{hz} Hz step {i} {state:?}");
        if jumped && i == 0 {
            assert!(!event);
            assert_eq!(state.last_events, vec![motor::MotorEvent::Jump]);
        } else if event {
            assert!(!crossed);
            crossed = true;
            if jumped {
                assert!(state.last_events.is_empty());
            } else {
                assert_eq!(state.last_events, vec![motor::MotorEvent::LeftGround]);
            }
        } else if crossed && state.grounded {
            assert_eq!(state.last_events, vec![motor::MotorEvent::Land]);
            assert_eq!(state.support.as_deref(), Some("landing"));
            close(state.ground_normal.into(), Vec3::Y, 0.001);
            close(state.carrier.into(), Vec3::ZERO, 0.001);
            close(
                Vec3::from(state.velocity) + Vec3::from(state.external),
                Vec3::new(sideways, 0., 3.),
                0.01,
            );
            close(
                controller::spec_of("rider").unwrap().up.into(),
                Vec3::NEG_X,
                0.001,
            );
            assert!(
                (pos(&app, "rider").y + 0.43).abs() <= 0.001,
                "{:?}",
                pos(&app, "rider")
            );
            landed = true;
            break;
        } else if crossed {
            assert!(state.last_events.is_empty() && state.support.is_none());
            close(state.carrier.into(), Vec3::Z * 3., 0.01);
        }
    }
    assert!(landed);
    for _ in 0..idle.unwrap_or_default() {
        assert!(!tick(&mut app));
        let s = motor::state_of("rider").unwrap();
        assert!(s.grounded && s.last_events.is_empty(), "{hz} Hz idle {s:?}");
        assert!(
            (s.velocity[1] + s.carrier[1] + s.external[1]).abs() < 0.01,
            "{hz} Hz idle {s:?}"
        );
    }
    let speed = Vec3::X * 1.25;
    drive_deck(&mut app, destination, speed * dt);
    motor::run_op("rider", "jump", [0.; 3]).unwrap();
    assert!(!tick(&mut app));
    let state = motor::state_of("rider").unwrap();
    assert_eq!(state.last_events, vec![motor::MotorEvent::Jump]);
    assert!(
        !state.grounded && state.support.is_none(),
        "{hz} Hz {state:?}"
    );
    close(state.carrier.into(), speed, 0.01);
    let vy = takeoff + G.y * dt;
    assert!(
        (state.velocity[1] + state.external[1] - vy).abs() < 0.01,
        "{hz} Hz {state:?}"
    );
    assert!(!tick(&mut app));
    close(
        motor::state_of("rider").unwrap().carrier.into(),
        speed,
        0.01,
    );
}

#[test]
fn a_grounded_turn_requires_the_same_deck_to_reach_the_lip() {
    for reaches in [false, true] {
        let (mut p, frame) = floor(30, [0.; 3], Vec3::new(-0.15, 0.62, 0.));
        p.add_actor(cuboid(
            "deck",
            [-0.5, -0.1, 0.],
            [if reaches { 1.2 } else { 0.8 }, 0.2, 1.],
            BodyKind::Kinematic,
        ));
        let mut app = run(p);
        for _ in 0..12 {
            assert!(!tick(&mut app));
        }
        assert_eq!(motor::support_of("rider").as_deref(), Some("deck"));
        let start = pos(&app, "rider");
        let speed = Vec3::X * 8.;
        motor::run_op("rider", "push", speed.to_array()).unwrap();
        let before = motor::state_of("rider").unwrap();
        let crossed = tick(&mut app);
        let state = motor::state_of("rider").unwrap();
        assert_eq!(crossed, reaches, "{state:?}");
        if reaches {
            assert!(!state.grounded && state.support.is_none());
            assert_eq!(state.last_events, vec![motor::MotorEvent::LeftGround]);
            close(state.external.into(), frame.rotation * speed, 0.01);
        } else {
            assert!(
                state
                    .warning
                    .as_ref()
                    .is_some_and(|w| w.contains("Support ends"))
            );
            assert_eq!(state.support, before.support);
            assert_eq!(state.support_tick, before.support_tick);
            assert_eq!(state.support_episode, before.support_episode);
            assert_eq!(state.external, before.external);
            assert_eq!(state.carrier, before.carrier);
            assert!(state.last_events.is_empty());
            close(pos(&app, "rider"), start, 1e-5);
        }
    }
}

#[test]
fn a_sideways_rider_stays_crouched_until_its_head_clears_the_wall() {
    let (mut p, _) = floor(60, [0.; 3], Vec3::new(-0.075, 0.57, 0.));
    // The exit sends forward motion along +Y and the rider's head toward -Z.
    p.add_actor(cuboid(
        "wall",
        [20., 0.85, -1.13],
        [3., 0.7, 0.1],
        BodyKind::Static,
    ));
    let mut app = run(p);
    assert!(!tick(&mut app));
    motor::run_op("rider", "push", [9., 0., 0.]).unwrap();
    assert!(tick(&mut app));
    motor::run_op("rider", "crouch on", [0.; 3]).unwrap();
    for _ in 0..4 {
        assert!(!tick(&mut app));
    }
    assert!((0.5..1.1).contains(&pos(&app, "rider").y));
    motor::run_op("rider", "crouch off", [0.; 3]).unwrap();
    assert!(!tick(&mut app));
    assert_eq!(controller::spec_of("rider").unwrap().height, 1.);
    for _ in 0..8 {
        assert!(!tick(&mut app));
    }
    assert!(pos(&app, "rider").y > 1.5);
    assert_eq!(controller::spec_of("rider").unwrap().height, 1.2);
}

#[test]
fn reshaping_a_transferred_capsule_keeps_its_mapped_axis() {
    let (p, frame) = floor(60, TILT, Vec3::new(-0.075, 0.57, 0.14));
    let mut app = run(p);
    assert!(!tick(&mut app));
    motor::run_op("rider", "push", [9., 0., 0.]).unwrap();
    assert!(tick(&mut app));
    let rider = id(&app, "rider");
    let capsule = app
        .world()
        .resource::<crate::controller::ControllerEntities>()
        .capsules["rider"];
    for (operation, height) in [("crouch on", 1.), ("crouch off", 1.2)] {
        motor::run_op("rider", operation, [0.; 3]).unwrap();
        assert!(!tick(&mut app));
        assert_eq!(controller::spec_of("rider").unwrap().height, height);
        let rotation = app.world().get::<PhysicsPose>(rider).unwrap().0.rotation;
        let local = app.world().get::<Transform>(capsule).unwrap().rotation;
        close(rotation * local * Vec3::Y, frame.rotation * Vec3::Y, 1e-4);
    }
}

#[test]
fn takeoff_on_a_braking_deck_precedes_an_oblique_gravity_turn() {
    for hz in [30, 60, 120] {
        let (mut p, frame) = floor(hz, TILT, Vec3::new(-0.317, 0.62, 0.));
        p.add_actor(cuboid(
            "deck",
            [-0.717, -0.1, 0.],
            [1.5, 0.2, 1.],
            BodyKind::Kinematic,
        ));
        let mut app = run(p);
        for _ in 0..12 {
            assert!(!tick(&mut app));
        }
        assert_eq!(motor::support_of("rider").as_deref(), Some("deck"));
        let start = pos(&app, "rider");
        let platform = id(&app, "deck");
        let carrier = Vec3::X * 3.;
        drive_deck(&mut app, platform, carrier / hz as f32);
        motor::run_op("rider", "jump", [0.; 3]).unwrap();
        let launch = carrier + Vec3::Y * (-2. * G.y * 0.3).sqrt();
        let te = -start.x / launch.x;
        let exit = frame.transform_point(start + launch * te + G * (0.5 * te * te));
        let out = frame.rotation * (launch + G * te);
        let mut crossings = 0;
        for i in 1..=hz / 4 {
            crossings += usize::from(tick(&mut app));
            let t = i as f32 / hz as f32;
            let state = motor::state_of("rider").unwrap();
            assert!(
                state.warning.is_none() && !state.grounded && state.support.is_none(),
                "{hz} Hz step {i} {state:?}"
            );
            if i == 1 {
                assert_eq!(state.last_events, vec![motor::MotorEvent::Jump]);
            } else {
                assert!(state.last_events.is_empty());
            }
            let (at, speed, carried) = if t < te {
                (
                    start + launch * t + G * (0.5 * t * t),
                    launch + G * t,
                    carrier,
                )
            } else {
                let r = t - te;
                (
                    exit + out * r + G * (0.5 * r * r),
                    out + G * r,
                    frame.rotation * carrier,
                )
            };
            close(pos(&app, "rider"), at, 0.001);
            close(state.carrier.into(), carried, 0.01);
            close(
                controller::last_move("rider").unwrap().velocity.into(),
                speed,
                0.01,
            );
        }
        assert_eq!(crossings, 1);
    }
}

#[test]
fn gravity_returns_the_capsule_through_the_floor_on_its_descending_arc() {
    for hz in [30, 60, 120] {
        let (p, frame) = floor(hz, [0.; 3], Vec3::new(-0.193, 0.38, 0.));
        let mut app = run(p);
        assert!(!tick(&mut app));
        let start = pos(&app, "rider");
        let launch = Vec3::X * 2.;
        let initial = motor::state_of("rider").unwrap();
        motor::run_op(
            "rider",
            "push",
            (launch - Vec3::from(initial.velocity)).to_array(),
        )
        .unwrap();
        let first = -start.x / launch.x;
        let entering = launch + G * first;
        let arc = 2. * launch.x / -G.y;
        let second = first + arc;
        let return_velocity = Vec3::new(-launch.x, entering.y, 0.);
        let return_point =
            start + launch * first + G * (0.5 * first * first) + Vec3::Y * entering.y * arc;
        let mut turns = 0;
        for i in 1..=hz * 2 / 3 {
            if tick(&mut app) {
                let r = app.world().resource::<Doorways3>().receipts[&id(&app, "rider")];
                let (at, expected) = [
                    (first, frame.rotation * entering),
                    (second, return_velocity),
                ][turns];
                turns += 1;
                assert!((((i - 1) as f32 + r.fraction) / hz as f32 - at).abs() <= 1e-4);
                close(r.outgoing.linear, expected, 0.01);
            }
            let state = motor::state_of("rider").unwrap();
            assert!(
                state.warning.is_none() && !state.grounded,
                "{hz} Hz step {i} {state:?}"
            );
            let t = i as f32 / hz as f32 - second;
            if t >= 0. {
                close(
                    pos(&app, "rider"),
                    return_point + return_velocity * t + G * (0.5 * t * t),
                    0.001,
                );
                close(
                    controller::last_move("rider").unwrap().velocity.into(),
                    return_velocity + G * t,
                    0.01,
                );
                close(
                    controller::spec_of("rider").unwrap().up.into(),
                    Vec3::Y,
                    0.001,
                );
            }
        }
        assert_eq!(turns, 2);
    }
}

#[test]
fn a_blocked_gravity_turn_preserves_the_rider_and_all_momentum_channels() {
    for moving in [false, true] {
        for height in [0.24, 0.45] {
            blocked_flight(moving, height);
        }
    }
}

pub(super) fn set_motion(p: &mut Project, motion: PortalMotion) {
    let hall = p.actor_mut("hall").unwrap();
    let mut r = hall.components.room().unwrap().clone();
    r.doorway_3d.continuous.as_mut().unwrap().motion = Some(motion);
    hall.components.insert(ActorComponent::Room { room: r });
}

fn blocked_flight(moving: bool, height: f32) {
    let (mut p, _) = floor(30, [0.; 3], Vec3::new(-0.15, 0.5, 0.));
    if moving {
        set_motion(
            &mut p,
            PortalMotion {
                velocity: [0.16, 0., 0.],
                angular_velocity: [10., -5., 1.],
                to_velocity: [0., -0.18, 0.],
                to_angular_velocity: [8., -11., 1.],
                period: 4.,
            },
        );
    }
    p.add_actor(cuboid(
        "ceiling",
        [20., height, 0.],
        [3., 0.1, 3.],
        BodyKind::Static,
    ));
    let mut app = run(p);
    assert!(!tick(&mut app));
    let start = pos(&app, "rider");
    motor::run_op("rider", "push", [12., 0., 0.]).unwrap();
    let before = motor::state_of("rider").unwrap();
    assert!(!tick(&mut app));
    let after = motor::state_of("rider").unwrap();
    close(pos(&app, "rider"), start, 1e-5);
    assert_eq!(before.velocity, after.velocity);
    assert_eq!(before.external, after.external);
    assert_eq!(before.carrier, after.carrier);
    assert!(
        after
            .warning
            .is_some_and(|w| w.contains("Obstructed gravity turn"))
    );
    close(
        controller::spec_of("rider").unwrap().up.into(),
        Vec3::Y,
        1e-5,
    );
}

#[test]
fn a_deck_that_becomes_a_wall_releases_carrier_momentum_once() {
    for hz in [30, 60, 120] {
        for turn in [[0.; 3], [0., 37., -14.]] {
            let (mut p, frame) = floor(hz, turn, Vec3::new(-0.317, 0.62, 0.));
            p.add_actor(cuboid(
                "deck",
                [-0.717, -0.1, 0.],
                [1.5, 0.2, 1.],
                BodyKind::Kinematic,
            ));
            let mut app = run(p);
            for _ in 0..12 {
                assert!(!tick(&mut app));
            }
            assert_eq!(motor::support_of("rider").as_deref(), Some("deck"));
            let start = pos(&app, "rider");
            let platform = id(&app, "deck");
            let speed = Vec3::X * 3.;
            let te = -start.x / speed.x;
            let carrier = frame.rotation * speed;
            let mut released = false;
            for i in 1..=hz / 4 {
                if !released {
                    drive_deck(&mut app, platform, speed / hz as f32);
                }
                let crossed = tick(&mut app);
                let state = motor::state_of("rider").unwrap();
                assert!(state.warning.is_none(), "{hz} Hz step {i} {state:?}");
                if crossed {
                    assert!(!released);
                    released = true;
                    assert_eq!(state.last_events, vec![motor::MotorEvent::LeftGround]);
                } else if released {
                    assert!(state.last_events.is_empty());
                }
                let t = i as f32 / hz as f32;
                if t >= te {
                    let rest = t - te;
                    assert!(
                        released && !state.grounded && state.support.is_none(),
                        "{hz} Hz step {i} {state:?}"
                    );
                    close(
                        pos(&app, "rider"),
                        frame.transform_point(start + speed * t) + G * (0.5 * rest * rest),
                        0.001,
                    );
                    close(state.carrier.into(), carrier, 0.01);
                    close(
                        controller::last_move("rider").unwrap().velocity.into(),
                        carrier + G * rest,
                        0.01,
                    );
                } else {
                    assert_eq!(state.support.as_deref(), Some("deck"));
                }
            }
            assert!(released);
        }
    }
}

fn floor(hz: u32, turn: [f32; 3], start: Vec3) -> (Project, Transform) {
    let (mut project, _) = scene(Some(turn), 4.5, start);
    project.world.gravity = G.to_array();
    project.world.fixed_rate = hz as f32;
    let hall = project.actor_mut("hall").unwrap();
    let mut room = hall.components.room().unwrap().clone();
    room.doorway_3d.to_face = RoomFace::Bottom;
    hall.components.insert(ActorComponent::Room { room });
    project
        .actor_mut("vault")
        .unwrap()
        .components
        .placement_mut()
        .position = [20., 4., 0.];
    let [x, y, z] = turn.map(f32::to_radians);
    let base = Quat::from_mat3(&Mat3::from_cols(Vec3::Y, Vec3::NEG_Z, Vec3::NEG_X));
    let rotation = Quat::from_euler(EulerRot::XYZ, x, y, z) * base;
    (
        project,
        Transform::from_xyz(20., 0., 0.).with_rotation(rotation),
    )
}

#[test]
fn a_free_capsule_integrates_world_gravity_on_both_legs() {
    for hz in [30, 60, 120] {
        for turn in [[0.; 3], TILT] {
            let (p, frame) = floor(hz, turn, Vec3::new(-0.713, 0.57, 0.14));
            let mut app = run(p);
            assert!(!tick(&mut app));
            let start = pos(&app, "rider");
            let v = Vec3::new(8., 2., -1.);
            let initial = motor::state_of("rider").unwrap();
            motor::run_op(
                "rider",
                "push",
                (v - Vec3::from(initial.velocity)).to_array(),
            )
            .unwrap();
            let te = -start.x / v.x;
            let at_event = frame.transform_point(start + v * te + G * (0.5 * te * te));
            let after = frame.rotation * (v + G * te);
            let mut count = 0;
            for i in 1..=hz / 4 {
                if tick(&mut app) {
                    count += 1;
                    let receipt = app.world().resource::<Doorways3>().receipts[&id(&app, "rider")];
                    assert!((((i - 1) as f32 + receipt.fraction) / hz as f32 - te).abs() <= 1e-4);
                    close(receipt.after.translation, at_event, 0.001);
                    close(receipt.incoming.linear, v + G * te, 0.01);
                    close(receipt.outgoing.linear, after, 0.01);
                }
                let t = i as f32 / hz as f32;
                let rest = t - te;
                let (p, velocity, up) = if t < te {
                    (start + v * t + G * (0.5 * t * t), v + G * t, Vec3::Y)
                } else {
                    (
                        at_event + after * rest + G * (0.5 * rest * rest),
                        after + G * rest,
                        frame.rotation * Vec3::Y,
                    )
                };
                let state = motor::state_of("rider").unwrap();
                assert!(
                    !state.grounded && state.support.is_none() && state.warning.is_none(),
                    "{hz} Hz step {i} {state:?}"
                );
                close(pos(&app, "rider"), p, 0.001);
                close(
                    Vec3::from(state.velocity)
                        + Vec3::from(state.carrier)
                        + Vec3::from(state.external),
                    velocity,
                    0.01,
                );
                close(
                    controller::last_move("rider").unwrap().velocity.into(),
                    velocity,
                    0.01,
                );
                close(controller::spec_of("rider").unwrap().up.into(), up, 0.001);
            }
            assert_eq!(count, 1);
        }
    }
}

#[test]
fn moving_mouth_and_inertial_gravity_agree_at_event_and_after_release() {
    for hz in [30, 60, 120] {
        for period in [0.5, 4.] {
            let (mut p, frame) = floor(hz, TILT, Vec3::new(-0.713, 0.57, 0.14));
            let motion = PortalMotion {
                velocity: [0.35, 0.19, -0.17],
                angular_velocity: [10., -38., 19.],
                to_velocity: [0.21, -0.5, 0.24],
                to_angular_velocity: [-33., 25., 16.],
                period,
            };
            set_motion(&mut p, motion);
            let mut app = run(p);
            assert!(!tick(&mut app));
            let t0 = app.world().resource::<Doorways3>().elapsed;
            let start = pos(&app, "rider");
            let speed = Vec3::new(8., 2., -1.);
            let init = motor::state_of("rider").unwrap();
            motor::run_op(
                "rider",
                "push",
                (speed - Vec3::from(init.velocity)).to_array(),
            )
            .unwrap();

            // Evaluate each lip directly in world space. No casts or portal maps in the oracle.
            let [a, b] = [motion.velocity, motion.to_velocity].map(Vec3::from);
            let [wa, wb] = [motion.angular_velocity, motion.to_angular_velocity]
                .map(|v| Vec3::from(v.map(f32::to_radians)));
            let pos_at = |s: f32| start + speed * s + G * (0.5 * s * s);
            let leg = |s: f32| motion.segment(t0 + f64::from(s));
            let outgoing = |s: f32| {
                let d = leg(s).displacement as f32;
                let normal = Quat::from_scaled_axis(wa * d) * Vec3::X;
                (pos_at(s) - a * d).dot(normal) > 0.
            };
            let (mut lo, mut hi) = (0., 0.2);
            assert!(!outgoing(lo) && outgoing(hi));
            for _ in 0..40 {
                let mid = 0.5 * (lo + hi);
                if outgoing(mid) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            let te = hi;
            let d = leg(te).displacement as f32;
            let rate = leg(te).rate as f32;
            let r =
                Quat::from_scaled_axis(wb * d) * frame.rotation * Quat::from_scaled_axis(-wa * d);
            let x = pos_at(te) - d * a;
            let exit = frame.translation + d * b + r * x;
            let vel =
                r * (speed + G * te - rate * (a + wa.cross(x))) + rate * (b + wb.cross(r * x));
            let mut count = 0;
            let mut miss = 0_f32;
            for i in 1..=hz / 4 {
                if tick(&mut app) {
                    count += 1;
                    let hit = app.world().resource::<Doorways3>().receipts[&id(&app, "rider")];
                    let found = (i as f32 - 1. + hit.fraction) / hz as f32;
                    assert!((found - te).abs() < 1e-4, "t={found} vs {te}");
                    close(hit.incoming.linear, speed + G * te, 0.01);
                    close(hit.outgoing.linear, vel, 0.01);
                    close(hit.after.translation, exit, 0.001);
                }
                let t = i as f32 / hz as f32;
                let s = t - te;
                let (target, v, up) = if s < 0. {
                    (pos_at(t), speed + G * t, Vec3::Y)
                } else {
                    (exit + vel * s + G * (0.5 * s * s), vel + G * s, r * Vec3::Y)
                };
                let state = motor::state_of("rider").unwrap();
                assert!(
                    !state.grounded && state.support.is_none() && state.warning.is_none(),
                    "{hz} Hz step {i} {state:?}"
                );
                let at = pos(&app, "rider");
                miss = miss.max(at.distance(target));
                close(at, target, 0.001);
                close(
                    Vec3::from(state.velocity)
                        + Vec3::from(state.carrier)
                        + Vec3::from(state.external),
                    v,
                    0.01,
                );
                close(
                    controller::last_move("rider").unwrap().velocity.into(),
                    v,
                    0.01,
                );
                close(controller::spec_of("rider").unwrap().up.into(), up, 0.001);
            }
            eprintln!("moving gravity {hz} Hz, period {period}, peak {miss} m");
            assert_eq!(count, 1);
        }
    }
}

#[test]
fn a_support_turning_into_a_wall_accounts_for_both_mouth_velocities() {
    for hz in [30, 60, 120] {
        let dt = 1. / hz as f32;
        let (mut p, frame) = floor(hz, [0.; 3], Vec3::new(-0.317, 0.62, 0.));
        set_motion(
            &mut p,
            PortalMotion {
                velocity: [0.12, 0., 0.],
                to_velocity: [0.15, 0.28, 0.],
                angular_velocity: [14., 0., 0.],
                to_angular_velocity: [0., 14., 0.],
                ..default()
            },
        );
        p.add_actor(cuboid(
            "deck",
            [-0.717, -0.1, 0.],
            [1.5, 0.2, 1.],
            BodyKind::Kinematic,
        ));
        let mut app = run(p);
        for _ in 0..12 {
            assert!(!tick(&mut app));
        }
        let t0 = app.world().resource::<Doorways3>().elapsed as f32;
        let start = pos(&app, "rider");
        let deck = id(&app, "deck");
        let v = 3. * Vec3::X;
        let bias = Vec3::new(0.15, 0.28 - 0.12, 0.);
        let te = (0.12 * t0 - start.x) / (3. - 0.12);
        let mut released = false;
        for i in 1..=hz / 4 {
            if !released {
                drive_deck(&mut app, deck, v * dt);
            }
            let crossed = tick(&mut app);
            let state = motor::state_of("rider").unwrap();
            assert!(state.warning.is_none(), "{hz} Hz step {i} {state:?}");
            if crossed {
                assert!(!released);
                released = true;
                let receipt = app.world().resource::<Doorways3>().receipts[&id(&app, "rider")];
                close(receipt.linear_bias, bias, 0.001);
                close(receipt.incoming.linear, v, 0.01);
                close(receipt.outgoing.linear, frame.rotation * v + bias, 0.01);
                assert_eq!(state.last_events, vec![motor::MotorEvent::LeftGround]);
            }
            let t = i as f32 * dt;
            if t >= te {
                assert!(released && !state.grounded && state.support.is_none());
                let expected = frame.transform_point(start + v * t)
                    + bias * (t0 + t)
                    + 0.5 * G * (t - te).powi(2);
                close(pos(&app, "rider"), expected, 0.001);
                close(
                    controller::last_move("rider").unwrap().velocity.into(),
                    frame.rotation * v + bias + G * (t - te),
                    0.01,
                );
            } else {
                assert_eq!(state.support.as_deref(), Some("deck"));
            }
        }
        assert!(released);
    }
}

#[test]
fn high_launch_keeps_world_gravity_outside_the_receiving_room() {
    for hz in [30, 60, 120] {
        for turn in [0., 12.] {
            let (mut p, _) = floor(hz, [0.; 3], Vec3::new(-0.15, 0.57, 0.));
            if turn != 0. {
                set_motion(
                    &mut p,
                    PortalMotion {
                        to_angular_velocity: [0., turn, 0.],
                        period: 4.,
                        ..default()
                    },
                );
            }
            let mut app = run(p);
            assert!(!tick(&mut app));
            let v = Vec3::X * 16.;
            let initial = motor::state_of("rider").unwrap();
            motor::run_op(
                "rider",
                "push",
                (v - Vec3::from(initial.velocity)).to_array(),
            )
            .unwrap();
            let mut launch = None;
            let mut descending = false;
            let mut high = false;
            for i in 1..=3 * hz {
                if tick(&mut app) {
                    assert!(launch.is_none());
                    let event = app.world().resource::<Doorways3>().receipts[&id(&app, "rider")];
                    launch = Some((
                        (i as f32 - 1. + event.fraction) / hz as f32,
                        event.after.translation,
                        event.outgoing.linear,
                    ));
                }
                let Some((t0, start, speed)) = launch else {
                    continue;
                };
                let dt = i as f32 / hz as f32 - t0;
                let expected = start + speed * dt + G * (0.5 * dt * dt);
                let state = motor::state_of("rider").unwrap();
                assert!(
                    !state.grounded && state.warning.is_none(),
                    "{hz} Hz step {i} {state:?}"
                );
                let velocity = Vec3::from(state.velocity)
                    + Vec3::from(state.carrier)
                    + Vec3::from(state.external);
                close(velocity, speed + G * dt, 0.01);
                close(pos(&app, "rider"), expected, 0.001);
                high |= expected.y > 12.;
                descending |= high && expected.y < 8. && velocity.y < 0.;
            }
            assert!(descending);
        }
    }
}

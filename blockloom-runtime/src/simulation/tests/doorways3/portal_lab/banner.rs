//! Verify both directions with one player, camera, cloth lattice and moving link.
use super::*;
use crate::cloth::{Measurement, Surface};

#[test]
#[ignore = "requires BLOCKLOOM_PORTAL_FIXTURES from the portal_lab example"]
fn the_deck_launch_and_loaded_pennant_share_one_turning_exit() {
    trip(0, 0);
    // Keep the plunger engaged for an extra full turn of the shuttle.
    trip(270, 480);
}

#[derive(Resource)]
struct Target(Entity, Vec3);

fn record_target(mut target: ResMut<Target>, poses: Query<&Transform>) {
    target.1 = poses.get(target.0).unwrap().translation;
}

fn trip(delay: usize, hold: usize) {
    let (mut app, [rider, deck, flag, rail]) = load("banner", ["Rider", "Deck", "Pennant", "Rail"]);
    crate::doorways3::camera::register_history(&mut app);
    app.add_message::<bevy::input::mouse::MouseWheel>()
        .add_systems(
            Update,
            (
                crate::world::interpolate_poses,
                crate::doorways3::camera::read_rooms,
                crate::world::drive_camera,
            )
                .chain(),
        );
    let mut sets = app.world_mut().query::<&rp::RapierRigidBodySet>();
    let player = id(&app, &rider);
    app.insert_resource(Target(player, Vec3::ZERO)).add_systems(
        FixedUpdate,
        record_target
            .after(crate::world::SimulationSet)
            .before(rp::PhysicsSet::SyncBackend),
    );
    let cloth = id(&app, &flag);
    let mut eye = app
        .world_mut()
        .query_filtered::<&Transform, With<crate::world::WorldCamera>>();
    let turn = Quat::from_rotation_y(52_f32.to_radians());
    let (mut jumps, mut transfers, mut passes) = (0, 0, 0);
    let (mut load, mut strain, mut pin, mut work) = (0., 0_f32, 0_f32, 0.);
    let mut last = None;
    let mut ceiling = (0, 0, 0);
    let mut previous = 0;
    let mut ready = false;
    let mut return_tick = 0;
    for _ in 0..=delay {
        advance(&mut app);
    }
    let launch = app.world().resource::<Doorways3>().elapsed;
    eprintln!("Starting at {launch}, extra hold {hold} ticks");
    assert_eq!(motor::support_of(&rider).as_ref(), Some(&deck));
    press(&mut app, "e");
    for step in 1..=510 + hold {
        if step >= 245 + hold && !ready {
            let mut input = blockloom_core::sense::Sensors::default();
            input.actions.insert(
                "Move".into(),
                blockloom_core::input::ActionSense {
                    held: true,
                    value: 1.,
                    vector: [0., -1.],
                    ..default()
                },
            );
            blockloom_core::sense::publish(input);
        }
        if ready && step == return_tick + 15 {
            press(&mut app, "q");
        }
        let initial = pos(&app, &rail);
        let start = pos(&app, &rider);
        app.update();
        let doors = app.world().resource::<Doorways3>();
        assert_eq!(
            doors.stopped, None,
            "launch {launch}, step {step}, elapsed {}",
            doors.elapsed
        );
        if doors.last_accepted_trial > ceiling.0 {
            ceiling = (
                doors.last_accepted_trial,
                doors.accepted_intervals.len(),
                step,
            );
        }
        if let Some(&hit) = doors.receipts.get(&player) {
            transfers += 1;
            eprintln!(
                "Banner transfer {step} {:?} -> {:?}, load {load}",
                hit.incoming.linear, hit.outgoing.linear
            );
            if transfers == 1 {
                assert_eq!(jumps, 1);
                assert!((hit.incoming.linear.z + 4.).abs() < 0.1);
                assert!((hit.outgoing.linear.x - 4.).abs() < 0.1);
                assert!(!motor::state_of(&rider).unwrap().grounded);
            } else {
                // Compare against the complete slide leg. A tiny prefix at x=20 m
                // can round away several percent of the horizontal speed.
                let mut from = (0., start);
                let mut to = (1., app.world().resource::<Target>().1);
                if let Some(path) = app.world().get::<crate::controller::KinematicPath>(player) {
                    for &knot in &path.0 {
                        if knot.0 >= hit.fraction {
                            to = knot;
                            break;
                        }
                        from = knot;
                    }
                }
                let v = (to.1 - from.1) * (60. / (to.0 - from.0));
                let time = (hit.fraction - from.0) / 60.;
                let expected = from.1 + v * time;
                let found = hit.before.translation;
                assert!(
                    found.distance(expected) < 0.0001,
                    "{delay}: {hit:?} {from:?} {to:?}"
                );
                assert!(
                    hit.incoming.linear.distance(v) < 0.01,
                    "{delay}: {hit:?} {from:?} {to:?}"
                );
                assert!(v.x < -2. && v.length() < 5.1);
                let back = hit.outgoing.linear - hit.linear_bias;
                assert!((back.length() - v.length()).abs() < 0.01);
                assert!(back.distance(crate::doorways3::rotate(hit.map, v)) < 0.01);
            }
        }
        let point = pos(&app, &rider);
        let view = eye.single(app.world()).unwrap();
        let visible = app.world().get::<Transform>(player).unwrap().translation;
        assert!(
            visible.x.abs() < 2. || visible.x > 19.,
            "tick {step} gap {visible}"
        );
        assert!(
            view.translation.distance(visible + Vec3::Y * 0.7) < 0.006,
            "tick {step} {view:?} vs {visible:?}"
        );
        let direction = if visible.x > 19. {
            Vec3::X
        } else {
            Vec3::NEG_Z
        };
        assert!(
            view.forward().dot(direction) > 0.98,
            "direction {view:?}, tick {step}"
        );
        jumps += usize::from(motor::read_number(&rider, "jumped") > 0.);
        let world = app.world();
        let surface = world.get::<Surface>(cloth).unwrap();
        let frame = surface.frame.as_ref().unwrap();
        let m = world.get::<Measurement>(cloth).unwrap();
        assert_eq!(frame.current.len(), 196);
        assert!(
            frame.tick == previous + 1 || previous == 0,
            "tick {step} {previous} -> {}",
            frame.tick
        );
        if let Some(prior) = last.take() {
            assert_eq!(frame.previous, prior);
        }
        last = Some(frame.current.clone());
        previous = frame.tick;
        let guide = pos(&app, &rail) - Vec3::Y * 0.046;
        let expected = (pos(&app, &rail) - initial) * 60.;
        let set = sets.single(world).unwrap();
        assert_eq!(set.soft_bodies.len(), 1);
        let (_, sb) = set.soft_bodies.iter().next().unwrap();
        for &i in &surface.spec.pins {
            let p = guide + turn * Vec3::from(surface.spec.rest(i));
            pin = pin.max(p.distance(frame.current[i as usize]));
            let actual = sb.particle_velocity(i as usize);
            assert!(
                actual.distance(expected) < 1e-4,
                "at {step} {actual} vs {expected}"
            );
        }
        load += m.normal_impulse;
        strain = strain.max(m.peak_strain);
        passes += m.crossings;
        work += m.frame_work.abs() + m.transport_work.abs();
        if step % 60 == 0 {
            eprintln!(
                "banner {step} {point:?} rail {guide:?} strain {strain} load {load} work {work} pin {pin} passes {passes}"
            );
        }
        if step == 240 {
            assert_eq!(transfers, 1);
            assert!(point.x > 20.5 && motor::state_of(&rider).unwrap().grounded);
            assert!(load > 0.01 && passes >= 40);
        }
        if step >= 245 + hold && !ready && point.x.abs() < 0.5 && point.z > 1.25 {
            blockloom_core::sense::publish(default());
            ready = true;
            return_tick = step;
        }
        if ready && step > return_tick + 15 {
            assert_eq!(motor::support_of(&rider).as_ref(), Some(&deck));
        }
    }
    blockloom_core::sense::publish(default());
    eprintln!(
        "Banner launch {delay} hold {hold}, peak {} trials for {} intervals on tick {}, max strain {strain}, pin {pin}",
        ceiling.0, ceiling.1, ceiling.2
    );
    assert!(ready && transfers == 2 && jumps == 1);
    assert!(pos(&app, &rider).z > 7.1);
    assert_eq!(player, id(&app, &rider));
    assert_eq!(cloth, id(&app, &flag));
    assert!(pin < 0.001 && strain < 0.05 && passes >= 80 && work > 0.0001);
}

#[test]
#[ignore = "requires BLOCKLOOM_PORTAL_FIXTURES from the portal_lab example"]
fn a_banner_launch_can_start_on_either_stroke_or_reversal() {
    if let Ok(phases) = std::env::var("BLOCKLOOM_BANNER_PHASES") {
        // Eight seconds at 60 Hz, including the return trip from every launch tick.
        if phases == "all" {
            for delay in 0..480 {
                trip(delay, 0);
            }
        } else {
            for delay in phases.split(',') {
                let tick = delay
                    .parse::<usize>()
                    .expect("use all or comma-separated launch ticks");
                assert!(tick < 480);
                trip(tick, 0);
            }
        }
        return;
    }
    trip(108, 0);
    for wait in [
        0, 12, 36, 60, 95, 121, 156, 199, 223, 240, 271, 317, 350, 391, 418, 451,
    ] {
        let (mut app, [rider, deck, flag, rail]) =
            load("banner", ["Rider", "Deck", "Pennant", "Rail"]);
        let cloth = id(&app, &flag);
        let player = id(&app, &rider);
        for _ in 0..wait {
            advance(&mut app);
        }
        let start = app.world().resource::<Doorways3>().elapsed;
        assert_eq!(motor::support_of(&rider).as_ref(), Some(&deck));
        press(&mut app, "e");
        let mut turns = 0;
        let mut strain = 0_f32;
        let mut load = 0.;
        let mut attempts = 0;
        for step in 1..=180 {
            app.update();
            let doors = app.world().resource::<Doorways3>();
            assert_eq!(
                doors.stopped, None,
                "start {start}, step {step}, elapsed {}",
                doors.elapsed
            );
            attempts = attempts.max(doors.last_accepted_trial);
            turns += usize::from(doors.receipts.contains_key(&player));
            let data = app.world().get::<Measurement>(cloth).unwrap();
            strain = strain.max(data.peak_strain);
            load += data.normal_impulse;
        }
        eprintln!(
            "launch {start}, {turns} turns, strain {strain}, load {load}, peak {attempts} trials"
        );
        assert_eq!(turns, 1);
        assert!((pos(&app, &rail).z - 0.12).abs() < 0.001);
        assert!((pos(&app, &deck).z - 1.6).abs() < 0.001);
        assert!(pos(&app, &rider).x > 20.5 && motor::state_of(&rider).unwrap().grounded);
        assert!(strain < 0.05 && load > 0.01);
    }
}

#[test]
#[ignore = "requires BLOCKLOOM_PORTAL_FIXTURES from the portal_lab example"]
fn running_jump_into_the_pennant_keeps_the_clock_and_input_live() {
    use blockloom_core::{input::ActionSense, sense};
    // Run diagonally, release right, then jump into the fabric without the deck script.
    for (strafe, jump, sprint) in [
        (14, 35, true),
        (17, 35, true),
        (18, 59, false),
        (11, 31, true),
        (12, 35, true),
        (11, 35, true),
        (11, 34, true),
    ] {
        let (mut app, [rider, flag]) = load("banner", ["Rider", "Pennant"]);
        let sheet = id(&app, &flag);
        let start = app.world().resource::<Doorways3>().elapsed;
        let mut load = 0.;
        let mut peak = 0;
        let mut jumped = false;
        let mut passes = 0;
        let mut transfers = 0;
        let player = id(&app, &rider);
        let mut last = None;
        for tick in 0..150 {
            let mut input = sense::Sensors::default();
            let button = ActionSense {
                held: true,
                value: 1.,
                ..default()
            };
            if tick < jump + 46 {
                let vector = if tick < strafe { [1., 1.] } else { [0., 1.] };
                input
                    .actions
                    .insert("Move".into(), ActionSense { vector, ..button });
                if sprint {
                    input.actions.insert("Sprint".into(), button);
                }
                if tick >= jump {
                    input.actions.insert(
                        "Jump".into(),
                        ActionSense {
                            pressed: tick == jump,
                            ..button
                        },
                    );
                }
            }
            sense::publish(input);
            app.update();
            let world = app.world();
            let doors = world.resource::<Doorways3>();
            let m = world.get::<Measurement>(sheet).unwrap();
            let at = pos(&app, &rider);
            transfers += usize::from(doors.receipts.contains_key(&player));
            let frame = world.get::<Surface>(sheet).unwrap().frame.as_ref().unwrap();
            assert_eq!(frame.current.len(), 196);
            if let Some(previous) = last.take() {
                assert_eq!(frame.previous, previous);
            }
            last = Some(frame.current.clone());
            peak = peak.max(doors.last_accepted_trial);
            jumped |= motor::read_number(&rider, "jumped") > 0.;
            load += m.normal_impulse;
            passes += m.crossings;
            assert_eq!(
                doors.stopped, None,
                "strafe {strafe}, tick {tick}, rider {at:?}"
            );
            let ordinary = m.segments.saturating_sub(m.crossings);
            assert!(ordinary as usize <= blockloom_core::physics::doorway3::MAX_EVENT_STEPS);
            assert!((doors.elapsed - start - (tick + 1) as f64 / 60.).abs() < 1e-5);
        }
        sense::publish(default());
        eprintln!("strafe={strafe}, peak={peak}, passes={passes}, load={load}");
        assert!(jumped && load > 0. && passes > 0);
        assert_eq!(transfers, 1);
        assert!(motor::state_of(&rider).unwrap().grounded);
    }
}

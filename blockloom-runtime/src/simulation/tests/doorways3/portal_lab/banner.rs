//! Verify both directions with one player, camera, cloth lattice and moving link.
use super::*;
use crate::cloth::{Measurement, Surface};

#[test]
#[ignore = "requires BLOCKLOOM_PORTAL_FIXTURES from the portal_lab example"]
fn the_deck_launch_and_loaded_pennant_share_one_turning_exit() {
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
    let cloth = id(&app, &flag);
    let mut eye = app
        .world_mut()
        .query_filtered::<&Transform, With<crate::world::WorldCamera>>();
    let turn = Quat::from_rotation_y(52_f32.to_radians());
    let (mut jumps, mut transfers, mut passes) = (0, 0, 0);
    let (mut load, mut strain, mut pin, mut work) = (0., 0_f32, 0_f32, 0.);
    let mut last = None;
    let mut previous = 0;
    let mut ready = false;
    let mut return_tick = 0;
    advance(&mut app);
    assert_eq!(motor::support_of(&rider).as_ref(), Some(&deck));
    press(&mut app, "e");
    for step in 1..=510 {
        if step >= 245 && !ready {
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
        if let Some(&hit) = advance(&mut app).receipts.get(&player) {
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
                // Backing up the step bends the controller path before the lip.
                let (at, origin) = app
                    .world()
                    .get::<crate::controller::KinematicPath>(player)
                    .and_then(|path| {
                        path.0
                            .iter()
                            .rev()
                            .copied()
                            .find(|(t, _)| *t < hit.fraction - 1e-4)
                    })
                    .unwrap_or((0., start));
                let v = (hit.before.translation - origin) * (60. / (hit.fraction - at));
                assert!(hit.incoming.linear.distance(v) < 0.01, "vs {v:?}");
                assert!(v.x < -2. && v.length() < 5.1);
                let back = hit.outgoing.linear - hit.linear_bias;
                assert!((back.length() - v.length()).abs() < 0.01);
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
        if step >= 245 && !ready && point.x.abs() < 0.5 && point.z > 1.25 {
            blockloom_core::sense::publish(default());
            ready = true;
            return_tick = step;
        }
        if ready && step > return_tick + 15 {
            assert_eq!(motor::support_of(&rider).as_ref(), Some(&deck));
        }
    }
    blockloom_core::sense::publish(default());
    assert!(ready && transfers == 2 && jumps == 1);
    assert!(pos(&app, &rider).z > 7.1);
    assert_eq!(player, id(&app, &rider));
    assert_eq!(cloth, id(&app, &flag));
    assert!(pin < 0.001 && strain < 0.05 && passes >= 80 && work > 0.0001);
}

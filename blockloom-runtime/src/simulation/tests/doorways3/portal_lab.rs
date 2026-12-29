//! Play the generated packs with the game VM and native physics.
use super::*;
use crate::doorways3::Doorways3;
use blockloom_core::{pack::GamePack, physics::motor};
use std::path::PathBuf;

mod banner;

fn load<const N: usize>(game: &str, names: [&str; N]) -> (App, [String; N]) {
    blockloom_core::init();
    let path =
        PathBuf::from(std::env::var_os("BLOCKLOOM_PORTAL_FIXTURES").expect(
            "Missing fixtures: run the portal_lab example and set BLOCKLOOM_PORTAL_FIXTURES",
        ))
        .join(game)
        .join("game.pack");
    let project = GamePack::read(&path).unwrap().project;
    let ids = names.map(|name| {
        project
            .actors
            .iter()
            .find(|a| a.name == name)
            .unwrap()
            .id
            .clone()
    });
    let mut app = run(project);
    for _ in 0..30 {
        app.update();
    }
    (app, ids)
}

fn press(app: &mut App, key: &str) {
    app.world_mut()
        .non_send_mut::<Engine>()
        .fire(blockloom_core::vm::Event::Key(key.into()));
}

fn advance(app: &mut App) -> &Doorways3 {
    app.update();
    let doors = app.world().resource::<Doorways3>();
    assert!(doors.stopped.is_none(), "{:?}", doors.stopped);
    doors
}

#[test]
#[ignore = "requires BLOCKLOOM_PORTAL_FIXTURES from the portal_lab example"]
fn the_twisted_relay_pushes_both_masses_back_through_the_same_opening() {
    let (mut app, [amber, coral]) = load("relay", ["Crate", "Cargo"]);
    let a = id(&app, &amber);
    let b = id(&app, &coral);
    let [first, second] = [&amber, &coral].map(|actor| {
        let mut colliders = app
            .world_mut()
            .query::<(Entity, &crate::physics_install::PlannedCollider)>();
        colliders
            .iter(app.world())
            .find(|(_, c)| &c.actor == actor)
            .unwrap()
            .0
    });
    let mut hit_before_transfer = false;
    let mut crossed = [0; 2];
    for key in ["d", "a", "s", "w"] {
        press(&mut app, key);
        for _ in 0..180 {
            let doors = advance(&mut app);
            for (n, body) in crossed.iter_mut().zip([a, b]) {
                *n += usize::from(doors.receipts.contains_key(&body));
            }
            if crossed == [0, 0] {
                hit_before_transfer |= [(first, second), (second, first)]
                    .iter()
                    .filter_map(|pair| doors.contacts.current.get(pair))
                    .any(|contact| contact.impulse > 0.);
            }
        }
        let positions = [pos(&app, &amber), pos(&app, &coral)];
        println!("{key}: {positions:?} {crossed:?}");
        if key == "d" {
            assert!(
                hit_before_transfer,
                "expected mapped contact before either crossing"
            );
            assert_eq!(crossed, [1, 0]);
            assert!(positions[0].y > -2.5 && positions[1].y > positions[0].y + 0.72);
        }
    }
    assert_eq!(crossed, [2, 1]);
    assert!(pos(&app, &coral).x < -1.);
    assert!(pos(&app, &amber).x + 0.72 < pos(&app, &coral).x);
    assert_eq!([id(&app, &amber), id(&app, &coral)], [a, b]);
}

#[test]
#[ignore = "requires BLOCKLOOM_PORTAL_FIXTURES from the portal_lab example"]
fn the_rider_launches_on_deck_velocity_alone_and_lands_in_the_other_room() {
    ride(false);
}

#[test]
#[ignore = "requires BLOCKLOOM_PORTAL_FIXTURES from the portal_lab example"]
fn the_first_person_view_and_backwards_input_follow_both_turns() {
    ride(true);
}

fn ride(camera: bool) {
    let (mut app, [rider, deck]) = load("rider", ["Rider", "Deck"]);
    let entity = id(&app, &rider);
    // Enable the player's view and camera-relative input without a GPU.
    if camera {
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
        advance(&mut app);
    }
    let check_view = |app: &mut App, direction: Vec3| {
        if camera {
            let mut query = app
                .world_mut()
                .query_filtered::<&Transform, With<crate::world::WorldCamera>>();
            let eye = query.single(app.world()).unwrap();
            let expected = pos(app, &rider) + Vec3::Y * 0.7;
            assert!(eye.translation.abs_diff_eq(expected, 0.005), "{eye:?}");
            assert!(eye.forward().abs_diff_eq(direction, 0.001), "{eye:?}");
        }
    };
    check_view(&mut app, Vec3::NEG_Z);
    assert_eq!(motor::support_of(&rider).as_ref(), Some(&deck));
    press(&mut app, "e");
    let mut transfers = 0;
    let mut jumps = 0;
    let mut previous = pos(&app, &rider);
    for tick in 1..=180 {
        let doors = advance(&mut app);
        let crossing = doors.receipts.contains_key(&entity);
        transfers += usize::from(crossing);
        jumps += usize::from(motor::read_number(&rider, "jumped") > 0.);
        let p = pos(&app, &rider);
        if crossing {
            assert_eq!(jumps, 1);
            assert_eq!(motor::read_number(&rider, "grounded"), 0.);
            assert_eq!(motor::support_of(&rider), None);
            assert!((20.0..20.1).contains(&p.x), "tick {tick}: {p:?}");
        }
        if tick % 15 == 0 || crossing {
            println!("tick {tick}: rider {p:?}, deck {:?}", pos(&app, &deck));
        }
        if (95..=123).contains(&tick) && !crossing {
            // The deck stopped at tick 90. The rider still carries its point velocity.
            let travel = if transfers == 0 {
                previous.z - p.z
            } else {
                p.x - previous.x
            };
            let speed = travel * 60.;
            assert!(
                (speed - 4.).abs() < 0.1,
                "tick {tick}: {speed} m/s at {p:?}"
            );
        }
        previous = p;
    }
    assert_eq!((jumps, transfers), (1, 1));
    assert_eq!(id(&app, &rider), entity);
    assert_eq!(motor::read_number(&rider, "grounded"), 1.);
    assert!(previous.x > 20.5 && previous.z.abs() < 0.01, "{previous:?}");
    assert!((previous.y - 0.88).abs() < 0.05, "{previous:?}");
    check_view(&mut app, Vec3::X);

    // Walk backwards in camera space, then ride the same deck home.
    for tick in 1..=90 {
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
        let doors = advance(&mut app);
        transfers += usize::from(doors.receipts.contains_key(&entity));
        let p = pos(&app, &rider);
        if tick % 10 == 0 {
            println!("return {tick}: {p:?}");
        }
        if p.x.abs() < 0.1 && p.z > 1.25 {
            break;
        }
    }
    blockloom_core::sense::publish(default());
    for _ in 0..15 {
        advance(&mut app);
    }
    assert_eq!(transfers, 2);
    assert_eq!(motor::support_of(&rider).as_ref(), Some(&deck));
    let start = pos(&app, &rider);
    press(&mut app, "q");
    for _ in 0..105 {
        advance(&mut app);
        assert_eq!(motor::support_of(&rider).as_ref(), Some(&deck));
    }
    let travel = pos(&app, &rider) - start;
    assert!(travel.distance(6. * Vec3::Z) < 0.03, "{travel:?}");
    check_view(&mut app, Vec3::NEG_Z);
}

#[test]
#[ignore = "requires BLOCKLOOM_PORTAL_FIXTURES from the portal_lab example"]
fn the_shuttle_picks_up_a_resting_orb_and_resumes_after_a_skipped_return() {
    use blockloom_core::{physics::doorway::Side, tilemap::PortalMotion};
    let (mut app, [orb, gate, rim, camera]) =
        load("sweep", ["Orb", "Moving gate", "Rim", "Camera"]);
    let owner = id(&app, &orb);
    let handle = |app: &App| {
        app.world()
            .get::<rp::RapierRigidBodyHandle>(owner)
            .unwrap()
            .0
    };
    let body = handle(&app);
    let initial = pos(&app, &camera);
    let mut crossings = Vec::new();
    for tick in 31..=1740 {
        match tick {
            300 => press(&mut app, "h"),
            660 => press(&mut app, "2"),
            730 => press(&mut app, "3"),
            780 => press(&mut app, "r"),
            900 => press(&mut app, "1"),
            _ => {}
        }
        let doors = advance(&mut app);
        let time = doors.elapsed;
        let event = doors.receipts.get(&owner).copied();
        let at = pos(&app, &orb);
        let v = speed(&app, &orb).linear;
        let expected = -3.2 - 2. * PortalMotion::default().segment(time).displacement as f32;
        for name in [&gate, &rim] {
            let x = pos(&app, name).x;
            assert!(
                (expected - x).abs() < 0.001,
                "tick {tick}: {name} at {x}, expected {expected}"
            );
        }
        assert_eq!(body, handle(&app));
        assert_eq!(id(&app, &orb), owner);
        assert!(at.yz().length() < 0.001, "tick {tick}: {at:?}");
        if let Some(event) = event {
            let instant = time - f64::from(1. - event.fraction) / 60.;
            let outbound = crossings.len() % 2 == 0;
            let speed = Vec3::X * 2.;
            let (side, incoming, outgoing, work) = if outbound {
                (Side::A, Vec3::ZERO, speed, 4.)
            } else {
                (Side::B, -speed, Vec3::ZERO, -4.)
            };
            assert_eq!(event.side, side);
            assert!(
                event.incoming.linear.abs_diff_eq(incoming, 0.001),
                "{event:?}"
            );
            assert!(
                event.outgoing.linear.abs_diff_eq(outgoing, 0.001),
                "{event:?}"
            );
            assert!(event.linear_bias.abs_diff_eq(speed, 0.0001), "{event:?}");
            assert!((event.transport_work - work).abs() < 0.004, "{event:?}");
            println!("sweep {instant:.5}s {side:?} {at:?} {v:?} {work} J");
            crossings.push(instant);
        }
        if matches!(tick, 360..=450 | 1210..=1410 | 1690..=1740) {
            assert!(
                (at.x + 3.5).abs() < 0.045 && v.length() < 0.001,
                "tick {tick}: {at:?} {v:?}"
            );
        }
        if (600..=1090).contains(&tick) {
            assert!(
                (at.x - 4.6).abs() < 0.03 && v.length() < 0.001,
                "tick {tick}: {at:?} {v:?}"
            );
        }
        match tick {
            666 => assert!(pos(&app, &camera).x < -6.),
            736 => {
                let eye = app.world().get::<Transform>(id(&app, &camera)).unwrap();
                for target in [at, Vec3::X * 1.6] {
                    assert!(eye.forward().dot((target - eye.translation).normalize()) > 0.88);
                }
            }
            906 => assert!(pos(&app, &camera).abs_diff_eq(initial, 0.001)),
            _ => {}
        }
    }
    let expected = [0.635, 3.85, 8.15, 19.85, 24.15, 27.85];
    assert_eq!(crossings.len(), expected.len(), "{crossings:?}");
    for (at, target) in crossings.into_iter().zip(expected) {
        assert!(
            (at - target).abs() < 0.023,
            "crossing at {at}s, expected {target}s"
        );
    }
}

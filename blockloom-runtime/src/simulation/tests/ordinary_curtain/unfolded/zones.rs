//! A trigger must only see the part of the material present in its room.
use super::*;
use blockloom_core::physics::{ContactKind, ContactPhase};

#[test]
fn sensors_see_only_the_material_on_their_side_of_the_opening() {
    for yaw in [0., 37.] {
        let (mut p, map) = rooms(&default(), 60, 0., Some(yaw));
        for (name, pose, x) in [
            ("a", Transform::IDENTITY, -0.19),
            ("b", map, 0.19),
            ("hidden_a", Transform::IDENTITY, 0.19),
            ("hidden_b", map, -0.19),
        ] {
            let mut zone = ball(
                name,
                pose.transform_point(Vec3::new(x, -0.25, 0.)),
                0.05,
                1.,
            );
            zone.components.set_physics(Physics {
                body: BodyKind::Static,
                trigger: true,
                ..zone.physics()
            });
            p.add_actor(zone);
        }
        crate::contacts::listen_for_stays(p.actor_mut("cloth").unwrap());
        let mut app = play(p);
        let mut collider = None;
        for i in 0..4 {
            advance(&mut app);
            let events = app
                .world_mut()
                .non_send_mut::<Engine>()
                .contacts
                .deliver(u64::MAX);
            let mut zones = Vec::new();
            for event in events {
                let seen = event.seen_by("cloth").unwrap();
                assert_eq!(seen.kind, ContactKind::Trigger);
                assert_eq!(
                    seen.phase,
                    if i == 0 {
                        ContactPhase::Enter
                    } else {
                        ContactPhase::Stay
                    }
                );
                assert_eq!(
                    *collider.get_or_insert(seen.a.collider.clone()),
                    seen.a.collider
                );
                zones.push(seen.b.actor.clone());
            }
            zones.sort();
            assert_eq!(zones, ["a", "b"], "{yaw} degrees, tick {i}");
            assert_eq!(measurement(&app).normal_impulse, 0.);
        }
    }
}

#[test]
fn a_trigger_can_follow_the_same_sheet_through_a_turned_cut() {
    let (mut p, _) = rooms(&default(), 60, 0., Some(37.));
    let mut probe = ball("probe", Vec3::new(-0.69, -0.337, 0.), 0.04, 0.2);
    probe.components.set_physics(Physics {
        trigger: true,
        ..probe.physics()
    });
    crate::contacts::listen_for_stays(&mut probe);
    p.add_actor(probe);
    let mut app = play(p);
    let body = who(&app, "probe");
    launch(&mut app, "probe", Vec3::X * 1.38);
    let mut phases = Vec::new();
    let mut collider = None;
    let mut crossings = 0;
    for tick in 0..60 {
        advance(&mut app);
        let door = app.world().resource::<Doorways3>();
        crossings += usize::from(door.receipts.contains_key(&body));
        let reports = app
            .world_mut()
            .non_send_mut::<Engine>()
            .contacts
            .deliver(u64::MAX);
        for report in reports {
            let seen = report.seen_by("cloth").unwrap();
            assert_eq!(seen.kind, ContactKind::Trigger);
            assert_eq!(seen.b.actor, "probe");
            assert_eq!(
                *collider.get_or_insert(seen.a.collider.clone()),
                seen.a.collider
            );
            assert!(seen.payload.is_none());
            phases.push((tick, seen.phase));
        }
        let touching = phases
            .last()
            .is_some_and(|(_, phase)| *phase != ContactPhase::Exit);
        assert_eq!(
            app.world()
                .non_send::<Engine>()
                .contacts
                .active_pairs()
                .count(),
            usize::from(touching)
        );
        assert_eq!(measurement(&app).normal_impulse, 0.);
    }
    assert_eq!(crossings, 1);
    assert!(phases.len() >= 44, "{phases:?}");
    assert_eq!(phases.first().unwrap().1, ContactPhase::Enter);
    assert_eq!(phases.last().unwrap().1, ContactPhase::Exit);
    for i in 1..phases.len() - 1 {
        assert_eq!(
            phases[i],
            (phases[0].0 + i, ContactPhase::Stay),
            "{phases:?}"
        );
    }
}

#[test]
fn a_detector_above_the_lintel_cannot_see_through_the_wall() {
    let (mut p, map) = rooms(&free_sheet(), 60, 0., Some(37.));
    let placement = p.actor_mut("cloth").unwrap().components.placement_mut();
    placement.position = [-0.04, 2., 0.];
    placement.rotation[1] = 90.;
    for (name, y) in [("jamb", 1.70), ("through", 1.32)] {
        let mut sensor = ball(name, map.transform_point(Vec3::new(0.035, y, 0.)), 0.1, 1.);
        sensor.components.set_physics(Physics {
            body: BodyKind::Static,
            trigger: true,
            ..sensor.physics()
        });
        p.add_actor(sensor);
    }
    let mut app = play(p);
    advance(&mut app);
    let events = app
        .world_mut()
        .non_send_mut::<Engine>()
        .contacts
        .deliver(u64::MAX);
    assert_eq!(events.len(), 1, "{events:?}");
    let event = events[0].seen_by("cloth").unwrap();
    assert_eq!(event.kind, ContactKind::Trigger);
    assert_eq!(event.phase, ContactPhase::Enter);
    assert_eq!(event.b.actor, "through");
}

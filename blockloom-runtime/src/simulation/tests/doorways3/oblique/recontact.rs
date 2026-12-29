//! The moving stop leaves and returns within one fixed tick.
use super::*;
use crate::controller::KinematicPath;

#[derive(Resource)]
struct Recess(Vec<(f32, Vec3)>);

fn drive(mut commands: Commands, engine: NonSend<Engine>, path: Res<Recess>) {
    commands
        .entity(engine.entities["stop"])
        .insert(KinematicPath(path.0.clone()));
}

fn run_cycle(linked: bool, sensor: bool) -> Vec<(u32, ContactPhase)> {
    let (mut project, frame) = scene(Some(TILT));
    let (base, frame) = if linked {
        (0., frame)
    } else {
        (-2.5, Transform::IDENTITY)
    };
    let start = Vec3::X * (base - 0.1);
    let along = |gap: f32| frame.transform_point(Vec3::X * (base + 0.65 + gap));
    let mut ball = cuboid("ball", start.to_array(), [0.5; 3], BodyKind::Dynamic);
    ball.components.set_visual(Visual::Sphere {
        radius: 0.25,
        color: "#ffffff".into(),
    });
    ball.components.set_physics(Physics {
        mass: Some(1.),
        ..ball.physics()
    });
    let gap = if sensor { -0.003 } else { 0. };
    let mut stop = cuboid(
        "stop",
        along(gap).to_array(),
        [1., 0.8, 0.6],
        BodyKind::Kinematic,
    );
    let (x, y, z) = frame.rotation.to_euler(EulerRot::XYZ);
    stop.components.placement_mut().rotation = [x, y, z].map(f32::to_degrees);
    project.add_actor(ball);
    project.add_actor(stop);
    let mut app = run(project);
    if sensor {
        let zone = id(&app, "stop");
        app.world_mut().entity_mut(zone).insert(rp::Sensor);
    } else {
        launch(&mut app, "ball", Vec3::X * 0.25);
    }
    let mut phases = Vec::new();
    for tick in 0..4 {
        if tick == 2 {
            app.insert_resource(Recess(vec![(0.25, along(0.02)), (0.75, along(gap))]));
            app.add_systems(
                FixedUpdate,
                drive
                    .after(crate::world::SimulationSet)
                    .before(crate::doorways3::sync),
            );
        } else if tick == 3 {
            app.world_mut().resource_mut::<Recess>().0.clear();
        }
        app.update();
        let doors = app.world().resource::<Doorways3>();
        assert_eq!(doors.stopped, None);
        if tick == 2 {
            assert_eq!(doors.accepted_intervals.len(), 3);
        }
        check(pos(&app, "ball"), start, SKIN);
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        assert_eq!(engine.contacts.pairs_between("ball", "stop"), 1);
        for e in engine.contacts.deliver(u64::MAX) {
            assert_eq!(
                e.kind == blockloom_core::physics::ContactKind::Trigger,
                sensor
            );
            if sensor {
                assert!(e.payload.is_none());
            }
            if e.phase == ContactPhase::Enter && !sensor {
                let hit = e.seen_by("ball").unwrap().payload.unwrap();
                let expected = if tick == 0 { -0.25 } else { 0. };
                check(hit.relative_velocity.into(), Vec3::X * expected, SINGLE);
                check(hit.points[0].point.into(), Vec3::X * (base + 0.15), SINGLE);
            }
            phases.push((tick, e.phase));
        }
    }
    phases
}

#[test]
fn a_retracting_stop_preserves_both_transitions_within_one_tick() {
    let local = run_cycle(false, false);
    let linked = run_cycle(true, false);
    eprintln!("ordinary {local:?}, linked {linked:?}");
    assert_eq!(
        &local[2..4],
        &[(2, ContactPhase::Exit), (2, ContactPhase::Enter)]
    );
    assert_eq!(local, linked);
}

#[test]
fn a_mapped_trigger_can_leave_and_return_before_writeback() {
    for linked in [false, true] {
        let phases = run_cycle(linked, true);
        assert_eq!(
            &phases[2..4],
            &[(2, ContactPhase::Exit), (2, ContactPhase::Enter)]
        );
    }
}

#[test]
fn a_glancing_impact_that_ends_before_writeback_keeps_its_impulse_and_exit() {
    let trial = |linked| {
        let (mut project, map) = scene(Some(TILT));
        let (base, map) = if linked {
            (0., map)
        } else {
            (-2.5, Transform::IDENTITY)
        };
        for (name, x, mass) in [("a", base - 0.1, 1.), ("b", base + 0.1, 4.)] {
            let mut at = Vec3::X * x;
            if name == "b" {
                at = map.transform_point(at);
            }
            let mut body = cuboid(name, at.to_array(), [0.2; 3], BodyKind::Dynamic);
            body.components.set_visual(Visual::Sphere {
                radius: 0.1,
                color: "#ffffff".into(),
            });
            body.components.set_physics(Physics {
                lock_rotation: true,
                mass: Some(mass),
                ..body.physics()
            });
            project.add_actor(body);
        }
        // A remote arm selects the same three solver times in both worlds.
        let arm = Vec3::new(-3., -2., 2.);
        project.add_actor(cuboid(
            "stop",
            arm.to_array(),
            [0.2; 3],
            BodyKind::Kinematic,
        ));
        let mut app = run(project);
        app.insert_resource(Recess(vec![(0.25, arm), (0.75, arm)]));
        app.add_systems(
            FixedUpdate,
            drive
                .after(crate::world::SimulationSet)
                .before(crate::doorways3::sync),
        );
        let tangent = 5.;
        launch(&mut app, "a", Vec3::new(0.25, tangent, 0.));
        app.update();
        let d = app.world().resource::<Doorways3>();
        assert_eq!(d.stopped, None);
        assert!(d.receipts.is_empty());
        assert_eq!(d.accepted_intervals.len(), 3);
        // The last sample is separated but still inside Rapier's prediction band.
        let at = d.accepted_intervals[0] + d.accepted_intervals[1];
        let gap = Vec3::new(0.2, tangent * at, 0.).length() - 0.2;
        assert!((0.009..0.01).contains(&gap));
        let total = d.impulses.values().sum::<f32>();
        let velocity = speed(&app, "a").linear;
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        let events = engine.contacts.deliver(u64::MAX);
        let phases: Vec<_> = events.iter().map(|e| e.phase).collect();
        eprintln!("linked {linked}, glancing {phases:?}, impulse {total}, velocity {velocity}");
        assert_eq!(engine.contacts.pairs_between("a", "b"), 0);
        assert_eq!(phases, [ContactPhase::Enter, ContactPhase::Exit]);
        assert!((total - 0.2).abs() < 0.001);
        let hit = events[0].seen_by("a").unwrap().payload.unwrap();
        assert_eq!(hit.points.len(), 1);
        assert!((hit.impulse - total).abs() < 1e-6);
        check(hit.points[0].point.into(), Vec3::X * base, SINGLE);
        check(
            hit.relative_velocity.into(),
            Vec3::new(-0.25, -tangent, 0.),
            SINGLE,
        );
        check(hit.normal.into(), Vec3::X, SINGLE);
        let other = events[0].seen_by("b").unwrap().payload.unwrap();
        check(
            other.points[0].point.into(),
            map.transform_point(Vec3::X * base),
            SINGLE,
        );
        check(
            other.relative_velocity.into(),
            map.rotation * Vec3::new(0.25, tangent, 0.),
            SINGLE,
        );
        check(other.normal.into(), -(map.rotation * Vec3::X), SINGLE);
        velocity
    };
    check(trial(false), trial(true), SINGLE);
}

// Contact onset must agree even inside Rapier's ordinary prediction band.
#[test]
fn a_five_millimetre_gap_transfers_nothing_until_impact() {
    for linked in [false, true] {
        let (mut project, map) = scene(Some(TILT));
        let (base, map) = if linked {
            (0., map)
        } else {
            (-2.5, Transform::IDENTITY)
        };
        let start = Vec3::X * (base - 0.505);
        let centre = Vec3::X * (base + 0.5);
        project.add_actor(crate_at("a", start, Quat::IDENTITY, 1., true));
        project.add_actor(crate_at(
            "b",
            map.transform_point(centre),
            map.rotation,
            4.,
            true,
        ));
        let mut app = run(project);
        app.update();
        let pairs = |app: &App| {
            app.world()
                .non_send::<Engine>()
                .contacts
                .pairs_between("a", "b")
        };
        let d = app.world().resource::<Doorways3>();
        eprintln!(
            "linked {linked}, at rest {:?} contacts {}",
            d.accepted_intervals,
            pairs(&app)
        );
        assert_eq!(d.stopped, None);
        assert_eq!(pairs(&app), 0);
        launch(&mut app, "a", Vec3::X * 1.25);
        app.update();
        let d = app.world().resource::<Doorways3>();
        assert_eq!(d.stopped, None);
        let velocity = Vec3::X * 0.25;
        let hit = 0.005 / 1.25;
        eprintln!(
            "linked {linked}, impact {:?} impulse {:?} a {:?} b {:?}",
            d.accepted_intervals,
            d.impulses,
            speed(&app, "a").linear,
            speed(&app, "b").linear
        );
        assert_eq!(pairs(&app), 1);
        assert_eq!(d.accepted_intervals.len(), 2);
        assert!((d.accepted_intervals[0] - hit).abs() < 1e-6);
        assert!((d.impulses.values().sum::<f32>() - 1.).abs() < SINGLE);
        check(speed(&app, "a").linear, velocity, SINGLE);
        check(speed(&app, "b").linear, map.rotation * velocity, SINGLE);
        check(
            pos(&app, "a"),
            centre - Vec3::X + velocity * (DT - hit),
            SINGLE,
        );
        check(
            pos(&app, "b"),
            map.transform_point(centre + velocity * (DT - hit)),
            SINGLE,
        );
    }
}

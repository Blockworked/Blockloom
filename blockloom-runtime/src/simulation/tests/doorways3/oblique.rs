//! Study 455. Compare live mapped rows against ordinary Rapier in one room.
use super::*;
use crate::doorways3::Doorways3;
use blockloom_core::physics::doorway::Side;
use blockloom_core::tilemap::ContinuousPortal;

const TILT: [f32; 3] = [17., 37., -11.];
const DT: f32 = 1. / 60.;
const SINGLE: f32 = 1e-4;
const COUPLED: f32 = 0.01;
const SKIN: f32 = 0.001;
const RELATIVE_ENERGY: f32 = 1e-3;

// Construct the independent hall-to-vault placement from the authored face turn.
fn scene(angles: Option<[f32; 3]>) -> (Project, Transform) {
    let mut project = rooms(RoomFace::Back);
    let vault = Vec3::new(5., 0., 0.);
    project
        .actor_mut("vault")
        .unwrap()
        .components
        .placement_mut()
        .position = (vault + 4. * Vec3::Z).to_array();
    let hall = project.actor_mut("hall").unwrap();
    let mut room = hall.components.room().unwrap().clone();
    let frame = if let Some(to_rotation) = angles {
        room.doorway_3d.continuous = Some(ContinuousPortal {
            to_rotation,
            ..default()
        });
        let [x, y, z] = to_rotation.map(f32::to_radians);
        let face = Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2);
        Transform::from_translation(vault)
            .with_rotation(Quat::from_euler(EulerRot::XYZ, x, y, z) * face)
    } else {
        room.doorway_3d.to.clear();
        Transform::IDENTITY
    };
    hall.components.insert(ActorComponent::Room { room });
    (project, frame)
}

fn crate_at(name: &str, at: Vec3, rotation: Quat, mass: f32, lock: bool) -> Actor {
    let mut actor = cuboid(name, at.to_array(), [1., 0.8, 0.6], BodyKind::Dynamic);
    let (x, y, z) = rotation.to_euler(EulerRot::XYZ);
    actor.components.placement_mut().rotation = [x, y, z].map(f32::to_degrees);
    actor.components.set_physics(Physics {
        mass: Some(mass),
        lock_rotation: lock,
        ..actor.physics()
    });
    actor
}

// Apply the same contact stiffness and iteration budget in the two Rapier worlds.
fn impact(project: Project) -> App {
    let room = project.actor("hall").unwrap().components.room().unwrap();
    if room.doorway_3d.continuous.is_some() {
        return run(project);
    }
    let mut app = run(project);
    crate::doorways3::configure_reference(app.world_mut());
    app
}

#[track_caller]
fn check(a: Vec3, b: Vec3, tolerance: f32) {
    assert!(
        a.distance(b) <= tolerance,
        "{a:?} vs {b:?}, limit {tolerance}"
    );
}

// A fixed portal supplies no work. Total contact work equals the kinetic change.
#[track_caller]
fn check_loss(before: f32, after: f32, expected: f32, work: f32) {
    let loss = before - after;
    let tolerance = RELATIVE_ENERGY * expected;
    assert!(
        loss > 0. && (loss - expected).abs() < tolerance && (work + loss).abs() < tolerance,
        "lost {loss} J, expected {expected} J, contact work {work} J"
    );
}

fn glancing_pair(angles: Option<[f32; 3]>, orientation: Quat, offset: Vec3) -> (App, Transform) {
    let (mut project, frame) = scene(angles);
    let mut ball = crate_at(
        "ball",
        orientation * (offset - 0.25 * Vec3::X),
        Quat::IDENTITY,
        1.,
        false,
    );
    ball.components.set_visual(Visual::Sphere {
        radius: 0.25,
        color: "#ffffff".into(),
    });
    project.add_actor(ball);
    project.add_actor(crate_at(
        "box",
        frame.transform_point(orientation * (0.5 * Vec3::X)),
        frame.rotation * orientation,
        3.,
        false,
    ));
    let mut app = impact(project);
    launch(&mut app, "ball", orientation * (2. * Vec3::X));
    (app, frame)
}

#[test]
fn off_centre_impact_on_a_rotated_unequal_mass_crate_matches_one_room() {
    let orientation = Quat::from_rotation_y(13_f32.to_radians());
    let n = orientation * Vec3::X;
    let offset = Vec3::new(0., 0.2, 0.13);
    let initial = 2. * n;
    // Principal moments of the 3 kg cuboid, in its local axes at impact.
    let ix = 3. * (0.8 * 0.8 + 0.6 * 0.6) / 12.;
    let iy = 3. * (1. + 0.6 * 0.6) / 12.;
    let iz = 3. * (1. + 0.8 * 0.8) / 12.;
    let inverse_mass = 1. + 1. / 3. + offset.z.powi(2) / iy + offset.y.powi(2) / iz;
    let impulse = 2. / inverse_mass;
    let angular = orientation * Vec3::new(0., offset.z / iy, -offset.y / iz) * impulse;
    let trial = |angles| {
        let (mut app, frame) = glancing_pair(angles, orientation, offset);
        app.update();
        let ball = speed(&app, "ball");
        let target = speed(&app, "box");
        let linear = frame.rotation.inverse() * target.linear;
        let spin = frame.rotation.inverse() * target.angular;
        let events = app
            .world_mut()
            .non_send_mut::<Engine>()
            .contacts
            .deliver(u64::MAX);
        assert_eq!(events.len(), 1, "{events:?}");
        let hit = events[0].seen_by("ball").unwrap().payload.unwrap();
        assert_eq!(hit.other_frame_3d.is_some(), angles.is_some());
        assert_eq!(hit.points.len(), 1);
        assert!(hit.points[0].separation.abs() < SKIN);
        // The ordinary API reconstructs the anchors at readback. A mapped hit records impact.
        let witness = if angles.is_some() {
            orientation * offset
        } else {
            let at = app.world().get::<PhysicsPose>(id(&app, "box")).unwrap().0;
            let cube_point = at.transform_point(offset - 0.5 * Vec3::X);
            let ball_point = pos(&app, "ball") + 0.25 * n;
            (cube_point + ball_point) * 0.5
        };
        check(hit.points[0].point.into(), witness, SKIN);
        check(hit.normal.into(), n, SINGLE);
        check(
            ball.linear + 3. * linear,
            initial,
            SINGLE * initial.length(),
        );
        check(ball.angular, Vec3::ZERO, SINGLE);
        assert!((hit.impulse - impulse).abs() < SINGLE, "{hit:?}");
        check(ball.linear, initial - impulse * n, SINGLE);
        check(linear, n * (impulse / 3.), SINGLE);
        check(spin, angular, SINGLE);
        let lever = orientation * (offset - 0.5 * Vec3::X);
        let angular_momentum =
            orientation * (Vec3::new(ix, iy, iz) * (orientation.inverse() * spin));
        let push = hit.impulse * n;
        check(angular_momentum, lever.cross(push), SINGLE);
        // Each body's work uses its own material point velocity averaged across the impulse.
        let ball_point = ball.linear + ball.angular.cross(0.25 * n);
        let box_point = linear + spin.cross(lever);
        let ball_work = -0.5 * push.dot(initial + ball_point);
        let box_work = 0.5 * push.dot(box_point);
        let initial_energy = 0.5 * initial.length_squared();
        let sphere_inertia = 2. * 0.25 * 0.25 / 5.;
        let ball_energy =
            0.5 * (ball.linear.length_squared() + sphere_inertia * ball.angular.length_squared());
        let box_energy = 0.5 * (3. * linear.length_squared() + spin.dot(angular_momentum));
        assert!((ball_energy - initial_energy - ball_work).abs() < SINGLE);
        assert!((box_energy - box_work).abs() < SINGLE);
        check_loss(
            initial_energy,
            ball_energy + box_energy,
            0.5 * impulse * initial.dot(n),
            ball_work + box_work,
        );
        [ball.linear, linear, spin]
    };
    let reference = trial(None);
    for angles in [TILT, [-23., 1., 45.], [0., -37., 0.]] {
        let measured = trial(Some(angles));
        for (a, b) in measured.into_iter().zip(reference) {
            check(a, b, SINGLE);
        }
    }
}

#[test]
fn repeated_contacts_with_a_turning_face_track_the_unfolded_pair() {
    let orientation = Quat::from_rotation_y(13_f32.to_radians());
    let trial = |angles| {
        let (mut app, frame) = glancing_pair(angles, orientation, Vec3::new(0., 0.2, 0.13));
        let inverse = frame.rotation.inverse();
        let mut trace = Vec::new();
        for tick in 1..=12 {
            app.update();
            let doors = app.world().resource::<Doorways3>();
            assert_eq!(doors.stopped, None);
            assert!(doors.receipts.is_empty());
            let at = app.world().get::<PhysicsPose>(id(&app, "box")).unwrap().0;
            let sphere = pos(&app, "ball");
            let centre = inverse * (at.translation - frame.translation);
            let normal = inverse * at.rotation * Vec3::X;
            let gap = (centre - sphere).dot(normal) - 0.75;
            assert!(gap.abs() <= SKIN, "tick {tick}, gap {gap}, {angles:?}");
            let ball = speed(&app, "ball").linear;
            let target = speed(&app, "box");
            let linear = inverse * target.linear;
            check(
                ball + 3. * linear,
                orientation * (2. * Vec3::X),
                2. * SINGLE,
            );
            trace.push((
                [sphere, centre, normal],
                [ball, linear, inverse * target.angular],
            ));
        }
        trace
    };
    let reference = trial(None);
    for ((p, v), (expected_p, expected_v)) in trial(Some(TILT)).into_iter().zip(reference) {
        for (a, b) in p.into_iter().zip(expected_p) {
            check(a, b, SKIN);
        }
        for (a, b) in v.into_iter().zip(expected_v) {
            check(a, b, COUPLED);
        }
    }
}

#[test]
fn a_y_locked_target_responds_in_its_own_axes_at_45_degrees() {
    // Unfold into the target room so the ordinary control keeps the same Y lock.
    let n = Vec3::new(0., -1., 1.).normalize();
    let mobile = n.with_y(0.);
    let impulse = 2. / (1. + mobile.length_squared() / 3.);
    let trial = |angles: Option<[f32; 3]>| {
        let (mut project, frame) = scene(angles);
        let approach = if angles.is_some() { Vec3::X } else { n };
        for (name, at, mass) in [
            ("ball", -0.2 * approach, 1.),
            ("target", frame.translation + 0.8 * n, 3.),
        ] {
            let mut actor = crate_at(name, at, Quat::IDENTITY, mass, true);
            actor.components.set_visual(Visual::Sphere {
                radius: 0.5,
                color: "#ffffff".into(),
            });
            project.add_actor(actor);
        }
        let mut app = impact(project);
        let target = id(&app, "target");
        app.world_mut()
            .entity_mut(target)
            .insert(rp::LockedAxes::ROTATION_LOCKED | rp::LockedAxes::TRANSLATION_LOCKED_Y);
        launch(&mut app, "ball", 2. * approach);
        app.update();
        let incoming = frame.rotation * speed(&app, "ball").linear;
        let outgoing = speed(&app, "target").linear;
        assert_eq!(outgoing.y, 0.);
        check(incoming, (2. - impulse) * n, SINGLE);
        check(outgoing, (impulse / 3.) * mobile, SINGLE);
        let reaction = incoming + 3. * outgoing - 2. * n;
        check(reaction, impulse * (mobile - n), SINGLE);
        assert!(reaction.dot(outgoing).abs() < SINGLE);
        let energy = 0.5 * (incoming.length_squared() + 3. * outgoing.length_squared());
        let work = 0.5 * impulse * ((outgoing - incoming).dot(n) - 2.);
        check_loss(2., energy, 0.5 * impulse * 2., work);
        [incoming, outgoing]
    };
    let reference = trial(None);
    for (a, b) in trial(Some([45., 0., 0.])).into_iter().zip(reference) {
        check(a, b, SINGLE);
    }
}

#[test]
fn a_local_push_activates_a_separating_far_contact_and_can_prevent_transfer() {
    let orientation = Quat::from_rotation_y(13_f32.to_radians());
    let n = orientation * Vec3::X;
    let names = ["near", "middle", "far"];
    for (masses, start) in [
        ([1., 2., 4.], [6., 0., 0.1]),
        ([1., 2., 4.], [9., 6., -7.]),
        ([1.; 3], [1., 0., 0.1]),
        ([1., 3., 64.], [4., 0., 0.]),
        ([1., 2., 4.], [8., 0., -2.]),
        ([1., 2., 4.], [6., 0., 2.02]),
    ] {
        let momentum: f32 = masses.into_iter().zip(start).map(|(m, v)| m * v).sum();
        let mass = masses.iter().sum::<f32>();
        // A far body outrunning the near pair carries no impulse, even at zero gap.
        let near = (masses[0] * start[0] + masses[1] * start[1]) / (masses[0] + masses[1]);
        let expected = if near > start[2] {
            [momentum / mass; 3]
        } else {
            [near, near, start[2]]
        };
        let impulses = [
            masses[0] * (start[0] - expected[0]),
            masses[2] * (expected[2] - start[2]),
        ];
        let kinetic = |v: [f32; 3]| {
            masses
                .into_iter()
                .zip(v)
                .map(|(m, u)| 0.5 * m * u * u)
                .sum::<f32>()
        };
        let trial = |angles| {
            let (mut project, frame) = scene(angles);
            let frames = [Transform::IDENTITY, Transform::IDENTITY, frame];
            for i in 0..3 {
                let at = (i as f32 - 1.06) * n;
                let t = frames[i];
                project.add_actor(crate_at(
                    names[i],
                    t.transform_point(at),
                    t.rotation * orientation,
                    masses[i],
                    true,
                ));
            }
            let mut app = impact(project);
            for i in 0..3 {
                launch(&mut app, names[i], frames[i].rotation * (start[i] * n));
            }
            app.update();
            let owner = id(&app, "middle");
            assert!(
                !app.world()
                    .resource::<Doorways3>()
                    .receipts
                    .contains_key(&owner)
            );
            let mut engine = app.world_mut().non_send_mut::<Engine>();
            for other in ["near", "far"] {
                assert_eq!(engine.contacts.pairs_between("middle", other), 1);
            }
            let events = engine.contacts.deliver(u64::MAX);
            assert_eq!(events.len(), 2, "{events:?}");
            let mut loads = [f32::NAN; 2];
            for event in events {
                let seen = event.seen_by("middle").unwrap();
                let i = usize::from(seen.b.actor == "far");
                let hit = seen.payload.unwrap();
                check(hit.normal.into(), if i == 0 { -n } else { n }, SINGLE);
                loads[i] = hit.impulse;
            }
            let mut result = [Vec3::ZERO; 3];
            let mut total = Vec3::ZERO;
            let mut energy = 0.;
            let mut last = None;
            for i in 0..3 {
                let t = frames[i];
                let v = speed(&app, names[i]);
                let at = t.rotation.inverse() * (pos(&app, names[i]) - t.translation);
                if let Some(prev) = last {
                    assert!(n.dot(at - prev) >= 1. - SKIN, "{prev:?} to {at:?}");
                }
                last = Some(at);
                let u = t.rotation.inverse() * v.linear;
                check(v.angular, Vec3::ZERO, SINGLE);
                check(u, n * expected[i], COUPLED);
                total += masses[i] * u;
                energy += masses[i] * u.length_squared() * 0.5;
                result[i] = u;
            }
            check(total, momentum * n, SINGLE * momentum.abs().max(1.));
            let target = kinetic(expected);
            let tolerance = (RELATIVE_ENERGY * target).max(0.5 * mass * SINGLE * SINGLE);
            assert!((energy - target).abs() < tolerance, "{energy} vs {target}");
            let mut work = [0.; 2];
            for i in 0..2 {
                assert!(
                    (loads[i] - impulses[i]).abs() < SINGLE * impulses[i].max(1.),
                    "{masses:?}, {start:?}, {angles:?}: {loads:?} vs {impulses:?}"
                );
                let before = start[i + 1] - start[i];
                let after = n.dot(result[i + 1] - result[i]);
                work[i] = 0.5 * loads[i] * (before + after);
            }
            // The separating row can do positive work while the coupled impact loses energy.
            if start[2] > start[1] && impulses[1] > 0. {
                assert!(work[1] > 0.);
            }
            check_loss(
                kinetic(start),
                energy,
                kinetic(start) - target,
                work[0] + work[1],
            );
            result
        };
        let reference = trial(None);
        for (a, b) in trial(Some(TILT)).into_iter().zip(reference) {
            check(a, b, COUPLED);
        }
    }
}

#[test]
fn authored_jamb_blocks_the_front_corner_before_the_pivot() {
    // At 36 m/s the nose goes through the jamb but the pivot stays in the hall.
    // At 72 m/s the uninterrupted pivot would also cross this tick.
    for (angles, x, v) in [
        (None, -0.55, 36.),
        (Some(TILT), -0.55, 36.),
        (Some(TILT), -0.85, 36.),
        (Some(TILT), -0.85, 72.),
    ] {
        let (mut project, _) = scene(angles);
        project.add_actor(crate_at(
            "crate",
            Vec3::new(x, 0., 0.85),
            Quat::IDENTITY,
            2.,
            true,
        ));
        project.add_actor(cuboid(
            "jamb",
            [0., 0., 1.25],
            [0.1, 3., 0.5],
            BodyKind::Static,
        ));
        let mut app = impact(project);
        launch(&mut app, "crate", v * Vec3::X + Vec3::Y);
        app.update();
        let doors = app.world().resource::<Doorways3>();
        assert_eq!(doors.stopped, None, "start {x}, speed {v}");
        assert!(doors.receipts.is_empty());
        check(pos(&app, "crate"), Vec3::new(-0.55, DT, 0.85), SKIN);
        check(speed(&app, "crate").linear, Vec3::Y, COUPLED);
        let events = app
            .world_mut()
            .non_send_mut::<Engine>()
            .contacts
            .deliver(u64::MAX);
        assert_eq!(events.len(), 1, "{events:?}");
        let event = events[0].seen_by("crate").unwrap();
        assert_eq!(event.b.actor, "jamb");
        let hit = event.payload.unwrap();
        check(hit.normal.into(), Vec3::X, SINGLE);
        assert!(
            (hit.impulse - 2. * v).abs() <= SINGLE * 2. * v,
            "angles {angles:?}, start {x}, speed {v}, hit {hit:?}"
        );
    }
}

#[test]
fn passing_beside_the_rectangle_creates_no_wall_or_transfer() {
    let (mut project, _) = scene(Some(TILT));
    let start = Vec3::new(-0.85, 0., 1.45);
    project.add_actor(crate_at("crate", start, Quat::IDENTITY, 2., true));
    let mut app = run(project);
    let v = 72. * Vec3::X;
    launch(&mut app, "crate", v);
    app.update();
    let doors = app.world().resource::<Doorways3>();
    assert_eq!(doors.stopped, None);
    assert!(doors.receipts.is_empty());
    check(pos(&app, "crate"), start + DT * v, SKIN);
    check(speed(&app, "crate").linear, v, SINGLE);
    assert!(
        app.world_mut()
            .non_send_mut::<Engine>()
            .contacts
            .deliver(u64::MAX)
            .is_empty()
    );
}

#[test]
fn an_unsupported_axis_lock_rolls_back_the_whole_trial_and_its_events() {
    let (mut project, _) = scene(Some(TILT));
    let start = -0.05 * Vec3::X;
    let remote = Vec3::new(-4., 0., 2.);
    project.add_actor(crate_at("locked", start, Quat::IDENTITY, 2., true));
    project.add_actor(crate_at("striker", remote, Quat::IDENTITY, 1., true));
    project.add_actor(cuboid(
        "wall",
        (remote + Vec3::X).to_array(),
        [1.; 3],
        BodyKind::Static,
    ));
    let mut app = run(project);
    let owner = id(&app, "locked");
    app.world_mut()
        .entity_mut(owner)
        .insert(rp::LockedAxes::ROTATION_LOCKED | rp::LockedAxes::TRANSLATION_LOCKED_Y);
    launch(&mut app, "locked", 6. * Vec3::X);
    launch(&mut app, "striker", 2. * Vec3::X + Vec3::Y);
    app.update();
    let doors = app.world().resource::<Doorways3>();
    assert!(doors.stopped.is_some_and(|reason| reason.contains("lock")));
    assert!(doors.receipts.is_empty());
    check(pos(&app, "locked"), start, SINGLE);
    check(pos(&app, "striker"), remote, SINGLE);
    check(speed(&app, "locked").linear, 6. * Vec3::X, SINGLE);
    check(
        speed(&app, "striker").linear,
        2. * Vec3::X + Vec3::Y,
        SINGLE,
    );
    let mut engine = app.world_mut().non_send_mut::<Engine>();
    assert!(!engine.contacts.is_touching("striker", "wall"));
    assert!(engine.contacts.deliver(u64::MAX).is_empty());
}

#[test]
fn ownership_receipt_splits_gravity_at_the_crossing_and_keeps_the_backend_handles() {
    let (mut project, frame) = scene(Some(TILT));
    project.add_actor(crate_at("box", -0.04 * Vec3::X, Quat::IDENTITY, 3., true));
    let g = 6. * Vec3::Z;
    project.world.gravity = g.to_array();
    let mut app = run(project);
    app.update();
    let owner = id(&app, "box");
    let handles = |app: &App| {
        (
            app.world()
                .get::<rp::RapierRigidBodyHandle>(owner)
                .unwrap()
                .0,
            app.world()
                .get::<rp::RapierColliderHandle>(owner)
                .unwrap()
                .0,
        )
    };
    let before = handles(&app);
    let v = 6. * Vec3::X;
    launch(&mut app, "box", v);
    app.update();
    let receipt = &app.world().resource::<Doorways3>().receipts[&owner];
    assert_eq!(receipt.side, Side::A);
    assert!((receipt.fraction - 0.4).abs() * DT < 1e-4);
    assert!(receipt.before.translation.x.abs() < 0.0005);
    check(
        receipt.after.translation,
        frame.transform_point(receipt.before.translation),
        0.0005,
    );
    let expected = frame.rotation * (v + g * (0.4 * DT)) + g * (0.6 * DT);
    check(speed(&app, "box").linear, expected, SINGLE);
    assert_eq!(handles(&app), before);
    assert!(
        app.world()
            .get::<rp::LockedAxes>(owner)
            .unwrap()
            .contains(rp::LockedAxes::ROTATION_LOCKED)
    );
    app.update();
    assert_eq!(id(&app, "box"), owner);
    assert_eq!(handles(&app), before);
    assert!(app.world().resource::<Doorways3>().receipts.is_empty());
    check(speed(&app, "box").linear, expected + g * DT, SINGLE);
}

#[test]
fn a_free_spinner_preserves_twist_in_both_directions_between_two_tilted_openings() {
    let turns = [21., -15., 9.];
    let [x, y, z] = turns.map(f32::to_radians);
    let hall = Transform::from_rotation(Quat::from_euler(EulerRot::XYZ, x, y, z));
    for (side, sign) in [(Side::A, 1.), (Side::B, -1.)] {
        let (mut project, vault) = scene(Some(TILT));
        let actor = project.actor_mut("hall").unwrap();
        let mut room = actor.components.room().unwrap().clone();
        room.doorway_3d.continuous.as_mut().unwrap().rotation = turns;
        actor.components.insert(ActorComponent::Room { room });
        let (from, to) = if side == Side::A {
            (hall, vault)
        } else {
            (vault, hall)
        };
        let start = -0.04 * sign * Vec3::X;
        let v = Vec3::new(6. * sign, 0.45, -0.6);
        let omega = 9. * Vec3::Z;
        project.add_actor(crate_at(
            "spinner",
            from.transform_point(start),
            from.rotation,
            3.,
            false,
        ));
        let mut app = run(project);
        let owner = id(&app, "spinner");
        launch(&mut app, "spinner", from.rotation * v);
        spin(&mut app, "spinner", from.rotation * omega);
        app.update();
        let doors = app.world().resource::<Doorways3>();
        assert_eq!(doors.stopped, None);
        let transfer = &doors.receipts[&owner];
        assert_eq!(transfer.side, side);
        assert_eq!(transfer.revision, doors.revision());
        assert_eq!(transfer.linear_bias, Vec3::ZERO);
        assert_eq!(transfer.angular_bias, Vec3::ZERO);
        assert!((transfer.fraction - 0.4).abs() * DT < SINGLE);
        let at = &app.world().get::<PhysicsPose>(owner).unwrap().0;
        check(at.translation, to.transform_point(start + v * DT), 0.0005);
        check(speed(&app, "spinner").linear, to.rotation * v, SINGLE);
        check(speed(&app, "spinner").angular, to.rotation * omega, SINGLE);
        let expected = to.rotation * Quat::from_scaled_axis(omega * DT);
        for axis in [Vec3::X, Vec3::Y] {
            check(at.rotation * axis, expected * axis, SINGLE);
        }
    }
}

#[test]
fn one_spanning_crate_bears_load_on_both_ledges() {
    let trial = |angles| {
        let (mut project, frame) = scene(angles);
        project.world.gravity = [0., -9.81, 0.];
        let start = -0.04 * Vec3::X;
        project.add_actor(crate_at("box", start, Quat::IDENTITY, 2., false));
        for (name, x, t) in [("near", -0.3, Transform::IDENTITY), ("far", 0.3, frame)] {
            let at = t.transform_point(Vec3::new(x, -0.65, 0.));
            let mut ledge = cuboid(name, at.to_array(), [0.32, 0.5, 1.], BodyKind::Static);
            ledge.components.placement_mut().rotation[1] =
                t.rotation.to_euler(EulerRot::YXZ).0.to_degrees();
            project.add_actor(ledge);
        }
        let mut app = impact(project);
        let mut loads = [0.; 2];
        for tick in 0..24 {
            app.update();
            check(pos(&app, "box"), start, SKIN);
            let mut engine = app.world_mut().non_send_mut::<Engine>();
            let events = engine.contacts.deliver(u64::MAX);
            assert_eq!(events.len(), 2, "{events:?}");
            for event in events {
                assert_eq!(
                    event.phase,
                    if tick == 0 {
                        ContactPhase::Enter
                    } else {
                        ContactPhase::Stay
                    }
                );
                let hit = event.seen_by("box").unwrap();
                let far = hit.b.actor == "far";
                let payload = hit.payload.unwrap();
                assert_eq!(payload.other_frame_3d.is_some(), far && angles.is_some());
                check(payload.normal.into(), -Vec3::Y, COUPLED);
                loads[far as usize] += payload.impulse;
            }
        }
        assert!(loads.iter().all(|&load| load > 0.), "{loads:?}");
        loads.into_iter().sum::<f32>()
    };
    let reference = trial(None);
    let measured = trial(Some([0., 37., 0.]));
    assert!(
        (reference - measured).abs() < COUPLED * reference,
        "{reference} vs {measured}"
    );
}

#[test]
fn requery_after_a_local_impact_finds_the_far_body_before_the_tick_ends() {
    let names = ["striker", "relay", "receiver"];
    let trial = |angles: Option<[f32; 3]>| {
        let (mut project, frame) = scene(angles);
        // Ordinary control starts at first touch. Each ordinary step lasts 1/4 of a tick.
        let positions = if angles.is_none() {
            project.world.fixed_rate = 240.;
            [-1.22, -0.22, 0.83]
        } else {
            [-1.32, -0.22, 0.83]
        };
        let frames = [Transform::IDENTITY, Transform::IDENTITY, frame];
        for i in 0..3 {
            let at = frames[i].transform_point(positions[i] * Vec3::X);
            project.add_actor(crate_at(names[i], at, frames[i].rotation, 1., true));
        }
        let mut app = impact(project);
        launch(&mut app, "striker", 24. * Vec3::X);
        for _ in 0..if angles.is_none() { 3 } else { 1 } {
            app.update();
        }
        let engine = app.world().non_send::<Engine>();
        for other in ["striker", "receiver"] {
            assert_eq!(engine.contacts.pairs_between("relay", other), 1);
        }
        // The first impulse gives the relay 12 m/s. The second touch is at half a tick.
        let mid = -0.22 + 0.05 + 8. * DT * 0.5;
        let mut result = [Vec3::ZERO; 3];
        for i in 0..3 {
            let inverse = frames[i].rotation.inverse();
            let velocity = inverse * speed(&app, names[i]).linear;
            let at = inverse * (pos(&app, names[i]) - frames[i].translation);
            check(velocity, 8. * Vec3::X, COUPLED);
            check(at, (mid + i as f32 - 1.) * Vec3::X, SKIN);
            result[i] = at;
        }
        result
    };
    let reference = trial(None);
    for (a, b) in trial(Some(TILT)).into_iter().zip(reference) {
        check(a, b, SKIN);
    }
}

#[test]
fn a_locked_crate_crosses_under_load_without_restarting_the_pair() {
    let (mut project, frame) = scene(Some(TILT));
    project.add_actor(crate_at("a", -0.04 * Vec3::X, Quat::IDENTITY, 1., true));
    project.add_actor(crate_at(
        "b",
        frame.transform_point(0.96 * Vec3::X),
        frame.rotation,
        3.,
        true,
    ));
    let mut app = run(project);
    let owner = id(&app, "a");
    launch(&mut app, "a", 6. * Vec3::X);
    let mut crossings = 0;
    let mut phases = Vec::new();
    for tick in 0..9 {
        if tick == 6 {
            launch(&mut app, "b", frame.rotation * (6. * Vec3::X));
        }
        app.update();
        let doors = app.world().resource::<Doorways3>();
        if let Some(event) = doors.receipts.get(&owner) {
            assert_eq!(tick, 1);
            assert!((event.fraction - 0.6).abs() * DT < SINGLE);
            crossings += 1;
        }
        let direction = if crossings == 0 {
            Vec3::X
        } else {
            frame.rotation * Vec3::X
        };
        check(speed(&app, "a").linear, 1.5 * direction, COUPLED);
        check(speed(&app, "a").angular, Vec3::ZERO, SINGLE);
        assert_eq!(id(&app, "a"), owner);
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        for event in engine.contacts.deliver(u64::MAX) {
            let hit = event.seen_by("a").unwrap();
            assert_eq!(hit.b.actor, "b");
            phases.push(hit.phase);
        }
    }
    assert_eq!(crossings, 1);
    assert_eq!(phases.first(), Some(&ContactPhase::Enter));
    assert_eq!(phases.last(), Some(&ContactPhase::Exit));
    assert!(
        phases.len() >= 7
            && phases[1..phases.len() - 1]
                .iter()
                .all(|p| *p == ContactPhase::Stay),
        "{phases:?}"
    );
}

// The tip's core misses by 4 mm. Only the 6 mm contact offset should catch the ball.
#[test]
fn rotating_skin_loads_an_oblique_pair_at_the_unfolded_time() {
    use blockloom_core::physics::{ColliderShape, ColliderSpec, RigidbodySpec};
    for skin in [0., 0.003, 0.006] {
        let mut unfolded: Option<(Vec3, f32)> = None;
        for remote in [false, true] {
            let (mut p, map) = scene(Some(TILT));
            let centre = Vec3::X * if remote { -0.28 } else { -2. };
            let frame = if remote { map } else { Transform::IDENTITY };
            p.add_actor(cuboid("bar", centre.to_array(), [0.1; 3], BodyKind::None));
            let library = p.physics.materials.clone();
            let s = p.active_scene_mut();
            s.set_rigidbody(
                "bar",
                RigidbodySpec {
                    max_angular_velocity: 60.,
                    angular_damping: 0.,
                    ..default()
                },
                &library,
            )
            .unwrap();
            for y in [-0.9, 0.9] {
                let mut tip = ColliderSpec::new(ColliderShape::Sphere { radius: 0.08 });
                tip.center[1] = y;
                tip.contact_offset = Some(skin * 0.5);
                s.add_collider("bar", tip, &library).unwrap();
            }
            let angle = 0.69_f32;
            let r = 0.716_f32;
            let at = frame.transform_point(centre + r * Vec3::new(angle.sin(), angle.cos(), 0.));
            let mut ball = cuboid("ball", at.to_array(), [0.2; 3], BodyKind::Dynamic);
            ball.components.set_visual(Visual::Sphere {
                color: "#ffffff".into(),
                radius: 0.1,
            });
            ball.components.set_physics(Physics {
                mass: Some(1.),
                ..ball.physics()
            });
            p.add_actor(ball);
            let mut app = run(p);
            let owner = id(&app, "ball");
            app.world_mut()
                .entity_mut(owner)
                .insert(rp::ContactSkin(0.5 * skin));
            app.update();
            spin(&mut app, "bar", -45. * Vec3::Z);
            app.update();
            let doors = app.world().resource::<Doorways3>();
            assert_eq!(doors.stopped, None);
            assert!(doors.receipts.is_empty());
            let v = speed(&app, "ball").linear;
            let events = app
                .world_mut()
                .non_send_mut::<Engine>()
                .contacts
                .deliver(u64::MAX);
            if skin < 0.004 {
                assert!(events.is_empty() && v == Vec3::ZERO, "{events:?}, v={v:?}");
                continue;
            }
            assert_eq!(events.len(), 1, "remote={remote}, v={v:?}");
            let entry = angle - ((0.9 * 0.9 + r * r - (0.18 + skin).powi(2)) / (1.8 * r)).acos();
            let after = DT - entry / 45.;
            let payload = events[0].seen_by("bar").unwrap().payload.unwrap();
            assert!(
                payload.impulse > 0.1 && v.length() > 0.1,
                "{payload:?}, v={v:?}"
            );
            let delta = pos(&app, "ball") - at;
            assert!(
                delta.distance(v * after) < 0.0001,
                "remote={remote}, delta={delta:?}, expected={:?}",
                v * after
            );
            let time_error = (delta.dot(v) / v.length_squared() - after).abs();
            assert!(
                time_error * 45. * 0.9 < SKIN * 0.5,
                "hit time error {time_error} s"
            );
            let bar = speed(&app, "bar");
            let outgoing = frame.rotation.inverse() * v;
            check(bar.linear + outgoing, Vec3::ZERO, SINGLE);
            if let Some((velocity, spin)) = unfolded {
                check(outgoing, velocity, COUPLED);
                assert!((bar.angular.z - spin).abs() < COUPLED);
            } else {
                unfolded = Some((outgoing, bar.angular.z));
            }
            assert_eq!(owner, id(&app, "ball"));
        }
    }
}

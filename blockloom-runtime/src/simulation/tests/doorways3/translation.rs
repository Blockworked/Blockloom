//! Prescribed translation in an inertial world. Express both rooms in the hall's axes.
use super::*;
use crate::doorways3::Doorways3;
use blockloom_core::{
    physics::{ColliderShape, ColliderSpec, MassSource, RigidbodySpec, doorway::Side},
    tilemap::{ContinuousPortal, PortalMotion},
};

const RATES: [f32; 3] = [30., 60., 120.];
const TIME: f32 = 1e-4;
const TRAVEL: f32 = 0.0005;
const SPEED: f32 = 1e-4;
const WORK: f32 = 1e-3;
const CROSS: f32 = 0.113;
const HIT: f32 = 0.010;
const COM: Vec3 = Vec3::new(0.041, 0.08, -0.02);
const MASS: f32 = 2.5;

// Hall +X to vault +Z, followed by the authored 37 degree turn.
fn vault() -> Transform {
    Transform::from_xyz(5., 0., 0.).with_rotation(Quat::from_rotation_y((-53_f32).to_radians()))
}

fn scene(rate: f32, drives: Option<[Vec3; 2]>) -> Project {
    let mut project = rooms(RoomFace::Back);
    project.world.fixed_rate = rate;
    project
        .actor_mut("vault")
        .unwrap()
        .components
        .placement_mut()
        .position = (vault().translation + 4. * Vec3::Z).to_array();
    let hall = project.actor_mut("hall").unwrap();
    let mut room = hall.components.room().unwrap().clone();
    if let Some([a, b]) = drives {
        room.doorway_3d.continuous = Some(ContinuousPortal {
            to_rotation: [0., 37., 0.],
            motion: Some(PortalMotion {
                period: 4.,
                velocity: a.to_array(),
                to_velocity: (vault().rotation * b).to_array(),
                ..default()
            }),
            ..default()
        });
    } else {
        room.doorway_3d.to.clear();
    }
    hall.components.insert(ActorComponent::Room { room });
    project
}

#[track_caller]
fn close(measured: Vec3, expected: Vec3, tolerance: f32) {
    assert!(
        measured.distance(expected) <= tolerance,
        "{measured:?} vs {expected:?}"
    );
}

#[track_caller]
fn energy(measured: f32, expected: f32) {
    let tolerance = WORK * expected.abs().max(0.1);
    assert!(
        (measured - expected).abs() <= tolerance,
        "{measured} vs {expected} J"
    );
}

fn add_offset_body(project: &mut Project, start: Vec3, frame: Transform) {
    let mut body = cuboid(
        "traveller",
        frame.transform_point(start).to_array(),
        [0.28; 3],
        BodyKind::None,
    );
    body.components.placement_mut().rotation[1] =
        frame.rotation.to_euler(EulerRot::YXZ).0.to_degrees();
    project.add_actor(body);
    let library = project.physics.materials.clone();
    let scene = project.active_scene_mut();
    let body = RigidbodySpec {
        mass: MassSource::Explicit { mass: MASS },
        ..default()
    };
    scene.set_rigidbody("traveller", body, &library).unwrap();
    let mut shape = ColliderSpec::new(ColliderShape::Sphere { radius: 0.14 });
    shape.center = COM.to_array();
    scene.add_collider("traveller", shape, &library).unwrap();
}

fn crossing(rate: f32, drives: [Vec3; 2], side: Side, v: Vec3) {
    let frames = [Transform::IDENTITY, vault()];
    let [from, to] = [side as usize, side.other() as usize];
    let bias = drives[to] - drives[from];
    let start = Vec3::new((drives[from].x - v.x) * CROSS, 0.16, -0.1);
    let outgoing = v + bias;
    let work = 0.5 * MASS * (outgoing.length_squared() - v.length_squared());
    let mut project = scene(rate, Some(drives));
    add_offset_body(&mut project, start, frames[from]);
    let mut app = run(project);
    let owner = id(&app, "traveller");
    launch(&mut app, "traveller", frames[from].rotation * v);
    let mut handles = None;
    let mut count = 0;
    for tick in 1..=(rate / 5.) as usize {
        let sleeper = v == Vec3::ZERO;
        if sleeper && tick == 2 {
            app.world_mut().entity_mut(owner).insert(rp::Sleeping {
                sleeping: true,
                ..default()
            });
        }
        app.update();
        let time = tick as f32 / rate;
        let expected_tick = (CROSS * rate).ceil() as usize;
        let doors = app.world().resource::<Doorways3>();
        assert_eq!(doors.stopped, None, "{rate} Hz, tick {tick}, {drives:?}");
        assert!((doors.elapsed - f64::from(time)).abs() < 2e-6);
        energy(doors.contact_work, 0.);
        assert_eq!(doors.receipts.len(), usize::from(tick == expected_tick));
        if let Some(event) = doors.receipts.get(&owner) {
            count += 1;
            assert_eq!(event.side, side);
            let at = (tick as f32 - 1. + event.fraction) / rate;
            assert!(
                (at - CROSS).abs() <= TIME,
                "crossed at {at}, expected {CROSS}"
            );
            let pivot = start + v * CROSS;
            close(
                event.before.translation,
                frames[from].transform_point(pivot),
                TRAVEL,
            );
            close(
                event.after.translation,
                frames[to].transform_point(pivot + bias * CROSS),
                TRAVEL,
            );
            close(event.incoming.linear, frames[from].rotation * v, SPEED);
            close(event.linear_bias, frames[to].rotation * bias, SPEED);
            close(event.outgoing.linear, frames[to].rotation * outgoing, SPEED);
            close(event.angular_bias, Vec3::ZERO, SPEED);
            energy(event.transport_work, work);
        }
        assert_eq!(id(&app, "traveller"), owner);
        // The frame changes at the pivot. The COM has a different plane-crossing time.
        let (frame, at, velocity) = if time < CROSS {
            (frames[from], start + v * time, v)
        } else {
            let after = start + v * CROSS + bias * CROSS;
            (frames[to], after + outgoing * (time - CROSS), outgoing)
        };
        close(pos(&app, "traveller"), frame.transform_point(at), TRAVEL);
        let actual = speed(&app, "traveller");
        close(actual.linear, frame.rotation * velocity, SPEED);
        close(actual.angular, Vec3::ZERO, SPEED);
        let world = app.world_mut();
        let handle = world.get::<rp::RapierRigidBodyHandle>(owner).unwrap().0;
        let set = world
            .query::<&rp::RapierRigidBodySet>()
            .single(world)
            .unwrap();
        let body = &set.bodies[handle];
        assert_eq!(body.colliders().len(), 1);
        let ids = (handle, body.colliders()[0]);
        assert_eq!(*handles.get_or_insert(ids), ids);
        assert!((body.mass() - MASS).abs() < SPEED);
        close(body.local_center_of_mass(), COM, SPEED);
        close(
            body.center_of_mass(),
            frame.transform_point(at + COM),
            TRAVEL,
        );
        if sleeper && tick >= 2 {
            assert_eq!(body.is_sleeping(), time < CROSS, "{rate} Hz, tick {tick}");
        }
    }
    assert_eq!(count, 1);
}

#[test]
fn the_entry_plane_can_sweep_over_a_sleeping_body() {
    for rate in RATES {
        crossing(rate, [-2. * Vec3::X, Vec3::ZERO], Side::A, Vec3::ZERO);
    }
}

#[test]
fn a_braking_shuttle_uses_the_instantaneous_speed_and_releases_the_body() {
    // With a four-second period, the braking leg runs from 0.5 s to 1.5 s.
    let hit = 0.743_f32;
    let displacement = 0.75 - (1. - hit).powi(2);
    let derivative = 2. * (1. - hit);
    let a = -2. * Vec3::X;
    let b = Vec3::new(0.5, 0.25, -0.4);
    let start = a * displacement;
    let exit = b * displacement;
    let released = (b - a) * derivative;
    for rate in RATES {
        let mut project = scene(rate, Some([a, b]));
        add_offset_body(&mut project, start, Transform::IDENTITY);
        let mut app = run(project);
        let body = id(&app, "traveller");
        for tick in 1..=(0.9 * rate).round() as usize {
            app.update();
            let time = tick as f32 / rate;
            let doors = app.world().resource::<Doorways3>();
            assert_eq!(doors.stopped, None, "{rate} Hz, tick {tick}");
            assert!((doors.elapsed - f64::from(time)).abs() < 2e-6);
            energy(doors.contact_work, 0.);
            let crosses = tick == (hit * rate).ceil() as usize;
            assert_eq!(doors.receipts.len(), usize::from(crosses));
            if crosses {
                let event = &doors.receipts[&body];
                let at = (tick as f32 - 1. + event.fraction) / rate;
                assert!((at - hit).abs() < TIME, "crossed at {at}, expected {hit}");
                close(event.before.translation, start, TRAVEL);
                close(
                    event.after.translation,
                    vault().transform_point(exit),
                    TRAVEL,
                );
                close(event.linear_bias, vault().rotation * released, SPEED);
                energy(event.transport_work, 0.5 * MASS * released.length_squared());
            }
            if time < hit {
                close(pos(&app, "traveller"), start, TRAVEL);
                close(speed(&app, "traveller").linear, Vec3::ZERO, SPEED);
            } else {
                // Only the opening continues braking once the body has crossed.
                let at = exit + (time - hit) * released;
                close(pos(&app, "traveller"), vault().transform_point(at), TRAVEL);
                close(
                    speed(&app, "traveller").linear,
                    vault().rotation * released,
                    SPEED,
                );
            }
        }
    }
}

#[test]
fn a_moving_receiver_adds_its_speed_only_once() {
    for rate in RATES {
        crossing(
            rate,
            [Vec3::ZERO, Vec3::new(0.75, 0.5, 0.15)],
            Side::A,
            Vec3::new(2., -0.2, 0.15),
        );
    }
}

#[test]
fn two_drives_lift_relative_velocity_and_account_for_work_in_both_directions() {
    let drives = [Vec3::new(1., 0.35, -0.2), Vec3::new(-0.5, 0.25, 0.4)];
    for rate in RATES {
        crossing(rate, drives, Side::A, Vec3::new(3., -0.2, 0.1));
        crossing(rate, drives, Side::B, Vec3::new(-2., 0.5, -0.2));
    }
}

#[test]
fn crossing_the_original_plane_cannot_outrun_a_co_moving_entry() {
    let v = 1.25 * Vec3::X;
    let start = -0.1 * Vec3::X;
    for rate in RATES {
        let mut project = scene(rate, Some([v, Vec3::ZERO]));
        add_offset_body(&mut project, start, Transform::IDENTITY);
        let mut app = run(project);
        launch(&mut app, "traveller", v);
        for tick in 1..=(rate / 5.) as usize {
            app.update();
            let doors = app.world().resource::<Doorways3>();
            assert_eq!(doors.stopped, None);
            assert!(doors.receipts.is_empty());
            close(
                pos(&app, "traveller"),
                start + v * (tick as f32 / rate),
                TRAVEL,
            );
            close(speed(&app, "traveller").linear, v, SPEED);
        }
    }
}

fn balls(rate: f32, drives: Option<[Vec3; 2]>, gap: f32, speeds: [f32; 2]) -> App {
    let mut project = scene(rate, drives);
    let far = if drives.is_some() {
        vault()
    } else {
        Transform::IDENTITY
    };
    let half = 0.25 + 0.5 * gap;
    for (name, frame, x, mass) in [
        ("near", Transform::IDENTITY, -half, 1.),
        ("far", far, half, 3.),
    ] {
        let at = frame.transform_point(x * Vec3::X);
        let mut actor = cuboid(name, at.to_array(), [0.5; 3], BodyKind::Dynamic);
        actor.components.set_visual(Visual::Sphere {
            radius: 0.25,
            color: "#ffffff".into(),
        });
        actor.components.set_physics(Physics {
            mass: Some(mass),
            lock_rotation: true,
            ..actor.physics()
        });
        project.add_actor(actor);
    }
    let mut app = run(project);
    if drives.is_none() {
        // Give the ordinary pair the same impact solver settings as the moving link.
        let world = app.world_mut();
        let mut simulation = world
            .query::<&mut rp::RapierContextSimulation>()
            .single_mut(world)
            .unwrap();
        let params = &mut simulation.integration_parameters;
        params.num_solver_iterations = 1;
        params.num_internal_pgs_iterations = 32;
        params.num_internal_stabilization_iterations = 0;
        params.contact_recycling = false;
        params.contact_softness.natural_frequency = 1e6;
        params.static_contact_softness.natural_frequency = 1e6;
    }
    launch(&mut app, "near", speeds[0] * Vec3::X);
    launch(&mut app, "far", far.rotation * (speeds[1] * Vec3::X));
    app
}

#[test]
fn translating_contacts_match_an_unfolded_impact_and_charge_only_the_drives() {
    for rate in RATES {
        for ([a, b], incoming) in [
            ([-0.5, 0.5], [0., 0.]),
            ([0.5, -0.5], [2., -0.5]),
            ([0.5, 0.5], [1.5, -0.5]),
        ] {
            // Subtract each mouth speed before comparing to a touching ordinary pair.
            let relative = [incoming[0] - a, incoming[1] - b];
            let closing = relative[0] - relative[1];
            let impulse = closing / (1. + 1. / 3.);
            let expected = [incoming[0] - impulse, incoming[1] + impulse / 3.];
            let mut ordinary = balls(rate, None, 0., relative);
            ordinary.update();
            let control = [
                speed(&ordinary, "near").linear + a * Vec3::X,
                speed(&ordinary, "far").linear + b * Vec3::X,
            ];
            let gap = closing * HIT;
            let drives = [a * Vec3::X, b * Vec3::X];
            let mut app = balls(rate, Some(drives), gap, incoming);
            let mut enters = 0;
            let mut work = 0.;
            let mut delivered = 0.;
            for tick in 1..=(rate / 30.) as usize {
                app.update();
                let time = tick as f32 / rate;
                let doors = app.world().resource::<Doorways3>();
                assert_eq!(doors.stopped, None, "{rate} Hz, {drives:?}");
                assert!(doors.receipts.is_empty());
                work += doors.contact_work;
                let frames = [Transform::IDENTITY, vault()];
                let mut energy_after = 0.;
                let mut momentum = Vec3::ZERO;
                for (i, name) in ["near", "far"].into_iter().enumerate() {
                    let frame = frames[i];
                    let velocity = frame.rotation.inverse() * speed(&app, name).linear;
                    let mass = [1., 3.][i];
                    energy_after += 0.5 * mass * velocity.length_squared();
                    momentum += mass * velocity;
                    let sign = if i == 0 { -1. } else { 1. };
                    let x = sign * (0.25 + gap * 0.5)
                        + incoming[i] * time.min(HIT)
                        + expected[i] * (time - HIT).max(0.);
                    close(pos(&app, name), frame.transform_point(x * Vec3::X), TRAVEL);
                    if time < HIT {
                        close(velocity, incoming[i] * Vec3::X, SPEED);
                    } else {
                        close(velocity, expected[i] * Vec3::X, SPEED);
                        close(velocity, control[i], SPEED);
                    }
                }
                close(momentum, (incoming[0] + 3. * incoming[1]) * Vec3::X, SPEED);
                let events = app
                    .world_mut()
                    .non_send_mut::<Engine>()
                    .contacts
                    .deliver(u64::MAX);
                if time < HIT {
                    energy(work, 0.);
                    assert!(events.is_empty(), "{events:?}");
                    continue;
                }
                for event in events {
                    assert_ne!(event.phase, ContactPhase::Exit);
                    let near = event.seen_by("near").unwrap().payload.unwrap();
                    delivered += near.impulse;
                    if event.phase == ContactPhase::Enter {
                        enters += 1;
                        assert_eq!(tick, (HIT * rate).ceil() as usize);
                        // Recover the impact time independently from the two free flights.
                        let start = -(0.25 + 0.5 * gap);
                        let end = pos(&app, "near").x;
                        let after = speed(&app, "near").linear.x;
                        let hit = (end - start - time * after) / (incoming[0] - after);
                        assert!((hit - HIT).abs() <= TIME, "hit at {hit}, expected {HIT}");
                        close(near.normal.into(), Vec3::X, SPEED);
                        close(near.relative_velocity.into(), -closing * Vec3::X, SPEED);
                        let far = event.seen_by("far").unwrap().payload.unwrap();
                        close(far.normal.into(), vault().rotation * -Vec3::X, SPEED);
                        close(
                            far.relative_velocity.into(),
                            vault().rotation * (closing * Vec3::X),
                            SPEED,
                        );
                        let x = incoming[0] * HIT - 0.5 * gap;
                        let y = incoming[1] * HIT + 0.5 * gap;
                        close(near.points[0].point.into(), x * Vec3::X, TRAVEL);
                        close(
                            far.points[0].point.into(),
                            vault().transform_point(y * Vec3::X),
                            TRAVEL,
                        );
                    }
                }
                assert!(
                    (delivered - impulse).abs() <= SPEED,
                    "{delivered} vs {impulse} Ns"
                );
                energy(work, impulse * (b - a));
                let before = 0.5 * (incoming[0].powi(2) + 3. * incoming[1].powi(2));
                energy(before + work - energy_after, 0.5 * impulse * closing);
            }
            assert_eq!(enters, 1);
        }
    }
}

#[test]
fn apparently_closing_balls_separate_in_the_moving_frame() {
    let drives = [1.25 * Vec3::X, -0.25 * Vec3::X];
    // The 4 mm gap would close in 4 ms with frozen mouths. It actually grows at 0.5 m/s.
    for rate in RATES {
        let mut app = balls(rate, Some(drives), 0.004, [1., 0.]);
        for tick in 1..=(rate / 30.) as usize {
            app.update();
            let doors = app.world().resource::<Doorways3>();
            assert_eq!(doors.stopped, None);
            assert!(doors.receipts.is_empty() && doors.contacts.current.is_empty());
            energy(doors.contact_work, 0.);
            close(speed(&app, "near").linear, Vec3::X, SPEED);
            close(speed(&app, "far").linear, Vec3::ZERO, SPEED);
            close(
                pos(&app, "near"),
                (-0.252 + tick as f32 / rate) * Vec3::X,
                TRAVEL,
            );
            close(
                pos(&app, "far"),
                vault().transform_point(0.252 * Vec3::X),
                TRAVEL,
            );
            assert!(
                app.world_mut()
                    .non_send_mut::<Engine>()
                    .contacts
                    .deliver(u64::MAX)
                    .is_empty()
            );
        }
    }
}

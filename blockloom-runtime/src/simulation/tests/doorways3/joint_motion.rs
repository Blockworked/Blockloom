//! Ordinary actor constraints through moving doorways, including the gameplay readback.
use super::*;
use crate::doorways3::Doorways3;
use bevy_rapier3d::rapier::{
    dynamics::{ImpulseJointHandle, MappedMotion},
    math::Pose,
};
use blockloom_core::{
    physics::{
        MassSource, RigidbodySpec,
        doorway::Side,
        joints::{Motor, MotorMode},
    },
    tilemap::{ContinuousPortal, PortalMotion},
};

const DEST: Vec3 = Vec3::new(5., 0., 0.);
const RATES: [f32; 3] = [30., 60., 120.];
const POSITION: f32 = 0.0005;
const SPEED: f32 = 1e-4;
const TIME: f32 = 1e-4;

fn project(rate: f32, motion: PortalMotion, starts: [Vec3; 2], spec: ConstraintSpec) -> Project {
    let mut project = linked(starts[0].to_array(), starts[1].to_array(), spec);
    project.world.fixed_rate = rate;
    project
        .actor_mut("vault")
        .unwrap()
        .components
        .placement_mut()
        .position = (DEST + 4. * Vec3::Z).to_array();
    let hall = project.actor_mut("hall").unwrap();
    let mut room = hall.components.room().unwrap().clone();
    room.doorway_3d.continuous = Some(ContinuousPortal {
        motion: Some(motion),
        ..default()
    });
    hall.components.insert(ActorComponent::Room { room });
    let library = project.physics.materials.clone();
    for (name, mass) in [("a", 1.), ("b", 3.)] {
        let body = RigidbodySpec {
            mass: MassSource::Explicit { mass },
            angular_damping: 0.,
            ..default()
        };
        project
            .active_scene_mut()
            .set_rigidbody(name, body, &library)
            .unwrap();
    }
    project
}

#[track_caller]
fn close(actual: Vec3, expected: Vec3, tolerance: f32) {
    assert!(
        actual.distance(expected) < tolerance,
        "{actual:?} vs {expected:?}"
    );
}

#[track_caller]
fn near(actual: f32, expected: f32, tolerance: f32) {
    assert!(
        (actual - expected).abs() < tolerance,
        "{actual} vs {expected}"
    );
}

#[track_caller]
fn work(actual: f32, expected: f32) {
    near(actual, expected, 1e-3 * expected.abs().max(0.01));
}

struct Readback {
    handle: ImpulseJointHandle,
    frame: Option<Pose>,
    motion: Option<MappedMotion>,
    load: rp::ImpulseJointImpulses,
    status: joints::JointStatus,
    work: f32,
}

fn readback(app: &mut App) -> Readback {
    let world = app.world_mut();
    let mut entities = world.query::<(Entity, &rp::ImpulseJoint, &rp::ImpulseJointImpulses)>();
    let mut contexts = world.query::<&rp::RapierContextJoints>();
    let (entity, component, &load) = entities.single(world).unwrap();
    let joints = contexts.single(world).unwrap();
    assert_eq!(joints.impulse_joints.len(), 1);
    let handle = joints.entity2impulse_joint()[&entity];
    let joint = joints.impulse_joints.get(handle).unwrap();
    let frame = joint.data.second_to_first;
    let motion = joint.data.second_to_first_motion;
    let ecs = &component.data.as_ref().raw;
    assert_eq!(ecs.second_to_first, frame);
    assert_eq!(ecs.second_to_first_motion, motion);
    let doors = world.resource::<Doorways3>();
    assert_eq!(doors.stopped, None);
    assert!(doors.contacts.current.is_empty());
    assert_eq!(doors.joint_impulses[&entity], load);
    work(doors.contact_work, 0.);
    let status = joints::status("a", "link").unwrap();
    assert!(status.enabled && !status.broken);
    Readback {
        handle,
        frame,
        motion,
        load,
        status,
        work: doors.joint_work,
    }
}

fn translating() -> PortalMotion {
    // One metre per second of forward drift in the holder-to-target map.
    PortalMotion {
        period: 4.,
        velocity: [-0.375, 0., 0.],
        to_velocity: [0., 0., 0.625],
        ..default()
    }
}

#[test]
fn a_powered_hinge_and_slider_separate_motor_work_from_aperture_work() {
    let starts = [-0.75 * Vec3::X, DEST + 0.75 * Vec3::Z];
    for hinge in [false, true] {
        let (motion, kind, axis, inertia, effort, drift) = if hinge {
            // Both cubes lie on the rotation axis. A 0.5 m cube has I = m / 24.
            (
                PortalMotion {
                    period: 4.,
                    angular_velocity: [30., 0., 0.],
                    to_angular_velocity: [0., 0., 90.],
                    ..default()
                },
                ConstraintKind::Hinge,
                rp::JointAxis::AngX,
                1. / 24.,
                0.6,
                60_f32.to_radians(),
            )
        } else {
            (
                translating(),
                ConstraintKind::Slider,
                rp::JointAxis::LinX,
                1.,
                3.,
                1.,
            )
        };
        let reporter = |speed: f32| if hinge { speed.to_degrees() } else { speed };
        for sign in [1., -1.] {
            let spec = ConstraintSpec {
                kind,
                axis: Vec3::X.to_array(),
                motor: Motor {
                    mode: MotorMode::Velocity,
                    target: reporter(sign * 4.),
                    damping: 1e3,
                    max_force: effort,
                    ..default()
                },
                ..default()
            };
            let rate = 60.;
            let mut app = run(project(rate, motion, starts, spec));
            app.update();
            let view = readback(&mut app);
            assert!(app.world().resource::<Doorways3>().receipts.is_empty());
            let map = view.frame.unwrap();
            let bias = view.motion.unwrap();
            close(map.rotation * Vec3::X, Vec3::Z, SPEED);
            close(
                bias.linear,
                if hinge { Vec3::ZERO } else { drift * Vec3::Z },
                SPEED,
            );
            close(
                bias.angular,
                if hinge { drift * Vec3::Z } else { Vec3::ZERO },
                SPEED,
            );
            // Motor impulse is reported on the target. The holder sees the opposite load.
            let j = sign * effort / rate;
            near(view.load.motors[axis as usize], -j, SPEED);
            close(view.load.linear, Vec3::ZERO, SPEED);
            close(view.load.angular, Vec3::ZERO, SPEED);
            let a = speed(&app, "a");
            let b = speed(&app, "b");
            let (a, b) = if hinge {
                close(a.linear, Vec3::ZERO, SPEED);
                close(b.linear, Vec3::ZERO, SPEED);
                (a.angular, b.angular)
            } else {
                close(a.angular, Vec3::ZERO, SPEED);
                close(b.angular, Vec3::ZERO, SPEED);
                (a.linear, b.linear)
            };
            close(a, (j / inertia) * Vec3::X, SPEED);
            close(b, (-j / (3. * inertia)) * Vec3::Z, SPEED);
            let relative = drift + a.x - b.z;
            near(view.status.position, reporter(relative) / rate, 1e-4);
            near(view.status.speed, reporter(relative), 0.002);
            work(view.work, -j * drift);
            let motor = j * (drift + relative) * 0.5;
            let kinetic = 0.5 * inertia * (a.length_squared() + 3. * b.length_squared());
            work(kinetic, motor + view.work);
        }
    }
}

#[test]
fn a_weld_reports_signed_reaction_work_under_reversing_loads() {
    let rate = 60.;
    let starts = [-0.75 * Vec3::X, DEST + 0.75 * Vec3::Z];
    let mut app = run(project(rate, translating(), starts, default()));
    let mut original = None;
    for (i, forward) in [0., -3., 1., -2.].into_iter().enumerate() {
        launch(&mut app, "a", forward * Vec3::X);
        launch(&mut app, "b", Vec3::ZERO);
        app.update();
        let view = readback(&mut app);
        assert_eq!(*original.get_or_insert(view.handle), view.handle);
        let a = speed(&app, "a").linear;
        let b = speed(&app, "b").linear;
        let reaction = 3. * b.z;
        assert!(reaction * (forward + 1.) > 0.);
        close(a, (forward - reaction) * Vec3::X, SPEED);
        close(b, reaction / 3. * Vec3::Z, SPEED);
        near(view.load.linear.x, reaction, SPEED);
        near(view.status.force, reaction.abs() * rate, 0.001);
        work(view.work, reaction);
        let map = view.frame.unwrap();
        let t = (i + 1) as f32 / rate;
        close(map * Vec3::ZERO, DEST + t * Vec3::Z, SPEED);
        let error = (map * pos(&app, "a") + 1.5 * Vec3::Z).distance(pos(&app, "b"));
        near(view.status.position, error, SPEED);
        assert!(error < POSITION, "{error}");
    }
}

fn convoy(rate: f32, times: [f32; 2], return_together: bool) {
    let motion = PortalMotion {
        period: 4.,
        velocity: [0.5, 0., 0.],
        to_velocity: [0., 0., -0.25],
        ..default()
    };
    let names = ["a", "b"];
    let heights = if return_together {
        [-0.4, 0.4]
    } else {
        [0., 0.]
    };
    let starts = [0, 1].map(|i| Vec3::new(-2.5 * times[i], heights[i], 0.));
    let mut app = run(project(rate, motion, starts, default()));
    let owners = names.map(|name| id(&app, name));
    for name in names {
        launch(&mut app, name, 3. * Vec3::X);
    }
    let mut original = None;
    let mut count = [0; 2];
    let end = if return_together { 0.2 } else { 0.4 };
    for tick in 1..=(end * rate).round() as usize {
        let back = return_together && tick > (0.1 * rate).round() as usize;
        if back && tick == (0.1 * rate).round() as usize + 1 {
            for name in names {
                launch(&mut app, name, -2.75 * Vec3::Z);
            }
        }
        app.update();
        let view = readback(&mut app);
        assert_eq!(*original.get_or_insert(view.handle), view.handle);
        let doors = app.world().resource::<Doorways3>();
        let time = tick as f32 / rate;
        let travel = if back { 0.2 - time } else { time };
        let far = times.map(|hit| travel > hit);
        let routed = far[0] != far[1];
        assert_eq!(view.frame.is_some(), routed, "{rate} Hz, tick {tick}");
        assert_eq!(view.motion.is_some(), routed);
        if let Some(map) = view.frame {
            let drift = view.motion.unwrap();
            let hall = time * 0.5 * Vec3::X;
            let vault = DEST - time * 0.25 * Vec3::Z;
            // The holder is body two. Its route must always lead to the target.
            if far[0] {
                close(map * vault, hall, SPEED);
                close(map.rotation * Vec3::Z, Vec3::X, SPEED);
                close(drift.linear, 0.75 * Vec3::X, SPEED);
            } else {
                close(map * hall, vault, SPEED);
                close(map.rotation * Vec3::X, Vec3::Z, SPEED);
                close(drift.linear, -0.75 * Vec3::Z, SPEED);
            }
        }
        assert!(view.status.position < POSITION, "{:?}", view.status);
        work(view.work, 0.);
        let mut transfers = 0;
        for i in 0..2 {
            let name = names[i];
            assert_eq!(id(&app, name), owners[i]);
            let gap = 2.5 * (travel - times[i]);
            let (at, velocity) = if far[i] {
                (
                    DEST + (gap - 0.25 * time) * Vec3::Z,
                    if back { -2.75 } else { 2.25 } * Vec3::Z,
                )
            } else {
                (
                    (gap + 0.5 * time) * Vec3::X,
                    if back { -2. } else { 3. } * Vec3::X,
                )
            };
            close(pos(&app, name), at + heights[i] * Vec3::Y, POSITION);
            close(speed(&app, name).linear, velocity, SPEED);
            close(speed(&app, name).angular, Vec3::ZERO, SPEED);
            let hit = if back { 0.2 - times[i] } else { times[i] };
            if tick == (hit * rate).ceil() as usize {
                count[i] += 1;
                transfers += 1;
                let receipt = &doors.receipts[&owners[i]];
                assert_eq!(receipt.side, if back { Side::B } else { Side::A });
                near((tick as f32 - 1. + receipt.fraction) / rate, hit, TIME);
                let incoming = if back { -2.75 * Vec3::Z } else { 3. * Vec3::X };
                close(receipt.incoming.linear, incoming, SPEED);
                close(receipt.outgoing.linear, velocity, SPEED);
                let mass = [1., 3.][i];
                work(
                    receipt.transport_work,
                    0.5 * mass * (velocity.length_squared() - incoming.length_squared()),
                );
            }
        }
        assert_eq!(doors.receipts.len(), transfers);
    }
    assert_eq!(count, if return_together { [2, 2] } else { [1, 1] });
}

#[test]
fn a_weld_tracks_either_leading_end_then_returns_to_one_room() {
    for rate in RATES {
        convoy(rate, [0.071, 0.321], false);
        convoy(rate, [0.321, 0.071], false);
    }
}

#[test]
fn simultaneously_crossing_both_ends_never_leaves_a_duplicate_map() {
    for rate in RATES {
        convoy(rate, [0.071; 2], true);
    }
}

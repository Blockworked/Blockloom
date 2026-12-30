//! Compare a powered spindle with its base driven directly in an ordinary Rapier scene.
use super::*;
use crate::simulation::SimStep;
use blockloom_plugin_api::mesh::MeshPose;

fn drive(speed: f32, limited: bool) -> JointOp {
    let mut op = hinge(speed, 60.);
    let JointOp::Set { joint, .. } = &mut op else {
        unreachable!()
    };
    joint.limit = MeshJointLimit {
        enabled: limited,
        min: -15.,
        max: 25.,
    };
    op
}

fn base_pose(angle: f32, rate: f32) -> MeshOp {
    MeshOp::Pose {
        plugin: PLUGIN.into(),
        pose: MeshPose {
            name: "chassis".into(),
            position: [-0.6, 0., 0.],
            rotation: Quat::from_rotation_x(angle).to_array(),
            velocity: [0.; 3],
            angular_velocity: [rate, 0., 0.],
        },
    }
}

fn spindle(turn: Option<[f32; 3]>, motion: Option<PortalMotion>) -> (App, Transform) {
    let (mut app, frame) = crane_room(turn, motion);
    app.add_systems(
        FixedUpdate,
        crate::plugin_meshes::apply_poses
            .after(SimStep::PluginFixed)
            .before(SimStep::Common),
    );
    let mut parts = Vec::new();
    for (name, socket, kinematic, map, x) in [
        ("chassis", "base", true, Transform::IDENTITY, -0.6),
        ("deck", "bearing", false, frame, 0.6),
    ] {
        let pivot = Vec3::X * x;
        let mut m = member(1, 1, &[(socket, [0.; 3])]);
        let pin = m.sockets.get_mut(socket).unwrap();
        pin.anchor = (-pivot).to_array();
        pin.rotation = Quat::IDENTITY.to_array();
        parts.push(put(
            name,
            mesh(
                name,
                map.transform_point(pivot).to_array(),
                vec![ColliderBox {
                    center: if kinematic { [0.; 3] } else { [1.4, 0., 0.] },
                    half_extents: if kinematic {
                        [0.3; 3]
                    } else {
                        [1.4, 0.82, 0.11]
                    },
                }],
                Some(MeshBody {
                    mass: if kinematic { 0. } else { 10. },
                    velocity: [0.; 3],
                    angular_velocity: [0.; 3],
                    rotation: map.rotation.to_array(),
                    kinematic,
                }),
                Some(m),
            ),
        ));
    }
    queue(&mut app, parts, vec![drive(180., true)]);
    // The reference base must turn from spawn, including the four motor warm-up ticks.
    if let (None, Some(trace)) = (turn, motion) {
        // The portal supplies the instantaneous derivative, including on the curved legs.
        app.add_systems(FixedUpdate, (|mut ctx: Single<&mut rp::RapierRigidBodySet>, bodies: Query<(&rp::RapierRigidBodyHandle, &rp::Velocity, &rp::RigidBody)>| {
            for (h,v,ty) in &bodies {
                if *ty == rp::RigidBody::KinematicPositionBased {
                    let b=&mut ctx.bodies[h.0];
                    b.set_next_kinematic_position_with_velocity(*b.next_position(),v.linear,v.angular);
                }
            }
        }).after(rp::PhysicsSet::SyncBackend).before(rp::PhysicsSet::StepSimulation));
        let omega = trace.angular(Side::A).x;
        for i in 1..=4 {
            let angle = -omega * trace.segment(f64::from(i) / 60.).displacement as f32;
            queue(&mut app, vec![base_pose(angle, -omega)], vec![]);
            app.update();
        }
    } else {
        step(&mut app, 4);
    }
    assert_eq!(app.world().resource::<Doorways3>().stopped, None);
    assert_eq!(app.world().resource::<PluginJoints>().items.len(), 1);
    (app, frame)
}

#[test]
fn equal_mouth_velocities_preserve_the_map_but_sweep_the_rim_across_the_pin() {
    let motion = PortalMotion {
        period: 1.6,
        velocity: [0., 8., 0.],
        to_velocity: [0., 8., 0.],
        ..default()
    };
    let (mut app, _) = spindle(Some([0.; 3]), Some(motion));
    step(&mut app, 16);
    let doors = app.world().resource::<Doorways3>();
    assert!(
        doors.stopped.is_some_and(|e| e.contains("rim")),
        "{:?}",
        doors.stopped
    );
    let distance = doors.elapsed * 8.;
    assert!(distance <= 1.5 && distance + 8. / 60. > 1.5, "{distance}");
    assert!(doors.receipts.is_empty());
}

#[derive(Debug)]
struct Reading {
    angle: f32,
    speed: f32,
    motor: f32,
    limit: f32,
    work: f32,
}

fn read(app: &App, frame: Transform, joint: Entity, base_angle: f32) -> Reading {
    let world = app.world();
    let doors = world.resource::<Doorways3>();
    assert_eq!(doors.stopped, None);
    assert!(doors.receipts.is_empty());
    let items = &world.resource::<PluginJoints>().items;
    assert_eq!(items.len(), 1);
    let item = items.values().next().unwrap();
    assert_eq!(joint, item.entity);
    let pose = world.get::<Transform>(item.a.entity).unwrap();
    let pin = pose.transform_point(-0.6 * Vec3::X);
    assert!(pin.distance(frame.translation) < 0.002, "{pin:?}");
    let rotation = frame.rotation.inverse() * pose.rotation;
    assert!(rotation.mul_vec3(Vec3::X).dot(Vec3::X) > 0.9999);
    let angle = (2. * rotation.x.atan2(rotation.w) - base_angle).to_degrees();
    let load = world.get::<rp::ImpulseJointImpulses>(joint).unwrap();
    let axis = rp::JointAxis::AngX as usize;
    let status = crate::plugin_services::WorldQueries
        .call(
            PLUGIN,
            "world.mesh_joint",
            &serde_json::json!({"name":"lift"}),
        )
        .unwrap()
        .unwrap();
    let reported = status["position"].as_f64().unwrap() as f32;
    let difference = (reported - angle + 180.).rem_euclid(360.) - 180.;
    assert!(difference.abs() < 0.01, "{angle} vs {status}");
    let raw = &world
        .get::<rp::ImpulseJoint>(joint)
        .unwrap()
        .data
        .as_ref()
        .raw;
    if let Some((_, motion)) = doors.motion() {
        let map = raw.second_to_first.unwrap();
        let turn = Quat::from_rotation_x(-base_angle);
        assert!((map.rotation * frame.rotation).dot(turn).abs() > 0.999999);
        let rate = motion.segment(doors.elapsed).rate as f32;
        let expected = Vec3::X * (rate * motion.angular(Side::A).x);
        let twist = raw.second_to_first_motion.unwrap();
        assert!(twist.angular.distance(expected) < 1e-5);
        assert_eq!(status["tick"], world.resource::<PluginMeshes>().tick);
        let torque = status["motor_torque"].as_f64().unwrap() as f32;
        assert!((torque - 60. * load.motors[axis].abs()).abs() < 1e-4);
    } else {
        assert!(raw.second_to_first.is_none());
        assert!(raw.second_to_first_motion.is_none());
        assert_eq!(doors.joint_work, 0.);
    }
    Reading {
        angle: reported,
        speed: status["speed"].as_f64().unwrap() as f32,
        motor: load.motors[axis],
        limit: load.limits[axis],
        work: doors.joint_work,
    }
}

fn link(app: &App) -> Entity {
    app.world()
        .resource::<PluginJoints>()
        .items
        .values()
        .next()
        .unwrap()
        .entity
}

#[test]
fn moving_spindle_matches_the_unfolded_load_turns_reversal_and_signed_work() {
    let motion = PortalMotion {
        period: 2.,
        angular_velocity: [24., 0., 0.],
        ..default()
    };
    let (mut moving, frame) = spindle(Some([37., -17., 19.]), Some(motion));
    let (mut ordinary, _) = spindle(None, Some(motion));
    let routed = link(&moving);
    let direct = link(&ordinary);
    let omega = motion.angular(Side::A).x;
    let mut load = [0.; 2];
    let mut work = [0.; 2];
    let mut turns = 0.;
    let mut last = 0.;
    let mut absolute_work = 0.;
    for tick in 0..332 {
        if tick == 32 || tick == 256 {
            for app in [&mut moving, &mut ordinary] {
                queue(
                    app,
                    vec![],
                    vec![drive(if tick == 32 { 225. } else { -210. }, false)],
                );
            }
        }
        let start = moving.world().resource::<Doorways3>().elapsed;
        moving.update();
        let end = moving.world().resource::<Doorways3>().elapsed;
        let rate = omega * motion.segment(start).rate as f32;
        let base_angle = -omega * motion.segment(end).displacement as f32;
        let a = read(&moving, frame, routed, base_angle);

        // In the deck's room the prescribed turn appears as the inverse turn of its base.
        queue(&mut ordinary, vec![base_pose(base_angle, -rate)], vec![]);
        ordinary.update();
        let b = read(&ordinary, Transform::IDENTITY, direct, base_angle);

        // Both bearings settle against the stop before the limit is released.
        if tick < 24 {
            last = a.angle;
            continue;
        }
        let delta = (a.angle - last + 180.).rem_euclid(360.) - 180.;
        last = a.angle;
        turns += delta;
        let error = (a.angle - b.angle + 180.).rem_euclid(360.) - 180.;
        assert!(error.abs() < 1.5, "tick {tick}, {a:?} vs {b:?}");
        assert!((a.speed - 60. * delta).abs() < 0.01, "tick {tick}, {a:?}");
        if tick < 32 {
            for sample in [&a, &b] {
                assert!((sample.angle - 25.).abs() < 0.05, "tick {tick}, {sample:?}");
                assert!(sample.speed.abs() < 0.5, "tick {tick}, {sample:?}");
                assert!(sample.limit > 0., "tick {tick}, {sample:?}");
            }
            load[0] += a.limit.abs();
            load[1] += b.limit.abs();
        }
        if (60..256).contains(&tick) || tick > 290 {
            assert!(
                (a.speed - b.speed).abs() < 2.,
                "tick {tick}, {a:?} vs {b:?}"
            );
        }
        if tick == 255 {
            assert!(turns > 720., "{turns}");
        }
        // A centred bearing does work only about its axis. Include the opposing stop row.
        let expected = rate * (a.motor + a.limit);
        assert!(
            (a.work - expected).abs() < 0.001,
            "tick {tick}, {a:?} vs {expected}"
        );
        work[0] += a.work;
        work[1] += rate * (b.motor + b.limit);
        absolute_work += a.work.abs();
    }
    assert!(turns < 675., "{turns}");
    assert!(
        load[0] > 5. && (load[0] - load[1]).abs() < 0.05 * load[1],
        "{load:?}"
    );
    assert!(absolute_work > 1., "{absolute_work}");
    assert!((work[0] - work[1]).abs() < 0.05 * absolute_work, "{work:?}");
}

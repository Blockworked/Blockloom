//! A hinge has one material frame, even when the motor and stop are in separate rooms.
mod moving;
use super::*;
use crate::doorways3::Doorways3;
use blockloom_core::{
    components::ActorComponent,
    project::Actor,
    tilemap::{ContinuousPortal, PortalMotion, RoomDoorway3, RoomFace, RoomSpec},
};

fn crane(turn: Option<[f32; 3]>, socket_y: f32) -> (App, Transform) {
    crane_with_chassis(turn, socket_y, 0.3)
}

fn crane_room(turn: Option<[f32; 3]>, motion: Option<PortalMotion>) -> (App, Transform) {
    let mut p = Project::starter("Crane", Mode::ThreeD);
    p.actors.clear();
    p.world.gravity = [0.; 3];
    let mut frame = Transform::IDENTITY;
    if let Some(angles) = turn {
        for (id, x) in [("base", -4.), ("arm", 24.)] {
            let mut a = Actor::blank(id, Mode::ThreeD);
            a.id = id.into();
            a.components.placement_mut().position = [x, 0., 0.];
            let mut room = RoomSpec {
                size: [8.; 2],
                depth: 8.,
                ..default()
            };
            if id == "base" {
                room.doorway_3d = RoomDoorway3 {
                    to: "arm".into(),
                    face: RoomFace::Right,
                    to_face: RoomFace::Left,
                    size: [3.; 2],
                    continuous: Some(ContinuousPortal {
                        to_rotation: angles,
                        motion,
                        ..default()
                    }),
                    ..default()
                };
            }
            a.components.insert(ActorComponent::Room { room });
            p.add_actor(a);
        }
        let [x, y, z] = angles.map(f32::to_radians);
        frame = Transform::from_xyz(20., 0., 0.).with_rotation(Quat::from_euler(
            EulerRot::XYZ,
            x,
            y,
            z,
        ));
    }
    let (_tx, rx) = mpsc::channel();
    let mut engine = Engine::new(rx, Mode::ThreeD);
    engine.vm.load(&p);
    engine.project = p;
    let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
    app.init_resource::<Assets<StandardMaterial>>();
    app.add_systems(Update, crate::plugin_meshes::sync);
    app.update();
    if turn.is_none() {
        // Hold solver settings equal to the single-pair event clock.
        let world = app.world_mut();
        let mut sim = world
            .query::<&mut rp::RapierContextSimulation>()
            .single_mut(world)
            .unwrap();
        let params = &mut sim.integration_parameters;
        params.num_solver_iterations = 1;
        params.num_internal_pgs_iterations = 32;
        params.num_internal_stabilization_iterations = 0;
        params.contact_recycling = false;
        params.contact_softness.natural_frequency = 1e6;
        params.static_contact_softness.natural_frequency = 1e6;
    }
    (app, frame)
}

fn crane_with_chassis(turn: Option<[f32; 3]>, socket_y: f32, half: f32) -> (App, Transform) {
    let (mut app, frame) = crane_room(turn, None);
    // Both sockets meet at the lip. Each compound stays entirely in its owner's chart.
    let part = |name, map: Transform, pivot: Vec3, center: Vec3, half: [f32; 3], socket| {
        let kinematic = name != "deck";
        let sockets = if name == "stop" {
            None
        } else {
            let mut m = member(1, 1, &[(socket, [0.; 3])]);
            m.sockets.get_mut(socket).unwrap().anchor = (Vec3::Y * socket_y - pivot).to_array();
            Some(m)
        };
        put(
            name,
            mesh(
                name,
                map.transform_point(pivot).to_array(),
                vec![ColliderBox {
                    center: center.to_array(),
                    half_extents: half,
                }],
                Some(MeshBody {
                    mass: if kinematic { 0. } else { 10. },
                    velocity: [0.; 3],
                    angular_velocity: [0.; 3],
                    rotation: map.rotation.to_array(),
                    kinematic,
                }),
                sockets,
            ),
        )
    };
    let chassis = part(
        "chassis",
        Transform::IDENTITY,
        -0.6 * Vec3::X,
        Vec3::ZERO,
        [half; 3],
        "base",
    );
    let deck = part(
        "deck",
        frame,
        0.6 * Vec3::X,
        Vec3::X * 1.4,
        [1.4, 0.13, 0.2],
        "bearing",
    );
    let stop = part(
        "stop",
        frame,
        Vec3::new(2.5, 0.85, 0.),
        Vec3::ZERO,
        [0.28, 0.28, 0.34],
        "",
    );
    queue(&mut app, vec![chassis, deck, stop], vec![hinge(40., 500.)]);
    step(&mut app, 4);
    (app, frame)
}

#[test]
fn a_stationary_compound_must_fit_before_its_sockets_can_connect() {
    let (app, _) = crane_with_chassis(Some([37., -17., 19.]), 0., 0.8);
    let world = app.world();
    let stopped = world.resource::<Doorways3>().stopped;
    assert!(
        stopped.is_some_and(|s| s.contains("collider")),
        "{stopped:?}"
    );
    assert!(world.resource::<PluginJoints>().items.is_empty());
}

#[test]
fn matching_sockets_beyond_the_lip_cannot_drive_across_the_wall() {
    let (app, _) = crane(Some([37., -17., 19.]), 2.);
    let world = app.world();
    assert!(
        world
            .resource::<Doorways3>()
            .stopped
            .is_some_and(|s| s.contains("opening"))
    );
    assert!(world.resource::<PluginJoints>().items.is_empty());
}

#[test]
fn a_kinematic_socket_cannot_drive_a_mapped_joint_off_the_lip() {
    use crate::simulation::SimStep;
    use blockloom_plugin_api::mesh::MeshPose;
    let (mut app, _) = crane(Some([37., -17., 19.]), 1.48);
    let tick = app.world().resource::<PluginMeshes>().tick;
    app.add_systems(
        FixedUpdate,
        crate::plugin_meshes::apply_poses
            .after(SimStep::PluginFixed)
            .before(SimStep::Common),
    );
    let base = app
        .world()
        .resource::<PluginJoints>()
        .items
        .values()
        .next()
        .unwrap()
        .b
        .entity;
    let id = app
        .world()
        .get::<rp::RapierRigidBodyHandle>(base)
        .unwrap()
        .0;
    queue(
        &mut app,
        vec![MeshOp::Pose {
            plugin: PLUGIN.into(),
            pose: MeshPose {
                name: "chassis".into(),
                position: [-0.6, 0.05, 0.],
                rotation: Quat::IDENTITY.to_array(),
                velocity: [0., 3., 0.],
                angular_velocity: [0.; 3],
            },
        }],
        vec![],
    );
    app.update();
    let world = app.world_mut();
    let stopped = world.resource::<Doorways3>().stopped;
    assert!(stopped.is_some_and(|s| s.contains("rim")), "{stopped:?}");
    assert_eq!(world.resource::<PluginMeshes>().tick, tick);
    for (query, name) in [("world.mesh_joint", "lift"), ("world.mesh_pose", "deck")] {
        let state = crate::plugin_services::WorldQueries
            .call(PLUGIN, query, &serde_json::json!({"name": name}))
            .unwrap()
            .unwrap();
        assert!(state.is_null(), "{query}: {state}");
    }
    let set = world
        .query::<&rp::RapierRigidBodySet>()
        .single(world)
        .unwrap();
    assert!(set.bodies[id].translation().y <= 0.0201);
}

#[test]
fn a_sleeping_joint_does_not_reapply_its_last_load_for_each_segment() {
    let (mut app, _) = crane(Some([37., -17., 19.]), 0.);
    let deck = deck_entity(&mut app);
    let world = app.world_mut();
    let link = world
        .resource::<PluginJoints>()
        .items
        .values()
        .next()
        .unwrap()
        .entity;
    let id = world.get::<rp::RapierRigidBodyHandle>(deck).unwrap().0;
    world.resource_scope(|world, mut doors: Mut<Doorways3>| {
        let (joints, bodies) = world
            .query::<(&rp::RapierContextJoints, &rp::RapierRigidBodySet)>()
            .single(world)
            .unwrap();
        let awake = joints.impulse_joint_impulses(link).unwrap();
        assert!(awake.motors[3].abs() > 0.);
        let mut asleep = bodies.clone();
        asleep.bodies[id].sleep();
        doors.joint_impulses.clear();
        let mut sample = |set: &rp::RapierRigidBodySet| {
            crate::constraints::d3::accumulate(&mut doors, joints, set);
            doors.joint_impulses[&link]
        };
        assert_eq!(sample(&asleep), rp::ImpulseJointImpulses::default());
        assert_eq!(sample(bodies), awake);
        assert_eq!(sample(&asleep), awake);
        assert_eq!(sample(bodies).motors[3], 2. * awake.motors[3]);
    });
}

#[test]
fn replacing_a_spanning_member_stops_before_either_native_endpoint_changes() {
    let (mut app, _) = crane(Some([37., -17., 19.]), 0.);
    let deck = deck_entity(&mut app);
    let link = app
        .world()
        .resource::<PluginJoints>()
        .items
        .values()
        .next()
        .unwrap()
        .entity;
    let handle = app
        .world()
        .get::<rp::RapierRigidBodyHandle>(deck)
        .unwrap()
        .0;
    queue(
        &mut app,
        vec![MeshOp::Remove {
            plugin: PLUGIN.into(),
            name: "deck".into(),
        }],
        vec![JointOp::Remove {
            plugin: PLUGIN.into(),
            name: "lift".into(),
        }],
    );
    app.update();
    let world = app.world();
    assert!(
        world
            .resource::<Doorways3>()
            .stopped
            .is_some_and(|s| s.contains("detach"))
    );
    assert_eq!(world.resource::<PluginJoints>().items.len(), 1);
    assert!(world.get::<rp::ImpulseJoint>(link).is_some());
    assert_eq!(
        world.get::<rp::RapierRigidBodyHandle>(deck).unwrap().0,
        handle
    );
}

#[test]
fn a_static_portal_carries_the_same_hinge_load_angle_and_reversal_as_one_room() {
    let trial = |turn| {
        let (mut app, frame) = crane(turn, 0.);
        let deck = deck_entity(&mut app);
        let link = app
            .world()
            .resource::<PluginJoints>()
            .items
            .values()
            .next()
            .unwrap()
            .entity;
        let body = app
            .world()
            .get::<rp::RapierRigidBodyHandle>(deck)
            .unwrap()
            .0;
        let mut samples = Vec::new();
        let mut load = 0.;
        for tick in 0..93 {
            if tick == 36 {
                queue(
                    &mut app,
                    vec![MeshOp::Remove {
                        plugin: PLUGIN.into(),
                        name: "stop".into(),
                    }],
                    vec![],
                );
            } else if tick == 64 {
                queue(&mut app, vec![], vec![hinge(-40., 500.)]);
            }
            app.update();
            let world = app.world();
            let doors = world.resource::<Doorways3>();
            assert_eq!(
                doors.stopped,
                None,
                "turn {turn:?}, tick {tick}, last angle and speed {:?}, current velocity {:?}",
                samples.last(),
                world.get::<rp::Velocity>(deck),
            );
            assert!(doors.receipts.is_empty());
            assert_eq!(world.resource::<PluginJoints>().items.len(), 1);
            let joint = world.get::<rp::ImpulseJoint>(link).unwrap();
            assert_eq!(
                joint.data.as_ref().raw.second_to_first.is_some(),
                turn.is_some()
            );
            assert_eq!(
                world.get::<rp::RapierRigidBodyHandle>(deck).unwrap().0,
                body
            );
            let pose = world.get::<Transform>(deck).unwrap();
            if turn.is_some() {
                assert_eq!(
                    world.get::<crate::engine::PhysicsPose>(deck).unwrap().0,
                    *pose
                );
            }
            let anchor = pose.transform_point(-0.6 * Vec3::X);
            assert!(
                anchor.distance(frame.translation) < 0.005,
                "tick {tick}, socket at {anchor:?}"
            );
            let local = frame.rotation.inverse() * pose.rotation;
            assert!(local.mul_vec3(Vec3::Z).dot(Vec3::Z) > 1_f32.to_radians().cos());
            let angle = angle_z(local).to_degrees();
            let state = crate::plugin_services::WorldQueries
                .call(
                    PLUGIN,
                    "world.mesh_joint",
                    &serde_json::json!({"name":"lift"}),
                )
                .unwrap()
                .unwrap();
            let reported = state["position"].as_f64().unwrap() as f32;
            let speed = state["speed"].as_f64().unwrap() as f32;
            assert!(
                (reported - angle).abs() < 0.01,
                "tick {tick}, angle {angle}, {state}"
            );
            let torque = world.get::<rp::ImpulseJointImpulses>(link).unwrap().motors[3].abs() * 60.;
            if turn.is_some() {
                assert_eq!(state["portal_revision"], doors.revision());
                assert_eq!(state["tick"], world.resource::<PluginMeshes>().tick);
                let observed = state["motor_torque"].as_f64().unwrap() as f32;
                assert!((observed - torque).abs() <= 0.0001, "{state} vs {torque}");
            }
            if (24..36).contains(&tick) {
                load += torque;
            }
            samples.push((angle, speed));
        }
        assert!(
            load > 12.,
            "expected motor load against the stop, got {load}"
        );
        assert!((samples[35].0 - samples[26].0).abs() < 0.25);
        assert!(samples[63].0 > samples[35].0 + 5.);
        assert!(samples[92].0 < samples[63].0 - 5.);
        (samples, load)
    };
    let (control, ordinary_load) = trial(None);
    for turn in [[0.; 3], [37., -17., 19.]] {
        let (actual, load) = trial(Some(turn));
        assert!(
            (load - ordinary_load).abs() < 0.05 * ordinary_load,
            "{load} vs {ordinary_load}"
        );
        for (tick, (a, b)) in actual.iter().zip(&control).enumerate() {
            assert!((a.0 - b.0).abs() < 1., "tick {tick}, {a:?} vs {b:?}");
            if (24..36).contains(&tick) || (45..64).contains(&tick) || tick > 75 {
                assert!((a.1 - b.1).abs() < 2., "tick {tick}, {a:?} vs {b:?}");
            }
        }
    }
}

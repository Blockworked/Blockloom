//! Compare two copies of the same VOXEL lift using the stock native plugin and its reporters.
use super::*;
use crate::doorways3::Doorways3;
use blockloom_core::{
    components::ActorComponent,
    tilemap::{ContinuousPortal, PortalMotion, RoomDoorway3, RoomFace, RoomSpec},
};
use blockloom_plugin_api::loadout::Loadout;
use blockloom_plugin_host::{
    package::{self, Package},
    shipped::{Shipped, shipped_loadout},
};
use std::{fs, path::Path};

const PIN: Vec3 = Vec3::new(20., 6., 10.5);
const BASE_SOCKET: Vec3 = Vec3::new(2.25, 1., 0.5);
const DECK_SOCKET: Vec3 = Vec3::new(-2.25, 1., 0.5);
const TURN: [f32; 3] = [37., -17., 19.];

// Seal a private copy so the player verifies the checkout's manifest, schemas and code.
fn stock(id: &str) -> Loadout {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let src = root.join("plugins/voxel");
    let dir = std::env::temp_dir().join(format!("blockloom-voxel-portal-{id}"));
    fs::create_dir(&dir).unwrap();
    package::copy_dir(&src.join("package"), &dir).unwrap();
    fs::copy(root.join("LICENSE"), dir.join("LICENSE")).unwrap();
    package::copy_dir(&src.join("src"), &dir.join("engine/src")).unwrap();
    package::seal(&dir).unwrap();
    let package = Package::load(&dir).unwrap();
    assert_eq!(package.manifest.id, VOXEL);
    let files: Vec<_> = package.manifest.files.keys().cloned().collect();
    let loadout = shipped_loadout(
        &[Shipped {
            id: VOXEL,
            dir: &dir,
            hash: &package.content_hash,
            files: &files,
        }],
        blockloom_core::build::host().unwrap().triple,
    )
    .unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(
        loadout.plugins[0]
            .blocks
            .iter()
            .any(|b| b.op == "assembly_joint_motor")
    );
    crate::api::link_plugin(VOXEL, blockloom_voxel::blockloom_plugin_entry_v1);
    loadout
}

fn lift(
    mut project: Project,
    loadout: Loadout,
    turned: bool,
    motion: Option<PortalMotion>,
) -> (App, Transform) {
    project.actors.clear();
    project.world.gravity = [0.; 3];
    project.plugin_resources.push(PluginRecord::new(
        VOXEL,
        "world",
        1,
        json!({
            "preset":"empty", "size":[32,16,32], "min_cell":[0,0,0], "voxel_size":1.0,
            "origin":[0,0,0], "seed":73491, "solid":true, "streamed":false,
            "lighting":false, "ticks":false, "persistent":false, "gpu_meshing":false
        }),
    ));
    let mut base = Transform::from_translation(PIN);
    if turned {
        for (id, x) in [("base", 4.), ("arm", 24.)] {
            let mut actor = Actor::blank(id, Mode::ThreeD);
            actor.id = id.into();
            actor.components.placement_mut().position = [x, PIN.y, PIN.z];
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
                    size: [6.; 2],
                    continuous: Some(ContinuousPortal {
                        rotation: TURN,
                        motion,
                        ..default()
                    }),
                    ..default()
                };
            }
            actor.components.insert(ActorComponent::Room { room });
            project.add_actor(actor);
        }
        let [x, y, z] = TURN.map(f32::to_radians);
        base.translation.x = 8.;
        base.rotation = Quat::from_euler(EulerRot::XYZ, x, y, z);
    }
    blockloom_core::pack::validate_native_physics(&project).unwrap();
    let (_tx, rx) = mpsc::channel();
    let mut engine = Engine::new(rx, Mode::ThreeD);
    engine.vm.load(&project);
    engine.project = project;
    engine.plugins.loadout = loadout;
    let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
    app.init_resource::<Assets<StandardMaterial>>()
        .add_systems(Update, crate::plugin_meshes::sync)
        .add_systems(Last, plugins::stage(Stage::Presentation));
    if !turned && let Some(m) = motion {
        // Give the one-room chassis the physical bearing motion seen from the deck.
        app.add_systems(
            FixedUpdate,
            (move |clock: Res<Time<Fixed>>,
                   meshes: Res<PluginMeshes>,
                   mut poses: Query<(&mut Transform, &rp::RigidBody)>| {
                let Some(member) = meshes.members.get(&(VOXEL.into(), "assembly/1".into())) else {
                    return;
                };
                let (mut pose, body) = poses.get_mut(member.entity).unwrap();
                assert_eq!(*body, rp::RigidBody::KinematicPositionBased);
                let turn = m.to_angular_velocity[2].to_radians()
                    * m.segment(clock.elapsed_secs_f64()).displacement as f32;
                pose.rotation = Quat::from_rotation_z(turn);
                pose.translation = PIN - pose.rotation * BASE_SOCKET;
            })
            .after(crate::world::SimulationSet)
            .before(rp::PhysicsSet::SyncBackend),
        );
    }
    step(&mut app, 3);
    assert_eq!(app.world().non_send::<Engine>().plugins.start_error, None);
    if !turned {
        // Use the same native iteration budget and contact settings as the portal step.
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
    (app, base)
}

fn stop(app: &mut App, material: &str) {
    act_scoped(app, "set", json!({"x":23,"y":7,"z":10,"material":material}));
}

fn drive(app: &mut App, target: f32) {
    let list = query(app, "assembly_joints", &json!({}));
    assert_eq!(list["value"], 1);
    let joint = &list["joints"][0];
    act_scoped(
        app,
        "assembly_joint_motor",
        json!({
            "id":joint["id"], "expected":joint["version"], "mode":"velocity",
            "target":target, "max_force":2000000., "damping":1000000.
        }),
    );
}

fn assemble(app: &mut App, base: Transform) {
    for (x, label, material) in [(0, "chassis", "stone"), (8, "deck", "wood")] {
        let region = json!({"x1":x,"x2":x+3,"y1":1,"y2":1,"z1":0,"z2":3});
        let mut fill = region.clone();
        fill["material"] = json!(material);
        act_scoped(app, "fill", fill);
        let mut part = region;
        part["label"] = json!(label);
        act_scoped(app, "assemble", part);
    }
    // The placement block only takes yaw. The stock checkpoint accepts a full orientation.
    let mut saved = query(app, "world.save", &json!({}));
    let bodies = &mut saved["state"]["assemblies"];
    assert_eq!(bodies[0]["id"], 1);
    assert_eq!(bodies[1]["id"], 2);
    bodies[0]["position"] = json!(base.transform_point(-BASE_SOCKET).to_array());
    bodies[0]["rotation"] = json!(base.rotation.to_array());
    bodies[1]["position"] = json!((PIN - DECK_SOCKET).to_array());
    act_scoped(app, "world.restore", saved);
    stop(app, "stone");
    act_scoped(
        app,
        "assembly_authority",
        json!({"id":2,"authority":"dynamic"}),
    );
    // Short bearing extensions keep the moving voxels clear of the aperture.
    for (id, name, x, px) in [(1, "base", 3, 4.25), (2, "bearing", 0, -0.25)] {
        act_scoped(
            app,
            "assembly_socket",
            json!({
                "id":id,"name":name,"x":x,"y":0,"z":2,
                "px":px,"py":1.,"pz":2.5,"ax":0,"ay":0,"az":1
            }),
        );
    }
    step(app, 4);
    let parts = query(app, "assemblies", &json!({}));
    let [b, a] = [&parts["assemblies"][0], &parts["assemblies"][1]];
    let join = json!({
        "a":2,"socket_a":"bearing","b":1,"socket_b":"base","name":"lift",
        "kind":"hinge","min":0.,"max":45.,
        "expected":{"a":a["version"],"b":b["version"]},
        "expected_pose":{"a":a["pose"],"b":b["pose"]}
    });
    let mut stale = join.clone();
    stale["expected_pose"]["a"]["position"][0] = json!(0.);
    let error = try_act_scoped(app, "assembly_join", stale).unwrap_err();
    assert!(error.contains("Stale joint endpoints"), "{error}");
    assert_eq!(query(app, "assembly_joints", &json!({}))["value"], 0);
    act_scoped(app, "assembly_join", join);
    drive(app, 36.);
    step(app, 4);
}

fn trial(
    project: Project,
    loadout: Loadout,
    turned: bool,
    motion: Option<PortalMotion>,
) -> (Vec<(f32, f32)>, f32) {
    let (mut app, base) = lift(project, loadout, turned, motion);
    assemble(&mut app, base);
    assert_eq!(app.world().resource::<Doorways3>().stopped, None);
    let deck = deck_entity(&app);
    let body = app
        .world()
        .get::<rp::RapierRigidBodyHandle>(deck)
        .unwrap()
        .0;
    let link = app.world().resource::<PluginJoints>().items[&(VOXEL.into(), "lift".into())].entity;
    let mut samples = vec![];
    let mut load = 0.;
    let mut work = 0_f32;
    let mut prediction = 0_f32;
    let mut seat_error = 0_f32;
    for tick in 0..263 {
        match tick {
            50 => {
                let blocked = try_act_scoped(
                    &mut app,
                    "assembly_set",
                    json!({"id":2,"x":0,"y":0,"z":2,"material":"air"}),
                )
                .unwrap_err();
                assert!(blocked.contains("carries socket bearing"), "{blocked}");
            }
            60 => stop(&mut app, "air"),
            140 => drive(&mut app, -36.),
            _ => {}
        }
        app.update();
        let reported = query(&mut app, "assembly_joint_state", &json!({"name":"lift"}));
        let reading = &reported["value"];
        let parts = query(&mut app, "assemblies", &json!({}));
        let arm = &parts["assemblies"][1];
        let list = query(&mut app, "assembly_joints", &json!({}));
        let joint = &list["joints"][0];
        let state = &joint["state"];
        let world = app.world();
        let doors = world.resource::<Doorways3>();
        assert_eq!(
            doors.stopped,
            None,
            "turned {turned}, tick {tick}, last {:?}",
            samples.last()
        );
        assert!(doors.receipts.is_empty());
        let items = &world.resource::<PluginJoints>().items;
        assert_eq!(items.len(), 1);
        let hinge = &items[&(VOXEL.into(), "lift".into())];
        assert_eq!((hinge.entity, hinge.a.entity), (link, deck));
        assert_eq!(
            world.get::<rp::RapierRigidBodyHandle>(deck).unwrap().0,
            body
        );
        let native = world.get::<rp::ImpulseJoint>(link).unwrap();
        assert_eq!(native.data.as_ref().raw.second_to_first.is_some(), turned);
        let deck_pose = world.get::<Transform>(deck).unwrap();
        let chassis = world.get::<Transform>(hinge.b.entity).unwrap();
        let anchor = chassis.transform_point(BASE_SOCKET);
        let bearing = deck_pose.transform_point(DECK_SOCKET);
        seat_error = seat_error.max(bearing.distance(PIN));
        assert!(
            anchor.distance(base.translation) < 0.001,
            "{anchor:?} vs {base:?}"
        );
        assert!(
            bearing.distance(PIN) < 0.005,
            "tick {tick}, bearing at {bearing:?}"
        );
        assert!(
            (base.rotation * (deck_pose.rotation * Vec3::Z)).dot(chassis.rotation * Vec3::Z)
                > 1_f32.to_radians().cos()
        );

        let solved = world.resource::<PluginMeshes>().tick;
        assert_eq!(reading["ready"], true, "tick {tick}, {joint}");
        assert_eq!(reading["tick"], solved);
        assert_eq!(arm["solver_tick"], solved);
        let position = Vec3::from_array(serde_json::from_value(arm["position"].clone()).unwrap());
        let rotation = Quat::from_array(serde_json::from_value(arm["rotation"].clone()).unwrap());
        assert!(position.distance(deck_pose.translation) < 0.0001);
        assert!(rotation.dot(deck_pose.rotation).abs() > 0.99999);
        let angle = (2. * deck_pose.rotation.z.atan2(deck_pose.rotation.w)).to_degrees();
        let turn = motion.map_or(0., |m| {
            m.to_angular_velocity[2]
                * m.segment(world.resource::<Time<Fixed>>().elapsed_secs_f64())
                    .displacement as f32
        });
        let angle = angle - turn;
        let observed = reading["position"].as_f64().unwrap() as f32;
        let speed = reading["speed"].as_f64().unwrap() as f32;
        assert!(
            (observed - angle).abs() < 0.02,
            "tick {tick}, {angle} vs {reading}"
        );
        assert_eq!(
            joint["motor"]["target"].as_f64().unwrap(),
            if tick < 140 { 36. } else { -36. }
        );
        let torque = world.get::<rp::ImpulseJointImpulses>(link).unwrap().motors
            [rp::JointAxis::AngX as usize]
            .abs()
            * 60.;
        if turned {
            assert_eq!(state["portal_revision"], doors.revision());
            let actual = state["motor_torque"].as_f64().unwrap() as f32;
            assert!(
                (actual - torque).abs() <= 1e-5 * torque.max(1.),
                "{actual} vs {torque}"
            );
        }
        if (40..60).contains(&tick) {
            assert!(
                torque > 10_000.,
                "drive lost its load at {tick}, torque {torque}"
            );
            load += torque;
            if turned && let Some(motion) = motion {
                // At the stone stop only the drive and the prescribed frame can do work.
                let effort = world.get::<rp::ImpulseJointImpulses>(link).unwrap().motors
                    [rp::JointAxis::AngX as usize];
                let rate = motion.segment(doors.previous_elapsed).rate as f32;
                prediction -= effort * motion.to_angular_velocity[2].to_radians() * rate;
                work += doors.joint_work;
            }
        }
        samples.push((observed, speed));
    }
    assert!(load > 10_000., "no sustained drive load, {load}");
    assert!(
        (10.0..20.0).contains(&samples[59].0),
        "stop at {:?}",
        samples[59]
    );
    let physical = |tick: usize| {
        let seconds =
            app.world().resource::<Time<Fixed>>().elapsed_secs_f64() - (262 - tick) as f64 / 60.;
        samples[tick].0
            + motion.map_or(0., |m| {
                m.to_angular_velocity[2] * m.segment(seconds).displacement as f32
            })
    };
    eprintln!(
        "VOXEL lift, turned {turned}, motion {motion:?}, peak seat {seat_error} m, mean load {} N m, drive work {work} vs {prediction} J",
        load / 20.
    );
    assert!((physical(59) - physical(40)).abs() < 0.25);
    if turned && motion.is_some() {
        assert!(prediction.abs() > 1. && (work - prediction).abs() < 0.01 * prediction.abs());
    }
    assert!(
        (samples[139].0 - 45.).abs() < 0.5,
        "upper limit at {:?}",
        samples[139]
    );
    // The moving control rebounds briefly on the limit. Check the whole settled window.
    let rest = if motion.is_some() { 240 } else { 224 };
    for (tick, sample) in samples.iter().enumerate().skip(rest) {
        assert!(sample.0.abs() < 0.5, "lower limit at {tick}, {sample:?}");
    }
    (samples, load)
}

#[test]
fn stock_voxel_lift_matches_unfolded_drive_stop_and_reversal() {
    let project = Project::starter("VOXEL lift", Mode::ThreeD);
    let loadout = stock(&project.id);
    let (reference, ordinary_load) = trial(project.clone(), loadout.clone(), false, None);
    let (routed, load) = trial(project, loadout, true, None);
    assert!(
        (load - ordinary_load).abs() < 0.05 * ordinary_load,
        "{load} vs {ordinary_load}"
    );
    for (tick, (a, b)) in routed.iter().zip(&reference).enumerate() {
        assert!((a.0 - b.0).abs() < 1., "tick {tick}, {a:?} vs {b:?}");
        if matches!(tick, 8..=15 | 40..=59 | 72..=100 | 150..=200) {
            assert!((a.1 - b.1).abs() < 2., "tick {tick}, {a:?} vs {b:?}");
        }
    }
}

#[test]
fn stock_lift_stays_engaged_as_its_supports_slide_and_the_exit_turns() {
    let project = Project::starter("VOXEL moving lift", Mode::ThreeD);
    let loadout = stock(&project.id);
    let [x, y, z] = TURN.map(f32::to_radians);
    let slide = Vec3::Z * 0.22;
    let motion = PortalMotion {
        velocity: (Quat::from_euler(EulerRot::XYZ, x, y, z) * slide).to_array(),
        to_velocity: slide.to_array(),
        to_angular_velocity: [0., 0., 3.],
        period: 2.,
        ..default()
    };
    let (control, ordinary_load) = trial(project.clone(), loadout.clone(), false, Some(motion));
    let (samples, load) = trial(project, loadout, true, Some(motion));
    assert!(
        (load - ordinary_load).abs() < 0.01 * ordinary_load,
        "{load} vs {ordinary_load}"
    );
    for tick in 0..samples.len() {
        let (a, b) = (samples[tick], control[tick]);
        assert!((a.0 - b.0).abs() < 1., "angle {tick} {a:?} vs {b:?}");
        if matches!(tick, 8..=15 | 40..=59 | 72..=100 | 150..=200) {
            assert!((a.1 - b.1).abs() < 1.8, "speed {tick} {a:?} vs {b:?}");
        }
    }
}

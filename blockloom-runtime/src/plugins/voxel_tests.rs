//! Linked stock module, fixed controller and the actual Rapier broad phase.

use super::{act_for_test_scoped, query_for_test};
use crate::engine::Engine;
use bevy::prelude::*;
use blockloom_core::components::ActorComponent;
use blockloom_core::physics::{
    controller::{self, CharacterControllerSpec},
    motor::{self, CharacterMotorSpec, MotorOwner, MoveSpace},
};
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::{Mode, Visual};
use blockloom_plugin_api::loadout::{CodeRuntime, LinkedModule, LoadoutPlugin};
use blockloom_plugin_api::record::PluginRecord;
use serde_json::{Value, json};

const ID: &str = "com.blockworked.voxel";

#[cfg(all(
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
))]
mod lan;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
mod material;
mod navigation;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
mod packed;

fn walk_project(position: [f32; 3], settings: Value, rate: f32) -> (Project, String) {
    let mut project = Project::starter("Signed dock", Mode::ThreeD);
    project.active_scene_mut().actors.clear();
    let id = project.add_actor(Actor::new(
        "Walker",
        Visual::Capsule {
            radius: 0.35,
            height: 1.8,
            color: "#ffffff".into(),
        },
    ));
    let actor = project.actor_mut(&id).unwrap();
    actor.components.placement_mut().position = position;
    actor.components.insert(ActorComponent::Plugin {
        record: PluginRecord::new(ID, "viewer", 1, json!({})),
    });
    let library = project.physics.materials.clone();
    let scene = project.active_scene_mut();
    scene.world.fixed_rate = rate;
    scene
        .set_character_controller(
            &id,
            CharacterControllerSpec {
                radius: 0.35,
                height: 1.8,
                ..Default::default()
            },
            &library,
        )
        .unwrap();
    let mut motor = CharacterMotorSpec::for_mode(Mode::ThreeD);
    motor.owner = MotorOwner::Script;
    motor.space = MoveSpace::World;
    scene.set_character_motor(&id, motor, &library).unwrap();
    project.set_plugin_resource(PluginRecord::new(ID, "world", 1, settings));
    (project, id)
}

fn play(position: [f32; 3], settings: Value, rate: f32) -> (App, String, Entity) {
    let (project, id) = walk_project(position, settings, rate);
    let mut app = linked_world(project);
    for _ in 0..90 {
        app.update();
    }
    let entity = app.world().non_send::<Engine>().entities[&id];
    (app, id, entity)
}

fn linked_voxel() -> LoadoutPlugin {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../plugins/voxel/package/schemas/voxel.json"
    ))
    .unwrap();
    let blocks = [
        "collision_ready",
        "voxel_stroke",
        "set_voxel",
        "voxel_material_probe",
        "voxel_material_transition",
        "voxel_material_installed",
    ]
    .into_iter()
    .map(|id| {
        let mut block = schema["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["type_id"] == id)
            .unwrap()
            .clone();
        let command = schema["commands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == block["command"])
            .unwrap();
        block["op"] = command["action"]["op"].clone();
        serde_json::from_value(block).unwrap()
    })
    .collect();
    crate::api::link_plugin(ID, blockloom_voxel::blockloom_plugin_entry_v1);
    LoadoutPlugin {
        id: ID.into(),
        runtime: CodeRuntime::Linked(LinkedModule {
            plugin: ID.into(),
            hash: "test".into(),
            capabilities: Default::default(),
        }),
        hooks: serde_json::from_value(schema["hooks"].clone()).unwrap(),
        blocks,
        preview: false,
        nodes: vec![],
    }
}

fn linked_world(project: Project) -> App {
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut engine = Engine::new(rx, Mode::ThreeD);
    engine.project = project;
    engine.vm.load(&engine.project);
    engine.plugins.loadout.plugins.push(linked_voxel());
    let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
    app.init_resource::<Assets<StandardMaterial>>()
        .add_systems(Update, crate::plugin_meshes::sync)
        .add_systems(Last, super::stage(super::Stage::Presentation));
    app
}

fn query(app: &App, op: &str, args: Value) -> Value {
    query_for_test(app.world().non_send::<Engine>(), ID, op, &args)
}

fn status(app: &App, x: i32, z: i32) -> Value {
    query(app, "tile_status", json!({"x":x,"y":0,"z":z}))
}

fn dock(rate: f32, start_y: f32) -> (App, String, Entity) {
    play(
        [-0.5, start_y, 4.5],
        json!({
            "preset":"empty", "size":[64,32,32],"min_cell":[-32,0,0],
            "voxel_size":1.0,"origin":[0,0,0],"streamed":true,
            "solid":true, "stream_radius":2, "pages_per_tick":8,
            "visual_lod":false,"distant_chunks":0,"lighting":false,"ticks":false,
            "edits":["fill -26 0 0 15 0 15 stone"]
        }),
        rate,
    )
}

#[test]
fn streamed_edits_only_interrupt_changed_support() {
    for moving in [false, true] {
        let (mut app, player, entity) = dock(60.0, 3.0);
        let pose = |app: &App| app.world().get::<Transform>(entity).unwrap().translation;
        let floor = pose(&app).y;
        let first = status(&app, -1, 4);
        assert_eq!(first["fixed_readback"], true, "{first}");
        assert_eq!(first["ready"], true, "{first}");
        assert!((floor - 1.98).abs() < 0.01, "{first} at {floor}");
        assert_eq!(motor::support_of(&player), None);
        let mut z = pose(&app).z;
        for (x, cut_z) in [(-24, 7), (-7, 8), (6, 6), (0, 11)] {
            let before = status(&app, x, cut_z);
            assert_eq!(before["ready"], true, "{before}");
            act_for_test_scoped(
                &mut app,
                ID,
                "set",
                json!({"x":x,"y":0,"z":cut_z,"material":"air"}),
            );
            let pending = status(&app, x, cut_z);
            assert_eq!(pending["ready"], false, "{pending}");
            assert_eq!(status(&app, -1, 4)["ready"], true, "{pending}");
            for _ in 0..4 {
                if moving {
                    motor::submit_input(&player, [0., 0., 1.], false, false, false, false);
                }
                app.update();
                let p = pose(&app);
                let state = motor::state_of(&player).unwrap();
                assert!(
                    state.grounded && (p.y - floor).abs() < 0.002,
                    "{x} {cut_z}: {p:?} {state:?}"
                );
                assert!(state.velocity[1].abs() < 0.001);
                if moving {
                    assert!(p.z > z, "stalled at {p:?} after {x} {cut_z}");
                }
                z = p.z;
            }
            let after = status(&app, x, cut_z);
            assert_eq!(after["ready"], true, "{after}");
            assert_ne!(
                after["collision"]["installed"],
                before["collision"]["installed"]
            );
        }
    }
}

#[test]
fn an_underfoot_edit_falls_on_the_first_covered_tick() {
    for rate in [30., 60., 120.] {
        for moving in [false, true] {
            let (mut app, player, entity) = dock(rate, 1.98);
            let pose = |app: &App| app.world().get::<Transform>(entity).unwrap().translation;
            let walk = || {
                if moving {
                    motor::submit_input(&player, [0., 0., 0.05], false, false, false, false);
                }
            };
            walk();
            app.update();
            let floor = pose(&app).y;
            assert!((floor - 1.98).abs() < 0.01, "{floor} at {rate}");
            act_for_test_scoped(
                &mut app,
                ID,
                "set",
                json!({"x":-1,"y":0,"z":4,"material":"air"}),
            );
            let mut falling = false;
            let mut previous = pose(&app);
            for tick in 0..10 {
                let acknowledged = status(&app, -1, 4)["ready"] == true;
                if tick == 0 {
                    assert!(!acknowledged);
                }
                walk();
                app.update();
                let now = pose(&app);
                let motion = controller::last_move(&player).unwrap();
                if acknowledged {
                    let gravity = -9.81 / (rate * rate);
                    assert!(
                        (motion.requested[1] - gravity).abs() < 0.00001,
                        "{motion:?}"
                    );
                    // The 120 Hz stationary step is below the default minimum.
                    let skipped = !moving && rate == 120.;
                    assert_eq!(motion.skipped, skipped, "{motion:?}");
                    let expected = if skipped { 0. } else { gravity };
                    assert!(
                        (motion.effective[1] - expected).abs() < 0.00001,
                        "rate {rate} moving {moving}: {motion:?}, {:?}",
                        motor::state_of(&player)
                    );
                    assert!(((now.y - previous.y) - expected).abs() < 0.00001);
                    assert!(!motion.grounded);
                    if moving {
                        assert!(now.z > previous.z);
                    }
                    assert!(!motor::state_of(&player).unwrap().grounded);
                    app.update();
                    assert!(
                        ((pose(&app).y - now.y) - 2. * gravity).abs() < 0.00001,
                        "second tick {:?}",
                        controller::last_move(&player)
                    );
                    falling = true;
                    break;
                }
                assert!(
                    (now.y - floor).abs() < 0.00001,
                    "premature drop before removal at {now:?}"
                );
                previous = now;
            }
            assert!(falling);
        }
    }
}

#[test]
fn clipped_sand_brush_moves_the_installed_floor_like_a_single_cell() {
    use bevy::ecs::system::RunSystemOnce;
    use bevy_rapier3d::prelude as rp;

    for streamed in [false, true] {
        let (mut app, _, _) = play(
            [8.5, 3., 8.5],
            json!({
                "preset":"empty","size":[32,8,32],"streamed":streamed,
                "solid":true,"voxel_size":1.,"origin":[0,0,0],
                "lighting":false,"ticks":true,"random_tick_speed":0,
                "blocks":[r#"{"name":"sand","falls":true}"#],
                "edits":["fill 0 0 0 31 0 31 stone"]
            }),
            60.,
        );
        for (start, end) in [(-120000, 0), (4, 4)] {
            act_for_test_scoped(
                &mut app,
                ID,
                "fill",
                json!({
                    "x1":start,"x2":end,"y1":4,"y2":4,"z1":1,"z2":1,"material":"sand"
                }),
            );
        }
        let mut installed = Vec::new();
        for _ in 0..12 {
            app.update();
            installed.push(
                app.world_mut()
                    .run_system_once(|ctx: rp::ReadRapierContext| {
                        ctx.single()
                            .unwrap()
                            .with_query_pipeline(rp::QueryFilter::default(), |q| {
                                [0.5, 4.5].map(|x| {
                                    q.cast_ray_and_get_normal(
                                        Vec3::new(x, 7., 1.5),
                                        Vec3::NEG_Y,
                                        8.,
                                        true,
                                    )
                                    .expect("floor at the map edge")
                                    .1
                                    .point
                                    .y
                                })
                            })
                    })
                    .unwrap(),
            );
        }
        assert!(
            installed.iter().all(|[a, b]| (a - b).abs() < 0.001),
            "{streamed}: {installed:?}"
        );
        assert!(
            (installed.last().unwrap()[0] - 2.).abs() < 0.001,
            "{installed:?}"
        );
        for x in [0.5, 4.5] {
            let hit = query(
                &app,
                "surface_pick",
                json!({
                    "x":x,"y":7,"z":1.5,"dx":0,"dy":-1,"dz":0,"reach":8,"collision":true
                }),
            );
            assert_eq!(hit["cell"][1], 1, "{hit}");
            assert_eq!(status(&app, x as i32, 1)["ready"], true);
        }
    }
}

#[test]
fn installed_solid_colliders_follow_the_model_at_a_signed_seam() {
    use bevy::ecs::system::RunSystemOnce;
    use bevy_rapier3d::prelude as rp;
    const CORNER: &str =
        include_str!("../../../plugins/voxel/samples/signed-dock/assets/blocks/corner.blockdef");
    const WEDGE: &str =
        include_str!("../../../plugins/voxel/samples/signed-dock/assets/blocks/wedge.blockdef");
    const RAYS: [(f32, f32); 5] = [
        (-0.9, 2.5),
        (-0.5, 2.5),
        (-0.5, 2.9),
        (0.5, 2.25),
        (0.5, 2.75),
    ];
    let pick = |app: &App, x: f32, z: f32| {
        query(
            app,
            "surface_pick",
            json!({"x":x,"y":4,"z":z,"dx":0,"dy":-1,"dz":0,"reach":5,"collision":true}),
        )
    };
    let measure = |app: &mut App| {
        app.world_mut()
            .run_system_once(|context: rp::ReadRapierContext| {
                context.single().unwrap().with_query_pipeline(
                    rp::QueryFilter::default(),
                    |pipeline| {
                        RAYS.map(|(x, z)| {
                            let (_, hit) = pipeline
                                .cast_ray_and_get_normal(Vec3::new(x, 4., z), Vec3::NEG_Y, 5., true)
                                .expect("installed terrain");
                            (hit.point.y, hit.normal)
                        })
                    },
                )
            })
            .unwrap()
    };
    for rate in [30., 60.] {
        let (mut app, player, entity) = play(
            [-0.5, 1.98, 5.5],
            json!({
                "preset":"empty","min_cell":[-32,0,0],"size":[64,32,32],
                "solid":true,"streamed":true,"stream_radius":2,"pages_per_tick":8,
                "lighting":false,"ticks":false,"blocks":[CORNER,WEDGE],
                "edits":["fill -4 0 0 4 0 9 stone","set -1 1 2 corner[facing=south]","set 0 1 2 roof[facing=south]"]
            }),
            rate,
        );
        let shape_status =
            |app: &App, x: i32| query(app, "tile_status", json!({"x":x,"y":1,"z":2}));
        let check = |app: &mut App, expected: [f32; 5]| {
            for x in [-1, 0] {
                let s = shape_status(app, x);
                assert_eq!(s["ready"], true, "{s}");
            }
            let hits = measure(app);
            for (i, ((y, n), target)) in hits.into_iter().zip(expected).enumerate() {
                assert!((y - target).abs() < 0.0001, "{rate} {i} {hits:?}");
                let normal = if i < 3 {
                    Vec3::Y
                } else {
                    Vec3::new(0., 1., -1.).normalize()
                };
                let (x, z) = RAYS[i];
                let hit = pick(app, x, z);
                assert_eq!(hit["status"], "hit", "{hit}");
                assert_eq!(hit["collision_ready"], true);
                assert!((hit["point"][1].as_f64().unwrap() as f32 - y).abs() < 1e-4);
                let picked = serde_json::from_value::<[f32; 3]>(hit["normal"].clone()).unwrap();
                assert!(Vec3::from_array(picked).dot(n) > 0.9999);
                assert_eq!(hit["placement_face"].is_null(), target < 2.);
                assert!(n.dot(normal) > 0.9999, "{rate} {i} {hits:?}");
            }
        };
        check(&mut app, [2., 1.25, 2., 1.25, 1.75]);
        for (shape, y) in [("force_cube", 2.), ("default", 1.25)] {
            act_for_test_scoped(
                &mut app,
                ID,
                "shape",
                json!({"x":-1,"y":1,"z":2,"shape":shape}),
            );
            assert_eq!(status(&app, -1, 2)["ready"], true);
            let pending = shape_status(&app, -1);
            let waiting = pick(&app, -0.5, 2.5);
            assert_eq!(waiting["status"], "not_ready", "{waiting}");
            assert_eq!(waiting["hit"], false);
            assert_eq!(pick(&app, 0.5, 2.25)["status"], "hit");
            assert_eq!(pending["ready"], false, "{pending}");
            for _ in 0..4 {
                app.update();
                assert!(motor::state_of(&player).unwrap().grounded);
                assert!(
                    (app.world().get::<Transform>(entity).unwrap().translation.y - 1.98).abs()
                        < 0.005
                );
            }
            check(&mut app, [2., y, 2., 1.25, 1.75]);
        }
    }
}

fn dock_walk(rate: f32, edit: bool) -> Vec<Vec3> {
    let (mut app, player, entity) = dock(rate, 1.98);
    let pose = |app: &App| app.world().get::<Transform>(entity).unwrap().translation;
    let mut path = vec![pose(&app)];
    let args = json!({"ops":[{"op":"remove","cell":[-6,0,4]},{"op":"remove","cell":[2,0,4]}]});
    for (op, action) in [
        ("edit_batch", args),
        ("edit_history", json!({"direction":"undo"})),
        ("edit_history", json!({"direction":"redo"})),
    ] {
        let prior = status(&app, -6, 4);
        if edit {
            act_for_test_scoped(&mut app, ID, op, action);
            let last = query(&app, "last_edit", json!({}))["receipt"].clone();
            assert_eq!(last["status"], "accepted", "{last}");
            assert_eq!(last["changed"], 2);
            for x in [-6, 2] {
                assert_eq!(status(&app, x, 4)["ready"], false);
            }
            assert_eq!(status(&app, -1, 4)["ready"], true);
        }
        for _ in 0..5 {
            motor::submit_input(&player, [0., 0., 1.], false, false, false, false);
            app.update();
            let next = pose(&app);
            let state = motor::state_of(&player).unwrap();
            assert!(
                state.grounded
                    && state.velocity[1].abs() < 0.001
                    && next.z > path.last().unwrap().z,
                "{op} at {rate}: {next:?} {state:?}"
            );
            path.push(next);
        }
        for x in [-6, 2] {
            let current = status(&app, x, 4);
            assert_eq!(current["ready"], true, "{op} at {rate} x={x}: {current}");
        }
        assert_eq!(
            status(&app, -6, 4)["collision"]["installed"] != prior["collision"]["installed"],
            edit
        );
    }
    path
}

#[test]
fn stroke_and_inverse_publish_only_their_two_holes_while_walking() {
    for rate in [30., 60., 120.] {
        let control = dock_walk(rate, false);
        let edited = dock_walk(rate, true);
        let peak = control
            .iter()
            .zip(&edited)
            .map(|(a, b)| (a.y - b.y).abs())
            .fold(0., f32::max);
        assert!(
            control
                .iter()
                .chain(&edited)
                .all(|p| (p.y - 1.98).abs() < 0.002),
            "{rate}: {control:?} {edited:?}"
        );
        assert!(peak < 0.002, "{rate}: {control:?} {edited:?}");
    }
}

#[test]
fn window_exit_saves_the_last_fixed_pose_before_the_periodic_save() {
    use blockloom_plugin_api::manifest::Capability;
    use blockloom_plugin_host::{
        module::CodeModule,
        native::NativeModule,
        services::HostServices,
        storage::{BlobStore, MemoryStore},
        world::{Preloaded, WorldPlugins},
    };
    use std::{collections::BTreeSet, sync::Arc};
    let store = Arc::new(MemoryStore::new());
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut engine = Engine::new(rx, Mode::ThreeD);
    engine.project.set_plugin_resource(PluginRecord::new(
        ID,
        "world",
        1,
        json!({
            "preset":"empty","size":[16,16,16],"persistent":true,
        }),
    ));
    let module = unsafe {
        NativeModule::from_entry(
            blockloom_voxel::blockloom_plugin_entry_v1,
            BTreeSet::from([Capability::ProjectStorage]),
            HostServices::new("0.0.1")
                .with_save_store(store.clone())
                .for_plugin(ID),
        )
    }
    .unwrap();
    let schema: Value = serde_json::from_str(include_str!(
        "../../../plugins/voxel/package/schemas/voxel.json"
    ))
    .unwrap();
    let modules = WorldPlugins::with_modules(vec![Preloaded {
        id: ID.into(),
        module: CodeModule::Native(module),
        hooks: serde_json::from_value(schema["hooks"].clone()).unwrap(),
        blocks: vec![],
    }])
    .unwrap();
    let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
    app.update();
    super::install(&mut app.world_mut().non_send_mut::<Engine>(), modules);
    for (op, args) in [
        ("set", json!({"x":3,"y":1,"z":4,"material":"stone"})),
        (
            "assemble",
            json!({"x1":3,"y1":1,"z1":4,"x2":3,"y2":1,"z2":4,"label":"deck"}),
        ),
        (
            "assembly_trip",
            json!({"id":1,"dx":0,"dy":0,"dz":2,"turn":36,"seconds":2,"return_home":true}),
        ),
    ] {
        act_for_test_scoped(&mut app, ID, op, args);
    }
    let stored = || -> Value {
        let keys = store.list("").unwrap();
        assert_eq!(keys.len(), 1);
        serde_json::from_slice(&store.read(&keys[0].0).unwrap().unwrap()).unwrap()
    };
    let initial = stored();
    assert_eq!(initial["assemblies"][0]["trip"]["elapsed"], 0.);
    for _ in 0..20 {
        app.update();
    }
    let last = query(&app, "world.save", json!({}))["state"].clone();
    assert!(last["assemblies"][0]["trip"]["elapsed"].as_f64().unwrap() > 0.2);
    assert_eq!(stored(), initial);
    app.world_mut().non_send_mut::<Engine>().paused = true;
    app.add_systems(
        Last,
        (|mut exit: MessageWriter<AppExit>| {
            exit.write(AppExit::Success);
        })
        .before(bevy::app::OnAppExitSystems),
    );
    app.update();
    assert!(!app.world().non_send::<Engine>().plugins.active());
    assert_eq!(stored(), last);
    app.update();
    assert_eq!(stored(), last);
}

#[test]
fn moving_solid_picks_require_the_installed_member_shape_and_pose() {
    use bevy::ecs::system::RunSystemOnce;
    use bevy_rapier3d::prelude as rp;
    const CORNER: &str =
        include_str!("../../../plugins/voxel/samples/signed-dock/assets/blocks/corner.blockdef");
    const WEDGE: &str =
        include_str!("../../../plugins/voxel/samples/signed-dock/assets/blocks/wedge.blockdef");
    let pick = |app: &App, x: f32, z: f32| {
        query(
            app,
            "surface_pick",
            json!({
                "x":x,"y":4,"z":z,"dx":0,"dy":-1,"dz":0,"reach":5,"collision":true
            }),
        )
    };
    let check = |app: &mut App, x: f32, z: f32, y: f32, owner: Value| {
        let hit = pick(app, x, z);
        assert_eq!(hit["status"], "hit", "{hit}");
        assert_eq!(hit["assembly"], owner, "{hit}");
        let height = app
            .world_mut()
            .run_system_once(move |context: rp::ReadRapierContext| {
                context
                    .single()
                    .unwrap()
                    .with_query_pipeline(rp::QueryFilter::default(), |q| {
                        let (_, h) = q
                            .cast_ray_and_get_normal(Vec3::new(x, 4., z), Vec3::NEG_Y, 5., true)
                            .unwrap();
                        h.point.y
                    })
            })
            .unwrap();
        assert!((height - y).abs() < 0.0001, "{height} vs {y} at ({x}, {z})");
        assert!(
            (hit["point"][1].as_f64().unwrap() as f32 - y).abs() < 0.0001,
            "{hit}"
        );
    };
    for (rate, streamed) in [(30., false), (60., true)] {
        let (mut app, player, _) = play(
            [-0.5, 1.98, 6.5],
            json!({
                "preset":"empty","min_cell":[-32,0,0],"size":[64,32,32],"stream_radius":2,
                "streamed":streamed,"solid":true,"pages_per_tick":8,"lighting":false,"ticks":false,"blocks":[CORNER,WEDGE],
                "edits":["fill -4 0 0 4 0 9 stone","set -1 1 2 corner[facing=south]","set 0 1 2 roof[facing=south]"]
            }),
            rate,
        );
        let step = |app: &mut App| {
            for _ in 0..5 {
                app.update();
                assert!(motor::state_of(&player).unwrap().grounded);
            }
        };
        check(&mut app, -0.5, 2.5, 1.25, Value::Null);
        act_for_test_scoped(
            &mut app,
            ID,
            "assemble",
            json!({"x1":-1,"y1":1,"z1":2,"x2":0,"y2":1,"z2":2}),
        );
        assert_eq!(pick(&app, -0.5, 2.5)["status"], "not_ready");
        step(&mut app);
        check(&mut app, -0.5, 2.5, 1.25, json!(1));
        check(&mut app, 0.5, 2.75, 1.75, json!(1));
        act_for_test_scoped(
            &mut app,
            ID,
            "assembly_place",
            json!({"id":1,"x":2.5,"y":1,"z":5,"yaw":90}),
        );
        assert_eq!(pick(&app, 2.5, 5.5)["status"], "not_ready");
        step(&mut app);
        check(&mut app, -0.5, 2.5, 1., Value::Null);
        check(&mut app, 2.5, 5.5, 1.25, json!(1));
        check(&mut app, 2.9, 5.5, 2., json!(1));
        check(&mut app, 2.25, 4.5, 1.25, json!(1));
        act_for_test_scoped(
            &mut app,
            ID,
            "assembly_set",
            json!({"id":1,"x":2,"y":0,"z":0,"material":"wood"}),
        );
        assert_eq!(pick(&app, 2.5, 5.5)["status"], "not_ready");
        step(&mut app);
        check(&mut app, 2.5, 3.5, 2., json!(1));
        act_for_test_scoped(&mut app, ID, "dock", json!({"id":1}));
        assert_eq!(pick(&app, 2.5, 5.5)["status"], "not_ready");
        step(&mut app);
        check(&mut app, 2.5, 5.5, 1.25, Value::Null);
        check(&mut app, 2.25, 4.5, 1.25, Value::Null);
    }
}

#[test]
fn a_hidden_deck_moves_with_the_same_installed_body_and_collider() {
    use crate::plugin_meshes::{PluginBody, PluginMemberTag};
    use bevy::ecs::system::RunSystemOnce;
    use bevy_rapier3d::prelude as rp;
    let (mut app, player, _) = play(
        [0.5, 1.98, 6.5],
        json!({"preset":"empty","size":[160,32,160],"solid":true,"streamed":true,
            "simulation_chunks":0,"distant_chunks":0,"vertical_radius":0,"pages_per_tick":2,
            "edits":["fill 0 0 0 9 0 9 stone","fill 2 1 2 5 1 5 wood"]}),
        60.,
    );
    act_for_test_scoped(
        &mut app,
        ID,
        "assemble",
        json!({"x1":2,"y1":1,"z1":2,"x2":5,"y2":1,"z2":5}),
    );
    let check = |app: &mut App, at: Vec3, expected: Visibility| {
        let view = json!({"position":[0.5,3.,6.5],"forward":[0,0,-1],"up":[0,1,0],
            "viewport_width":960,"viewport_height":720,"fov_y":70});
        for _ in 0..5 {
            act_for_test_scoped(app, ID, "hook.stream", json!({"view":view}));
            app.update();
        }
        assert!(motor::state_of(&player).unwrap().grounded);
        let hit = app
            .world_mut()
            .run_system_once(move |ctx: rp::ReadRapierContext| {
                ctx.single()
                    .unwrap()
                    .with_query_pipeline(rp::QueryFilter::default(), |q| {
                        q.cast_ray_and_get_normal(at + Vec3::Y * 3., Vec3::NEG_Y, 4., true)
                            .unwrap()
                    })
            })
            .unwrap();
        let mut members = app.world_mut().query::<(
            Entity,
            &PluginBody,
            &Visibility,
            &PluginMemberTag,
            &rp::RapierRigidBodyHandle,
            &rp::RapierColliderHandle,
        )>();
        let (entity, body, visible, member, handle, collider) =
            members.single(app.world()).unwrap();
        assert_eq!(*body, PluginBody::new(ID, "assembly/1"));
        assert_eq!(*visible, expected);
        assert_eq!(hit.0, entity);
        assert!((hit.1.point.y - at.y - 1.).abs() < 1e-4);
        (entity, *member, handle.0, collider.0)
    };
    let start = Vec3::new(4., 1., 4.);
    let installed = check(&mut app, start, Visibility::Inherited);
    for (pose, visible) in [
        (Vec3::new(4., 110., 4.), Visibility::Hidden),
        (Vec3::new(110., 1., 4.), Visibility::Hidden),
        (start, Visibility::Inherited),
    ] {
        act_for_test_scoped(
            &mut app,
            ID,
            "assembly_place",
            json!({"id":1,"x":pose.x,"y":pose.y,"z":pose.z,"yaw":25}),
        );
        assert_eq!(installed, check(&mut app, pose, visible));
    }
}

#[test]
fn dynamic_deck_keeps_the_open_pocket_and_sloped_collider_through_edits() {
    use bevy::ecs::system::RunSystemOnce;
    use bevy_rapier3d::prelude as rp;
    const CORNER: &str =
        include_str!("../../../plugins/voxel/samples/signed-dock/assets/blocks/corner.blockdef");
    const WEDGE: &str =
        include_str!("../../../plugins/voxel/samples/signed-dock/assets/blocks/wedge.blockdef");
    let (mut app, _, _) = play(
        [-0.5, 1.98, 6.5],
        json!({
            "preset":"empty","min_cell":[-32,0,0],"size":[64,32,32],
            "solid":true,"lighting":false,"ticks":false,
            "blocks":[CORNER,WEDGE,
                r#"{"name":"lamp","id":30,"emission":6,"embed":{"into":["*"]}}"#,
                r#"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":4}}"#,
                r#"{"name":"ghost","id":60,"collide":false}"#],
            "edits":["fill -4 0 0 4 0 9 stone","fill -1 1 2 2 1 2 wood","set -1 2 2 corner[facing=south]","set 0 2 2 roof[facing=south]"]
        }),
        60.,
    );
    // Keep a free dynamic body clear of the ground while checking exact heights.
    for mut config in app
        .world_mut()
        .query::<&mut rp::RapierConfiguration>()
        .iter_mut(app.world_mut())
    {
        config.gravity = Vec3::ZERO;
    }
    let step = |app: &mut App| {
        for _ in 0..6 {
            app.update();
        }
        let mut members = app.world_mut().query::<(
            Entity,
            &crate::plugin_meshes::PluginBody,
            &rp::RigidBody,
            &rp::RapierRigidBodyHandle,
            &rp::Collider,
        )>();
        let (e, _, body, handle, collider) = members
            .iter(app.world())
            .find(|(_, p, ..)| p.0.ends_with("/assembly/1"))
            .unwrap();
        assert_eq!(*body, rp::RigidBody::Dynamic);
        assert!(collider.raw.as_compound().is_some());
        (e, handle.0)
    };
    let check = |app: &mut App, x: f32, z: f32, y: f32| {
        let hit = query(
            app,
            "surface_pick",
            json!({"x":x,"y":5,"z":z,"dx":0,"dy":-1,"dz":0,"reach":6,"collision":true}),
        );
        assert_eq!(hit["status"], "hit", "{hit}");
        assert_eq!(hit["assembly"], 1, "{hit}");
        let height = app
            .world_mut()
            .run_system_once(move |context: rp::ReadRapierContext| {
                context
                    .single()
                    .unwrap()
                    .with_query_pipeline(rp::QueryFilter::default(), |q| {
                        q.cast_ray_and_get_normal(Vec3::new(x, 5., z), Vec3::NEG_Y, 6., true)
                            .unwrap()
                            .1
                            .point
                            .y
                    })
            })
            .unwrap();
        assert!(
            (hit["point"][1].as_f64().unwrap() as f32 - y).abs() < 0.0002,
            "{hit}"
        );
        assert!((height - y).abs() < 0.0002, "{height} vs {y} at {x} {z}");
    };
    act_for_test_scoped(
        &mut app,
        ID,
        "assemble",
        json!({"x1":-1,"y1":1,"z1":2,"x2":2,"y2":2,"z2":2,"authority":"dynamic"}),
    );
    let member = step(&mut app);
    check(&mut app, -0.5, 2.5, 2.25);
    check(&mut app, 0.5, 2.75, 2.75);
    check(&mut app, 1.5, 2.5, 2.);
    let version = query(&app, "assemblies", json!({}))["assemblies"][0]["version"].clone();
    act_for_test_scoped(
        &mut app,
        ID,
        "edit_batch",
        json!({"assembly":1,"expected":version,"ops":[
            {"op":"place","cell":[2,1,0],"material":"stone"},
            {"op":"chip","cell":[2,1,0],"region":[[1,2,1],[7,8,7]]},
            {"op":"embed","cell":[2,1,0],"material":"lamp","region":[[3,2,3],[5,8,5]]},
            {"op":"pour","cell":[2,1,0],"material":"water","sub":[1,2,1],"amount":96},
            {"op":"place","cell":[3,1,0],"material":"ghost"}
        ]}),
    );
    assert_eq!(step(&mut app), member);
    check(&mut app, 1.3125, 2.4375, 2.25);
    check(&mut app, 1.5, 2.5, 3.);
    check(&mut app, 1.05, 2.05, 3.);
    check(&mut app, 2.5, 2.5, 2.);
    check(&mut app, 0.5, 2.25, 2.25);
    let wet = query(
        &app,
        "surface_pick",
        json!({"x":1.3125,"y":5,"z":2.4375,"dx":0,"dy":-1,"dz":0,"reach":6,"fluids":true,"collision":true}),
    );
    assert_eq!(wet["kind"], "fluid", "{wet}");
    act_for_test_scoped(&mut app, ID, "edit_history", json!({"direction":"undo"}));
    assert_eq!(step(&mut app), member);
    check(&mut app, 1.5, 2.5, 2.);
    check(&mut app, 0.5, 2.75, 2.75);
}

#[test]
fn installed_hex_post_matches_surface_rays_and_capsule_sweeps_at_a_signed_seam() {
    use bevy::ecs::system::RunSystemOnce;
    use bevy_rapier3d::{
        prelude as rp,
        rapier::parry::{query::ShapeCastOptions, shape::Capsule},
    };
    const BASALT: &str = include_str!("../../../plugins/voxel/samples/signed-dock/basalt.blockdef");
    let (mut app, _, _) = play(
        [-0.5, 2.08, 5.5],
        json!({
            "preset":"empty","min_cell":[-32,0,0],"size":[64,32,32],"streamed":true,"solid":true,
            "lighting":false,"ticks":false,"stream_radius":2,"pages_per_tick":8,
            "blocks":[BASALT],"edits":["fill -4 0 0 4 0 9 stone",
            "set -1 1 2 basalt[facing=south]","set 0 1 2 basalt[facing=west]"]
        }),
        60.,
    );
    for (x, z, top) in [
        (-0.5, 2.5, 2.),
        (-0.91, 2.07, 1.),
        (-0.5, 2.04, 2.),
        (0.5, 2.03, 1.),
        (0.5, 2.5, 2.),
    ] {
        let picked = query(
            &app,
            "surface_pick",
            json!({"x":x,"y":4,"z":z,"dx":0,"dy":-1,"dz":0,"reach":5,"collision":true}),
        );
        assert_eq!(picked["status"], "hit", "{picked}");
        assert!((picked["point"][1].as_f64().unwrap() as f32 - top).abs() < 1e-4);
        let (ray, sweep) = app
            .world_mut()
            .run_system_once(move |context: rp::ReadRapierContext| {
                context
                    .single()
                    .unwrap()
                    .with_query_pipeline(rp::QueryFilter::default(), |q| {
                        let at = Vec3::new(x, 4., z);
                        let (_, r) = q
                            .cast_ray_and_get_normal(at, Vec3::NEG_Y, 5., true)
                            .unwrap();
                        let (_, s) = q
                            .cast_shape(
                                at,
                                Quat::IDENTITY,
                                Vec3::NEG_Y,
                                &Capsule::new_y(0.1, 0.01),
                                ShapeCastOptions {
                                    max_time_of_impact: 5.,
                                    ..Default::default()
                                },
                            )
                            .unwrap();
                        (r.point.y, 4. - s.time_of_impact - 0.11)
                    })
            })
            .unwrap();
        assert!(
            (ray - top).abs() < 1e-4 && (sweep - top).abs() < 0.002,
            "{x} {z}: {ray} {sweep}"
        );
    }
}

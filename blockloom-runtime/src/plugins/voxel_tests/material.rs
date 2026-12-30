//! Native linked VOXEL, coupled field and installed Rapier shape checks.

mod checkpoint;

#[cfg(target_os = "linux")]
mod publication_cost;

use super::*;
use crate::plugins::{applied, apply, effect_error};
use bevy::ecs::system::RunSystemOnce;
use bevy_rapier3d::prelude as rp;
use blockloom_core::matter::{Field, FieldSpec};

fn act(app: &mut App, op: &'static str, args: Value) -> Value {
    app.world_mut()
        .run_system_once_with(
            |In((op, args)): In<(&'static str, Value)>,
             mut engine: NonSendMut<Engine>,
             queries: crate::queries::PhysicsAccess| {
                let world = engine.plugins.world.clone().unwrap();
                let (answer, effects) = queries.scope(engine.contact_ticks, || {
                    world.borrow_mut().act_with_answer(ID, op, &args).unwrap()
                });
                let effects = applied(effects);
                assert_eq!(effect_error(&effects), None);
                apply(&mut engine, effects);
                answer
            },
            (op, args),
        )
        .unwrap()
}

fn bank_project(streamed: bool, player_x: f32) -> (Project, String) {
    let (mut project, id) = walk_project(
        [player_x, 3.6, 4.5],
        json!({
            "preset":"empty","min_cell":[-32,0,0],"size":[64,32,32],
            "solid":true,"streamed":streamed,"stream_radius":2,"pages_per_tick":8,
            "palette_density":[1000,1500,1500,1300],
            "voxel_size":1.0,"origin":[0,0,0],"lighting":false,"ticks":true,
            "visual_lod":false,"distant_chunks":0,
            "edits":["fill -16 0 0 15 0 15 stone","set -1 1 4 dirt"]
        }),
        60.,
    );
    project
        .actor_mut(&id)
        .unwrap()
        .components
        .insert(ActorComponent::Moisture {
            moisture: blockloom_core::material_flow::MoistureSpec {
                start: 0.25,
                ..Default::default()
            },
        });
    (project, id)
}

fn bank(streamed: bool, player_x: f32) -> (App, Entity) {
    let (project, id) = bank_project(streamed, player_x);
    let mut app = linked_world(project);
    crate::moisture::register(&mut app);
    for _ in 0..90 {
        app.update();
    }
    let actor = app.world().non_send::<Engine>().entities[&id];
    (app, actor)
}

fn check_walker(app: &App) {
    let owner = app.world().resource::<crate::moisture::MoistureWorld>();
    let engine = app.world().non_send::<Engine>();
    let actor = &engine.project.actors[0];
    assert_eq!(owner.node(&actor.id).unwrap().moisture, 0.25);
    assert_eq!(owner.imbalance(), 0.);
}

fn change() -> Value {
    json!({"from":[-1,1,4],"to":[0,1,4],"before":2,"after":3})
}

fn probe(app: &App) -> Value {
    let answer = query(app, "material_probe", change());
    assert_eq!(answer["status"], "ready", "{answer}");
    answer["cut"].clone()
}

fn blocks(app: &App) -> [u64; 2] {
    [-1, 0].map(|x| {
        query(app, "get", json!({"x":x,"y":1,"z":4}))["material"]
            .as_u64()
            .unwrap()
    })
}

fn terrain_rays(
    context: rp::ReadRapierContext,
    terrain: Query<(), With<crate::plugin_meshes::PluginMemberTag>>,
) -> [Option<f32>; 4] {
    let predicate = |e: Entity, _: &bevy_rapier3d::rapier::geometry::Collider| terrain.contains(e);
    let filter = rp::QueryFilter::only_fixed().predicate(&predicate);
    context.single().unwrap().with_query_pipeline(filter, |p| {
        [-0.5, 0.5, 3.5, 22.5].map(|x| {
            p.cast_ray_and_get_normal(Vec3::new(x, 5., 4.5), Vec3::NEG_Y, 6., true)
                .map(|hit| hit.1.point.y)
        })
    })
}

fn heights(app: &mut App) -> [f32; 2] {
    let [left, right, _, _] = app.world_mut().run_system_once(terrain_rays).unwrap();
    [left.unwrap(), right.unwrap()]
}

// Check the actual Bevy mesh. Brown dirt and green grass use opposite channel order.
fn check_cap(app: &mut App, x: i32, grass: bool) {
    use bevy::mesh::VertexAttributeValues;
    let mut caps = std::collections::BTreeSet::new();
    let mut terrain = app
        .world_mut()
        .query_filtered::<(&Mesh3d, &Transform), With<crate::plugin_meshes::PluginMesh>>();
    let meshes = app.world().resource::<Assets<Mesh>>();
    for (handle, pose) in terrain.iter(app.world()) {
        let mesh = meshes.get(&handle.0).unwrap();
        let points = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap();
        let normals = mesh
            .attribute(Mesh::ATTRIBUTE_NORMAL)
            .unwrap()
            .as_float3()
            .unwrap();
        let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            panic!("Missing color on terrain mesh")
        };
        for ((point, normal), color) in points.iter().zip(normals).zip(colors) {
            let p = pose.transform_point(Vec3::from(*point));
            if p.y == 2. && normal[1] > 0.99 {
                assert_eq!(
                    color[1] > color[0],
                    grass,
                    "wrong cap color at {p:?}: {color:?}"
                );
                caps.insert((p.x as i32, p.z as i32));
            }
        }
    }
    assert_eq!(caps, [(x, 4), (x, 5), (x + 1, 4), (x + 1, 5)].into());
}

// The fixture owns one save record for both inventories and the terrain checkpoint.
fn reopen(mut app: App, spec: &FieldSpec, field: &Field) -> (App, Field) {
    use blockloom_core::project::{read_project_dir, save_project};
    use blockloom_plugin_host::storage::{BlobOp, BlobStore, DiskStore};

    let project = &app.world().non_send::<Engine>().project;
    let dir = std::env::temp_dir().join(format!("blockloom-bank-{}", project.id));
    std::fs::create_dir(&dir).unwrap();
    save_project(project, &dir).unwrap();
    let saved = query(&app, "world.save", json!({}));
    let data = serde_json::to_vec(&(field, saved)).unwrap();
    DiskStore::new(&dir, false)
        .commit(&[BlobOp::Write {
            key: "bank.json".into(),
            data,
        }])
        .unwrap();
    crate::plugins::end(&mut app.world_mut().non_send_mut::<Engine>());
    drop(app);

    let project = read_project_dir(&dir).unwrap();
    let bytes = DiskStore::new(&dir, true)
        .read("bank.json")
        .unwrap()
        .unwrap();
    let (restored, saved): (Field, Value) = serde_json::from_slice(&bytes).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    restored.validate(spec).unwrap();
    assert_eq!(&restored, field);
    let mut app = linked_world(project);
    crate::moisture::register(&mut app);
    for _ in 0..6 {
        app.update();
    }
    assert_eq!(blocks(&app), [2, 0]);
    act(&mut app, "world.restore", saved);
    for _ in 0..6 {
        app.update();
    }
    (app, restored)
}

#[test]
fn wet_bank_moves_once_at_a_signed_seam_and_both_colliders_follow() {
    for streamed in [false, true] {
        let (mut app, actor) = bank(streamed, -0.5);
        let y = |app: &App| app.world().get::<Transform>(actor).unwrap().translation.y;
        assert!((y(&app) - 2.98).abs() < 0.01);
        assert_eq!(heights(&mut app), [2., 1.]);
        check_cap(&mut app, -1, false);
        check_walker(&app);
        let spec = FieldSpec::demo();
        let mut field = Field::new(&spec).unwrap();
        let mut publication = Value::Null;
        let water =
            |f: &Field| ["left", "right", "bank"].map(|id| f.read(&spec, id, "water").unwrap());
        let mut absorbed = 0;
        for tick in 1..=32 {
            let mut trial = field.clone();
            trial
                .step(&spec, |_, key| {
                    i64::from(matches!(key, "valve" | "dig") || (streamed && key == "heat"))
                })
                .unwrap();
            trial.validate(&spec).unwrap();
            // Until first wetting the inlet is saturated. Eliminate both vessel levels.
            absorbed = (17 * absorbed + 60 * (tick - 1)) / 20;
            assert_eq!(
                water(&trial),
                [10000 - 120 * tick, 120 * tick - absorbed, absorbed]
            );
            assert_eq!(trial.read(&spec, "bank", "stress"), Some(absorbed + 200));
            let supplied = if streamed { 50 * tick } else { 0 };
            assert_eq!(trial.read(&spec, "bank", "heat"), Some(supplied));
            assert_eq!(
                trial.read(&spec, "bank", "hot"),
                Some(i64::from(supplied >= 1250))
            );
            if trial.read(&spec, "bank", "wet") == Some(1) {
                assert_eq!(tick, 32);
                assert_eq!(water(&trial), [6160, 3334, 506]);
                assert_eq!(field.read(&spec, "bank", "wet"), Some(0));
                assert_eq!(trial.transitions().len(), 1);
                let transition = trial.transitions()[0];
                let thermal = if streamed { 2 } else { 0 };
                assert_eq!(
                    (transition.cell, transition.before, transition.after),
                    (2, thermal, thermal | 5)
                );
                let cut = probe(&app);
                let accepted = act(&mut app, "material_transition", cut.clone());
                assert_eq!(accepted["status"], "accepted", "{accepted}");
                field = trial;
                assert_eq!(blocks(&app), [0, 3]);
                publication = accepted["publication"].clone();
                assert_eq!(publication["submitted"].as_array().unwrap().len(), 2);
                assert_ne!(publication["submitted"], cut["installed"]);
                let waiting = query(&app, "material_installed", publication.clone());
                assert_eq!(waiting["status"], "not_ready", "{waiting}");
                let repeated = act(&mut app, "material_transition", cut.clone());
                assert_eq!(repeated["status"], "duplicate");
                assert_eq!(repeated["publication"], publication);
                assert_eq!(repeated["effects"], json!([]));
                let mut conflict = cut;
                conflict["change"]["after"] = json!(4);
                assert_eq!(
                    act(&mut app, "material_transition", conflict)["status"],
                    "stale"
                );
                break;
            }
            if supplied == 1250 {
                assert_eq!(trial.transitions().len(), 1);
                let transition = trial.transitions()[0];
                assert_eq!(
                    (transition.cell, transition.before, transition.after),
                    (2, 0, 2)
                );
            } else {
                assert!(trial.transitions().is_empty());
            }
            assert_eq!(blocks(&app), [2, 0]);
            field = trial;
            app.update();
        }
        assert_ne!(publication, Value::Null);
        let bank = field
            .inventories()
            .iter()
            .find(|s| s.first_wet.is_some())
            .unwrap();
        assert_eq!(bank.first_wet, Some(field.tick));
        assert_eq!(field.read(&spec, "bank", "failed"), Some(1));
        let mut installed = false;
        for _ in 0..60 {
            app.update();
            let shapes = heights(&mut app);
            assert!(
                shapes == [2., 1.] || shapes == [1., 2.],
                "partial handoff {shapes:?}"
            );
            let report = query(&app, "material_installed", publication.clone());
            if report["status"] == "installed" {
                assert_eq!(shapes, [1., 2.]);
                assert!(
                    report["fixed_tick"].as_u64().unwrap()
                        > publication["cut"]["fixed_tick"].as_u64().unwrap()
                );
                installed = true;
            } else {
                assert!(!installed && report["status"] == "not_ready", "{report}");
            }
        }
        assert!(installed);
        check_cap(&mut app, 0, true);
        check_walker(&app);
        let mut partial = publication.clone();
        partial["submitted"].as_array_mut().unwrap().pop();
        assert_eq!(
            query(&app, "material_installed", partial)["status"],
            "stale"
        );
        assert!((y(&app) - 1.98).abs() < 0.01);
        let (mut app, mut field) = reopen(app, &spec, &field);
        assert_eq!(blocks(&app), [0, 3]);
        assert_eq!(heights(&mut app), [1., 2.]);
        check_cap(&mut app, 0, true);
        check_walker(&app);
        assert_eq!(
            act(&mut app, "material_transition", publication["cut"].clone())["status"],
            "stale"
        );
        assert_eq!(
            query(&app, "material_installed", publication)["status"],
            "stale"
        );
        let mut dry = field.clone();
        dry.step(&spec, |_, key| i64::from(key == "return"))
            .unwrap();
        dry.validate(&spec).unwrap();
        assert_eq!(dry.read(&spec, "bank", "wet"), Some(0));
        assert_eq!(water(&dry), [6400, 3214, 386]);
        if streamed {
            // The pump carries floor(1600 * 120 / 2506) heat. The open bath loses 25.
            assert_eq!(dry.read(&spec, "left", "heat"), Some(76));
            assert_eq!(dry.read(&spec, "bank", "heat"), Some(1499));
            assert_eq!((dry.supplied, dry.removed), (1600, 25));
        }
        let change = json!({"from":[0,1,4],"to":[0,1,4],"before":3,"after":2});
        let ready = query(&app, "material_probe", change);
        assert_eq!(ready["status"], "ready", "{ready}");
        let accepted = act(&mut app, "material_transition", ready["cut"].clone());
        assert_eq!(accepted["status"], "accepted", "{accepted}");
        field = dry;
        assert_eq!(field.read(&spec, "bank", "failed"), Some(0));
        assert_eq!(blocks(&app), [0, 2]);
        for _ in 0..6 {
            app.update();
            assert_eq!(heights(&mut app), [1., 2.]);
        }
        check_cap(&mut app, 0, false);
        check_walker(&app);
        assert_eq!(
            query(&app, "material_installed", accepted["publication"].clone())["status"],
            "installed"
        );
    }
}

#[test]
fn material_changes_reach_each_solve_before_update_without_promoting_stock_edits() {
    #[derive(Default, Resource)]
    struct Solves(Vec<[Option<f32>; 4]>);

    fn sample(
        context: rp::ReadRapierContext,
        terrain: Query<(), With<crate::plugin_meshes::PluginMemberTag>>,
        mut solves: ResMut<Solves>,
    ) {
        solves.0.push(terrain_rays(context, terrain));
    }

    for ordinary in [false, true] {
        let (mut app, actor) = bank(false, -0.5);
        let y = |app: &App| app.world().get::<Transform>(actor).unwrap().translation.y;
        let original = y(&app);
        let cut = probe(&app);
        let accepted = act(&mut app, "material_transition", cut);
        assert_eq!(accepted["status"], "accepted", "{accepted}");
        if ordinary {
            // Check a later ordinary edit on the same tile and another one far away.
            for x in [3, 22] {
                act(
                    &mut app,
                    "set",
                    json!({"x":x,"y":1,"z":4,"material":"wood"}),
                );
            }
        }
        assert_eq!(heights(&mut app), [2., 1.]);
        let dt = app.world().resource::<Time<Fixed>>().timestep();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(dt * 3))
            .init_resource::<Solves>()
            .add_systems(
                FixedPostUpdate,
                sample.after(crate::plugin_meshes::PluginReadbackSet),
            );
        app.update();
        assert_eq!(
            app.world().resource::<Solves>().0,
            [[Some(1.), Some(2.), Some(1.), None]; 3],
            "Rapier observed a stale shape or an unrelated edit crossed the fixed boundary"
        );
        assert!(y(&app) < original - 0.001, "Walker kept the old support");
        let report = query(&app, "material_installed", accepted["publication"].clone());
        if ordinary {
            assert_eq!(report["status"], "stale", "{report}");
            app.update();
            assert_eq!(
                app.world().resource::<Solves>().0[3][2..],
                [Some(2.), Some(2.)]
            );
        } else {
            assert_eq!(report["status"], "installed", "{report}");
        }
    }
}

#[test]
fn stale_tick_aba_occupancy_and_lost_support_keep_the_grid_intact() {
    let (mut app, _) = bank(true, 0.5);
    let old = probe(&app);
    app.update();
    assert_eq!(act(&mut app, "material_transition", old)["status"], "stale");
    let cut = probe(&app);
    let saved = query(&app, "world.save", json!({}));
    for invalid in [0, 1, 4, 65535] {
        let mut request = change();
        request["after"] = json!(invalid);
        assert_eq!(query(&app, "material_probe", request)["status"], "rejected");
    }
    let mut distant = change();
    distant["to"] = json!([i32::MAX, 1, i32::MIN]);
    assert_eq!(query(&app, "material_probe", distant)["status"], "rejected");
    let mut partial = cut.clone();
    partial["installed"].as_array_mut().unwrap().pop();
    assert_eq!(
        act(&mut app, "material_transition", partial)["status"],
        "stale"
    );
    assert_eq!(
        query(&app, "material_transition", cut.clone())["status"],
        "not_ready"
    );
    assert_eq!(
        act(&mut app, "material_transition", cut.clone())["status"],
        "occupied"
    );
    assert_eq!(query(&app, "world.save", json!({})), saved);
    for id in [0, 1] {
        act(&mut app, "set", json!({"x":0,"y":0,"z":4,"material":id}));
    }
    assert_eq!(act(&mut app, "material_transition", cut)["status"], "stale");
    assert_eq!(
        query(&app, "material_probe", change())["status"],
        "not_ready"
    );
    for _ in 0..4 {
        app.update();
    }
    let cut = probe(&app);
    act(&mut app, "set", json!({"x":0,"y":0,"z":4,"material":0}));
    assert_eq!(act(&mut app, "material_transition", cut)["status"], "stale");
    assert_eq!(
        query(&app, "material_probe", change())["status"],
        "unsupported"
    );
    assert_eq!(blocks(&app), [2, 0]);
}

#[test]
fn unloaded_neighbour_is_not_dry_air() {
    let (app, _, _) = play(
        [-12.5, 3., 4.5],
        json!({
            "preset":"empty","min_cell":[-32,0,0],"size":[64,32,32],
            "solid":true,"streamed":true,"simulation_chunks":0,"vertical_radius":0,
            "max_pages":1,"pages_per_tick":1,"voxel_size":1.0,"origin":[0,0,0],
            "lighting":false,"ticks":false,"visual_lod":false,"distant_chunks":0,
            "edits":["fill -16 0 0 15 0 15 stone","set -1 1 4 dirt"]
        }),
        60.,
    );
    let saved = query(&app, "world.save", json!({}));
    let mut same_cell = change();
    same_cell["to"] = same_cell["from"].clone();
    for request in [same_cell, change()] {
        let answer = query(&app, "material_probe", request);
        assert_eq!(answer["status"], "unloaded", "{answer}");
        assert!(
            answer["reason"].as_str().unwrap().contains("[0, 1, 4]"),
            "{answer}"
        );
    }
    assert_eq!(query(&app, "world.save", json!({})), saved);
}

#[test]
fn legacy_levels_and_closed_pockets_keep_their_own_units() {
    let (mut app, _, _) = play(
        [12.5, 3., 4.5],
        json!({
            "preset":"empty","size":[32,16,32],"solid":true,
            "voxel_size":1.0,"origin":[0,0,0],"lighting":false,"ticks":true,
            "random_tick_speed":0,
            "blocks":[r#"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":1,"infinite":false}}"#],
            "edits":["fill 0 0 0 31 0 31 stone","set 4 1 4 stone","set 5 1 4 stone"]
        }),
        60.,
    );
    act(
        &mut app,
        "set",
        json!({"x":16,"y":1,"z":16,"material":"water"}),
    );
    for _ in 0..24 {
        app.update();
    }
    for (x, id) in [(16, 20), (17, 21), (18, 22)] {
        assert_eq!(
            query(&app, "get", json!({"x":x,"y":1,"z":16}))["material"],
            id
        );
    }
    let water = json!({"from":[16,1,16],"to":[16,1,16],"before":20,"after":2});
    assert_eq!(query(&app, "material_probe", water)["status"], "rejected");
    let carve = |x, x0, x1| json!({"x":x,"y":1,"z":4,"x0":x0,"y0":1,"z0":3,"x1":x1,"y1":5,"z1":5});
    act(&mut app, "carve", carve(4, 1, 7));
    act(&mut app, "carve", carve(5, 0, 7));
    act(
        &mut app,
        "pour",
        json!({"x":4,"y":1,"z":4,"sx":2,"sy":1,"sz":3,"fluid":"water","amount":28}),
    );
    let pockets = |app: &App| {
        [4, 5].map(|x| {
            query(app, "contents", json!({"x":x,"y":1,"z":4}))["pockets"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p["water"].as_u64().unwrap())
                .sum::<u64>()
        })
    };
    for _ in 0..40 {
        app.update();
        assert_eq!(pockets(&app), [28, 0]);
    }
    // Opening the wall joins two 7 by 2 floors. One lowest layer holds exactly 28.
    act(&mut app, "carve", carve(4, 7, 8));
    let mut settled = false;
    for _ in 0..40 {
        app.update();
        let amount = pockets(&app);
        if amount == [14, 14] {
            settled = true;
        } else {
            assert!(!settled && amount == [28, 0], "{amount:?}");
        }
    }
    assert!(settled);
    let wet = json!({"from":[4,1,4],"to":[4,1,4],"before":1,"after":2});
    assert_eq!(query(&app, "material_probe", wet)["status"], "rejected");
    assert_eq!(pockets(&app), [14, 14]);
}

#[test]
fn a_wet_field_reporter_runs_a_guarded_block_then_an_ordinary_edit() {
    use blockloom_core::{
        blocks::{Instruction, InstructionKind as K, Strand, VariableDef},
        value::{Evaluated, Op, PLUGIN_READ, Value as Slot},
    };
    blockloom_core::init();
    let (mut project, id) = bank_project(true, -0.5);
    project.living = serde_json::from_value(json!({
        "enabled":true,"saves":"asked","clock":{"tick_millis":50},
        "regions":[{"id":"yard","fields":{"valve":1,"dig":1,"heat":0,"return":0}}]
    }))
    .unwrap();
    project.living.materials = Some(FieldSpec::demo());
    for name in ["probe", "admission", "result"] {
        project.globals.push(VariableDef {
            name: name.into(),
            value: Evaluated::Text(String::new()),
        });
    }
    let read = |block: &str, args: Vec<Slot>| {
        let mut all = vec![Slot::text(ID), Slot::text(block)];
        all.extend(args);
        Slot::op(Op::from_name(PLUGIN_READ), all)
    };
    let stored = || Slot::Var {
        name: "probe".into(),
    };
    let status = || read("voxel_material_installed", vec![stored()]);
    let wet = Slot::op(
        Op::from_name(blockloom_core::verbs::OPERATOR),
        vec![
            Slot::text("living_field"),
            Slot::text("wet"),
            Slot::text("@bank"),
        ],
    );
    let program = [
        K::WhenStarted,
        K::Wait {
            duration: Slot::number(0.1),
        },
        K::WaitUntil {
            condition: Slot::op(Op::Eq, vec![wet, Slot::number(1.)]),
        },
        K::SetVariable {
            name: "probe".into(),
            value: read(
                "voxel_material_probe",
                vec![
                    Slot::text("dirt"),
                    Slot::number(-1.),
                    Slot::number(1.),
                    Slot::number(4.),
                    Slot::text("grass"),
                    Slot::text("+x"),
                ],
            ),
        },
        K::SetVariable {
            name: "admission".into(),
            value: status(),
        },
        K::If {
            condition: Slot::op(
                Op::Eq,
                vec![
                    Slot::Var {
                        name: "admission".into(),
                    },
                    Slot::text("ready"),
                ],
            ),
            body: [Instruction::new(K::PluginBlock {
                plugin: ID.into(),
                block: "voxel_material_transition".into(),
                args: vec![stored()],
            })]
            .into_iter()
            .collect(),
        },
        K::Wait {
            duration: Slot::number(0.2),
        },
        K::SetVariable {
            name: "result".into(),
            value: status(),
        },
        K::PluginBlock {
            plugin: ID.into(),
            block: "set_voxel".into(),
            args: vec![
                Slot::number(3.),
                Slot::number(1.),
                Slot::number(4.),
                Slot::text("wood"),
            ],
        },
    ];
    let strand = Strand::with_instructions(
        0,
        0,
        program
            .into_iter()
            .map(Instruction::new)
            .collect::<Vec<_>>(),
    );
    project
        .actor_mut(&id)
        .unwrap()
        .graph
        .strands
        .push(std::sync::Arc::new(strand));
    let mut app = linked_world(project);
    crate::moisture::register(&mut app);
    for _ in 0..85 {
        app.update();
    }
    assert_eq!(blocks(&app), [2, 0]);
    assert_eq!(heights(&mut app), [2., 1.]);
    for _ in 0..60 {
        app.update();
    }
    let globals = app.world().non_send::<Engine>().vm.variables().globals;
    assert_eq!(globals["admission"].as_text(), "ready", "{globals:?}");
    assert_eq!(globals["result"].as_text(), "installed", "{globals:?}");
    let receipt = globals["probe"].as_text();
    let parsed: blockloom_voxel::material::TerrainCut = serde_json::from_str(&receipt).unwrap();
    assert_eq!(serde_json::to_string(&parsed).unwrap(), receipt);
    assert_eq!(serde_json::to_value(parsed.change).unwrap(), change());
    assert_eq!(blocks(&app), [0, 3]);
    assert_eq!(heights(&mut app), [1., 2.]);
    assert_eq!(
        query(&app, "get", json!({"x":3,"y":1,"z":4}))["material"],
        5
    );
    assert_eq!(
        query(&app, "material_installed", json!({"receipt":receipt}))["value"],
        "stale"
    );
    check_walker(&app);
}

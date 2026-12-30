//! The voxel plugin through the real boundary: the C entry point in this
//! process, the world host, the sealed engine package and a test wasm build.
//!
//! The wasm tests build the crate with the toolchain running them. A missing
//! `wasm32-unknown-unknown` target skips them unless `BLOCKLOOM_REQUIRE_WASM`
//! is set, which CI does.

use blockloom_plugin_api::loadout::LoadoutBlock;
use blockloom_plugin_api::manifest::PortableEntry;
use blockloom_plugin_api::schema::{BlockKind, CommandAction, Contributions};
use blockloom_plugin_host::module::CodeModule;
use blockloom_plugin_host::native::{NativeModule, default_services};
use blockloom_plugin_host::package::{self, Package};
use blockloom_plugin_host::portable::PortableModule;
use blockloom_plugin_host::world::{Effect, Outcome, Preloaded, WorldPlugins};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

const ID: &str = "com.blockworked.voxel";
mod common;
#[path = "voxel/drive_groups.rs"]
mod drive_groups;
#[path = "voxel/inspection.rs"]
mod inspection;
use common::build_wasm;

fn package_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("package")
}

fn contributions() -> Contributions {
    let text = std::fs::read_to_string(package_dir().join("schemas/voxel.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn blocks() -> Vec<LoadoutBlock> {
    let contributions = contributions();
    contributions
        .blocks
        .iter()
        .filter(|b| matches!(b.kind, BlockKind::Statement | BlockKind::Reporter))
        .map(|b| {
            let command = contributions
                .command(b.command.as_deref().unwrap())
                .unwrap();
            let CommandAction::Module { op } = &command.action else {
                panic!("the voxel blocks run module ops");
            };
            LoadoutBlock {
                type_id: b.type_id.clone(),
                op: op.clone(),
                slots: b.slots.clone(),
                wants_actor: command.args.iter().any(|a| a.name == "actor"),
                returns: b.returns.clone(),
            }
        })
        .collect()
}

fn module() -> NativeModule {
    unsafe {
        NativeModule::from_entry(
            blockloom_voxel::blockloom_plugin_entry_v1,
            BTreeSet::new(),
            default_services("0.0.1".to_string()),
        )
    }
    .unwrap()
}

fn hosted(module: CodeModule) -> WorldPlugins {
    WorldPlugins::with_modules(vec![Preloaded {
        id: ID.to_string(),
        module,
        hooks: vec![],
        blocks: blocks(),
    }])
    .unwrap()
}

/// What a game hands the plugin when a run starts: the project's `world`
/// resource.
fn resources(payload: Value) -> impl Fn(&str) -> Value {
    move |_| {
        json!({"records": [], "resources": [{
            "type_id": "world", "schema_version": 1, "payload": payload.clone(),
        }]})
    }
}

/// The meshes a stream of outcomes leaves standing, by name.
#[derive(Default)]
struct Scene {
    meshes: BTreeMap<String, blockloom_plugin_api::mesh::MeshData>,
    said: Vec<String>,
}

impl Scene {
    fn apply(&mut self, outcomes: Vec<Outcome>) {
        for outcome in outcomes {
            match outcome {
                Outcome::Effect {
                    effect: Effect::Mesh(mesh),
                    ..
                } => {
                    self.meshes.insert(mesh.name.clone(), mesh.data);
                }
                Outcome::Effect {
                    effect: Effect::RemoveMesh { name },
                    ..
                } => {
                    self.meshes.remove(&name);
                }
                Outcome::Effect {
                    effect: Effect::Say { text },
                    ..
                } => self.said.push(text),
                Outcome::Log { .. } => {}
                Outcome::Effect {
                    effect: Effect::CullCells(_),
                    ..
                } => {}
                Outcome::Effect {
                    effect: Effect::Event { name, .. },
                    ..
                } if name == "voxel_regions" => {}
                other => panic!("unexpected outcome {other:?}"),
            }
        }
    }

    fn triangles(&self) -> usize {
        self.meshes.values().map(|m| m.indices.len() / 3).sum()
    }
}

fn small_flat() -> Value {
    json!({"preset": "flat", "seed": 1, "size": [32, 16, 32], "voxel_size": 0.5, "origin": [10, 0, -4]})
}

#[test]
fn the_package_schema_is_valid_and_its_blocks_resolve() {
    let contributions = contributions();
    contributions.check_definition().unwrap();
    assert_eq!(contributions.resources.len(), 1);
    assert_eq!(contributions.tools.len(), 4);
    assert_eq!(blocks().len(), 81);
    // Every statement and reporter has the op it names.
    let ops: BTreeSet<_> = blocks().into_iter().map(|b| b.op).collect();
    for op in [
        "set",
        "fill",
        "sphere",
        "generate",
        "get",
        "height",
        "cast",
        "surface_pick",
        "material_probe",
        "material_transition",
        "material_installed",
        "material_present",
        "display_surface_pick",
        "surface_info",
        "surface_edit",
        "member_edit",
        "assembly_id",
        "assembly_joint_id",
        "assembly_joint_state",
        "edit_batch",
        "capture_stamp",
        "preview_stamp",
        "stamp_info",
        "show_stamp",
        "place_stamp",
        "edit_history",
        "last_edit",
        "edit_info",
        "regions",
        "break",
        "place",
        "render",
        "ranges",
        "stream_stat",
        "distant",
        "add_items",
        "take_items",
        "item_count",
        "inspect_block_entity",
        "set_block_data",
        "block_data",
        "last_broken_entity",
        "daylight",
        "assemble",
        "tank_lift",
        "tank_transfer",
        "tank_read",
        "assembly_trip",
        "assembly_motion",
        "assembly_place",
        "assembly_set",
        "assembly_cast",
        "dock",
        "assembly_split",
        "assembly_authority",
        "assembly_socket",
        "assembly_join",
        "assembly_joint_motor",
        "assembly_joint_remove",
        "assembly_seat",
        "assembly_seat_remove",
        "assembly_mount",
        "assembly_pilot_input",
        "assembly_dismount",
        "pilot_status",
        "pilot_blocked",
    ] {
        assert!(ops.contains(op), "{op}");
    }
}

#[test]
fn material_tank_block_requires_native_mass_support_before_taking_voxels() {
    let mut world = hosted(CodeModule::Native(module()));
    world.start(&resources(small_flat()));
    let before = world.query(ID, "world.save", &json!({})).unwrap();
    let result = world.run_block(
        ID,
        "assemble_voxel_tank",
        &[
            json!(2),
            json!(4),
            json!(2),
            json!(5),
            json!(4),
            json!(3),
            json!("stock"),
            json!(3),
            json!(0),
            json!(1),
            json!(2000),
            json!(1),
        ],
        "me",
    );
    assert!(
        result.iter().any(|outcome| matches!(outcome,
            Outcome::Log { text: message, .. } | Outcome::Error { message, .. }
                if message.contains("Tank physics is unavailable"))),
        "{result:?}"
    );
    assert_eq!(world.query(ID, "world.save", &json!({})).unwrap(), before);
}

#[test]
fn a_run_draws_the_world_and_edits_redraw_only_what_they_touch() {
    let mut world = hosted(CodeModule::Native(module()));
    let mut scene = Scene::default();
    scene.apply(world.start(&resources(small_flat())));
    // A flat 32x16x32 world is one section with four mesh tiles, the
    // ground in each, and a few triangles apiece.
    assert_eq!(scene.meshes.len(), 4, "{:?}", scene.meshes.keys());
    assert!(scene.said[0].contains("32x16x32"), "{:?}", scene.said);
    let ground = scene.triangles();
    assert!(ground < 100, "{ground} triangles for a flat floor");
    let first = &scene.meshes["chunk/0/0/0"];
    assert_eq!(first.origin, [10.0, 0.0, -4.0]);
    assert!(first.collider);
    // A mesh tile is 16 cells of half a unit: positions stay within 8.
    assert!(first.positions.iter().all(|&p| (0.0..=8.0).contains(&p)));

    // A flat world of height 16 is ground up to y 4, grass on top.
    assert_eq!(
        world
            .read(ID, "ground_height", &[json!(5), json!(5)], "me")
            .unwrap(),
        json!(4)
    );
    assert_eq!(
        world
            .read(ID, "voxel_at", &[json!(5), json!(4), json!(5)], "me")
            .unwrap(),
        json!(3)
    );

    // A tower redraws only the tile it stands in (study 034).
    let before = scene.meshes.clone();
    let outcomes = world.run_block(
        ID,
        "fill_voxels",
        &[
            json!(2),
            json!(5),
            json!(2),
            json!(3),
            json!(8),
            json!(3),
            json!("wood"),
        ],
        "me",
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|o| matches!(
                o,
                Outcome::Effect {
                    effect: Effect::Mesh(_),
                    ..
                }
            ))
            .count(),
        1
    );
    let event = outcomes
        .iter()
        .find_map(|o| match o {
            Outcome::Effect {
                effect: Effect::Event { name, args, .. },
                ..
            } if name == "voxel_regions" => Some(&args[2]),
            _ => None,
        })
        .expect("the local terrain change");
    let record = world
        .read(ID, "voxel_regions", &[json!(0.0)], "me")
        .unwrap();
    let changes: Value = serde_json::from_str(record.as_str().unwrap()).unwrap();
    assert_eq!(&changes["batches"][0], event);
    let edit = &event["regions"][0];
    assert_eq!(edit["bounds"], json!([[2, 5, 2], [3, 8, 3]]));
    assert_eq!(edit["min"], json!([11., 2.5, -3.]));
    assert_eq!(edit["max"], json!([12., 4.5, -2.]));
    assert!(edit["installed"].is_null());
    scene.apply(outcomes);
    assert_eq!(scene.meshes.len(), 4);
    assert_ne!(scene.meshes["chunk/0/0/0"], before["chunk/0/0/0"]);
    assert_eq!(scene.meshes["chunk/1/0/1"], before["chunk/1/0/1"]);

    // A cell on a tile edge redraws the tiles on both sides of it.
    let outcomes = world.run_block(
        ID,
        "set_voxel",
        &[json!(15), json!(5), json!(4), json!("stone")],
        "me",
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|o| matches!(
                o,
                Outcome::Effect {
                    effect: Effect::Mesh(_),
                    ..
                }
            ))
            .count(),
        2
    );

    // Digging a hole through the floor shows in the reporters.
    let outcomes = world.run_block(
        ID,
        "voxel_sphere",
        &[json!(20), json!(4), json!(20), json!(3), json!("air")],
        "me",
    );
    scene.apply(outcomes);
    assert_eq!(
        world
            .read(ID, "voxel_at", &[json!(20), json!(4), json!(20)], "me")
            .unwrap(),
        json!(0)
    );
    assert_eq!(
        world
            .read(ID, "ground_height", &[json!(20), json!(20)], "me")
            .unwrap(),
        json!(0)
    );

    // Glowing ore is its own mesh with emission.
    scene.apply(world.run_block(
        ID,
        "set_voxel",
        &[json!(1), json!(5), json!(1), json!("glow")],
        "me",
    ));
    let glow = &scene.meshes["chunk/0/0/0/glow7"];
    assert!(glow.emission.unwrap()[0] > 1.0);
    // Taking it away again retires the mesh.
    scene.apply(world.run_block(
        ID,
        "set_voxel",
        &[json!(1), json!(5), json!(1), json!("air")],
        "me",
    ));
    assert!(!scene.meshes.contains_key("chunk/0/0/0/glow7"));

    // Generating again replaces the world.
    scene.apply(world.run_block(ID, "generate_terrain", &[json!("empty"), json!(1)], "me"));
    assert!(scene.meshes.is_empty(), "{:?}", scene.meshes.keys());
    assert_eq!(
        world
            .read(ID, "ground_height", &[json!(5), json!(5)], "me")
            .unwrap(),
        json!(-1)
    );
}

#[test]
fn captured_stamp_blocks_share_admission_and_history_in_the_game_host() {
    let mut world = hosted(CodeModule::Native(module()));
    world.start(&resources(small_flat()));
    let selection = json!({"from":[0,4,0],"to":[2,4,0],"pivot":[1,4,0]});
    let doc = world
        .read(
            ID,
            "voxel_capture_stamp",
            &[json!(selection.to_string())],
            "me",
        )
        .unwrap();
    let slots = [doc, json!(8), json!(6), json!(8), json!(1), json!("strict")];
    let preview = world.read(ID, "voxel_preview_stamp", &slots, "me").unwrap();
    let result: Value = serde_json::from_str(preview.as_str().unwrap()).unwrap();
    assert_eq!(result["status"], "ready", "{result}");
    assert_eq!(result["counts"]["place"], 3);
    let details = world
        .read(ID, "voxel_stamp_info", std::slice::from_ref(&preview), "me")
        .unwrap();
    assert_eq!(details["place"], 3);
    assert_eq!(details["writes"].as_array().unwrap().len(), 3);
    assert_eq!(details["writes"][0]["action"], "place");
    assert_eq!(details["writes"][0]["changed"], true);
    let outline = world.run_block(ID, "voxel_show_stamp", std::slice::from_ref(&preview), "me");
    assert_eq!(outline.len(), 1, "{outline:?}");
    let status = |w: &mut WorldPlugins| {
        let receipt = w.read(ID, "voxel_edit_receipt", &[], "me").unwrap();
        serde_json::from_str::<Value>(receipt.as_str().unwrap()).unwrap()["status"].clone()
    };
    let lookup = |w: &mut WorldPlugins| {
        w.read(ID, "voxel_at", &[json!(8), json!(6), json!(7)], "me")
            .unwrap()
    };
    assert_eq!(lookup(&mut world), 0);
    let actions = world.run_block(
        ID,
        "voxel_place_stamp",
        std::slice::from_ref(&preview),
        "me",
    );
    assert_eq!(status(&mut world), "accepted", "{actions:?}");
    assert_eq!(actions.iter().filter(|a| matches!(a,Outcome::Effect{effect:Effect::Event{name,..},..} if name=="voxel_edit")).count(),1);
    assert_eq!(lookup(&mut world), 3);
    world.run_block(ID, "voxel_place_stamp", &[preview], "me");
    assert_eq!(status(&mut world), "stale");
    world.run_block(ID, "voxel_history", &[json!("undo")], "me");
    assert_eq!(lookup(&mut world), 0);
}

#[test]
fn a_surface_reporter_drives_a_guarded_edit_and_one_event_per_history_step() {
    let mut world = hosted(CodeModule::Native(module()));
    world.start(&resources(small_flat()));
    let mut ray = vec![
        json!(12.2),
        json!(6),
        json!(0.2),
        json!(0),
        json!(-1),
        json!(0),
        json!(10),
    ];
    ray.extend([json!(false), json!(false)]);
    let waiting = world
        .read(ID, "voxel_display_surface", &ray[..8], "me")
        .unwrap();
    let unavailable: Value = serde_json::from_str(waiting.as_str().unwrap()).unwrap();
    assert_eq!(unavailable["status"], "not_ready");
    assert_eq!(unavailable["display"]["status"], "unavailable");
    let mut details = |v| world.read(ID, "voxel_surface_info", &[v], "me").unwrap();
    assert_eq!(details(waiting.clone())["display"], "unavailable");
    assert_eq!(details(json!("{}"))["status"], "invalid");
    let pick = world.read(ID, "voxel_surface", &ray, "me").unwrap();
    let info = world
        .read(ID, "voxel_surface_info", std::slice::from_ref(&pick), "me")
        .unwrap();
    assert_eq!(info["status"], "hit");
    assert_eq!(info["x"], 4);
    assert_eq!(info["place_y"], 5);
    assert_eq!(info["placement"], true);
    assert_eq!(
        world
            .read(ID, "voxel_edit_info", &[json!(0)], "me")
            .unwrap()["status"],
        "none"
    );
    let edit = [json!("remove"), pick, json!("stone")];
    let mut run = |name: &str, args: &[Value], status: &str| {
        let outcomes = world.run_block(ID, name, args, "me");
        let events=outcomes.iter().filter(|o|matches!(o,Outcome::Effect{effect:Effect::Event{name,..},..} if name=="voxel_edit")).count();
        let receipt = world.read(ID, "voxel_edit_receipt", &[], "me").unwrap();
        let reply: Value = serde_json::from_str(receipt.as_str().unwrap()).unwrap();
        assert_eq!(reply["status"], status, "{reply} {outcomes:?}");
        let info = world
            .read(ID, "voxel_edit_info", &[json!(0)], "me")
            .unwrap();
        assert_eq!(info["status"], status);
        assert_eq!(info["changed"], reply["changed"]);
        if status == "accepted" {
            assert_eq!(info["edit"], reply["edit"].to_string());
        } else {
            assert_eq!(info["reason"], reply["reason"]);
        }
        assert_eq!(events, usize::from(status == "accepted"), "{outcomes:?}");
        assert!(reply.get("effects").is_none() && reply.get("changes").is_none());
        reply
    };
    run(
        "voxel_surface_edit",
        &[json!("remove"), waiting, json!("stone")],
        "not_ready",
    );
    let first = run("voxel_surface_edit", &edit, "accepted");
    assert_eq!(first["bounds"], json!([[4, 4, 8], [4, 4, 8]]));
    run("voxel_surface_edit", &edit, "stale");
    assert_eq!(
        run("voxel_history", &[json!("undo")], "accepted")["redo"],
        first["edit"]
    );
    run("voxel_history", &[json!("redo")], "accepted");
    let ops = json!([{"op":"place","cell":[4,4,8],"material":"wood"}]);
    run("voxel_stroke", &[json!(ops.to_string())], "accepted");
    run("voxel_stroke", &[json!(ops.to_string())], "occupied");
    world.run_block(ID, "voxel_history", &[json!("undo")], "other");
    let mut result = |actor, back| world.read(ID, "voxel_edit_info", &[back], actor).unwrap();
    assert_eq!(result("other", json!(0))["status"], "accepted");
    assert_eq!(result("other", json!(1))["status"], "none");
    assert_eq!(result("me", json!(0.0))["status"], "occupied");
    assert_eq!(result("me", json!(1.0))["status"], "accepted");
    assert_eq!(result("me", json!(4))["status"], "stale");
    assert_eq!(result("me", json!(5))["edit"], first["edit"].to_string());
    for back in [json!(0.1), json!(-1), json!(true), json!("0"), json!(7)] {
        assert_eq!(result("me", back)["status"], "none");
    }
    for _ in 0..32 {
        world.run_block(ID, "voxel_history", &[json!("undo")], "other");
    }
    assert_eq!(
        world
            .read(ID, "voxel_edit_info", &[json!(0)], "me")
            .unwrap()["status"],
        "none"
    );
}

#[test]
fn rays_measure_break_and_build_in_world_units() {
    let mut world = hosted(CodeModule::Native(module()));
    let mut scene = Scene::default();
    scene.apply(world.start(&resources(small_flat())));
    // Cells are half a unit from (10, 0, -4); the floor's top is y 2.5.
    let ray = |reach: f64| {
        [
            json!(12.2),
            json!(6),
            json!(0.2),
            json!(0),
            json!(-1),
            json!(0),
            json!(reach),
        ]
    };
    let distance = world
        .read(ID, "voxel_distance", &ray(10.0), "me")
        .unwrap()
        .as_f64()
        .unwrap();
    assert!((distance - 3.5).abs() < 0.01, "{distance}");
    let mut surface = ray(10.).to_vec();
    surface.extend([json!(false), json!(false)]);
    let answer = world.read(ID, "voxel_surface", &surface, "me").unwrap();
    let hit: Value = serde_json::from_str(answer.as_str().unwrap()).unwrap();
    assert_eq!(hit["cell"], json!([4, 4, 8]));
    assert_eq!(hit["placement_cell"], json!([4, 5, 8]));
    let short = world.read(ID, "voxel_distance", &ray(2.0), "me").unwrap();
    assert_eq!(short.as_f64().unwrap(), -1.0);

    // Breaking opens the cell the ray hit: x (12.2-10)/0.5 = 4, z 8.
    scene.apply(world.run_block(ID, "break_voxel", &ray(10.0), "me"));
    let at = |world: &mut WorldPlugins, y: i64| {
        world
            .read(ID, "voxel_at", &[json!(4), json!(y), json!(8)], "me")
            .unwrap()
    };
    assert_eq!(at(&mut world, 4), json!(0));
    assert_eq!(at(&mut world, 3), json!(2));
    // Building puts a cube on the cell now in front of the ray.
    let mut place = ray(10.0).to_vec();
    place.push(json!("wood"));
    scene.apply(world.run_block(ID, "place_voxel", &place, "me"));
    assert_eq!(at(&mut world, 4), json!(5));
    assert_eq!(at(&mut world, 3), json!(2));
    // A ray that meets nothing changes nothing.
    place[0] = json!(500);
    assert!(world.run_block(ID, "place_voxel", &place, "me").is_empty());
}

#[test]
fn saved_edits_are_laid_over_the_terrain_in_order() {
    let mut payload = small_flat();
    payload["edits"] = json!([
        "fill 0 0 0 3 3 3 wood",
        "set 1 1 1 air",
        "sphere 20 8 20 2 stone",
        "set 99 99 99 stone",
        "bounce 1 2 3",
        "fill 0 0 0 1 1 1 nonsense"
    ]);
    let mut world = hosted(CodeModule::Native(module()));
    let mut outcomes = world.start(&resources(payload));
    // Bad lines are reported by number and the good ones still apply; an edit
    // past the world's edge is just clipped.
    let errors: Vec<String> = outcomes
        .iter()
        .filter_map(|o| match o {
            Outcome::Effect {
                effect: Effect::Error { message },
                ..
            } => Some(message.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].contains("edit 5"), "{errors:?}");
    assert!(errors[1].contains("edit 6"), "{errors:?}");
    outcomes.retain(|o| {
        !matches!(
            o,
            Outcome::Effect {
                effect: Effect::Error { .. },
                ..
            }
        )
    });
    let mut scene = Scene::default();
    scene.apply(outcomes);
    let at = |world: &mut WorldPlugins, c: [i64; 3]| {
        world
            .read(
                ID,
                "voxel_at",
                &[json!(c[0]), json!(c[1]), json!(c[2])],
                "me",
            )
            .unwrap()
    };
    assert_eq!(at(&mut world, [0, 0, 0]), json!(5), "wood");
    assert_eq!(at(&mut world, [1, 1, 1]), json!(0), "a later edit wins");
    assert_eq!(at(&mut world, [20, 8, 20]), json!(1), "stone");
    // The fill that named an unknown material changed nothing.
    assert_eq!(at(&mut world, [3, 3, 3]), json!(5));
}

#[test]
fn a_cell_can_be_a_slab_and_a_saved_shape_line_does_the_same() {
    let mut world = hosted(CodeModule::Native(module()));
    let mut scene = Scene::default();
    scene.apply(world.start(&resources(small_flat())));
    let flat = scene.triangles();
    // The floor's top cell (y 4) becomes a slab: a dip in the surface.
    let at = [json!(4), json!(4), json!(8)];
    let mut args = at.to_vec();
    args.push(json!("slab"));
    scene.apply(world.run_block(ID, "shape_voxel", &args, "me"));
    assert!(scene.triangles() > flat, "{} vs {flat}", scene.triangles());
    assert_eq!(world.read(ID, "voxel_at", &at, "me").unwrap(), json!(3));
    // Back to a cube, and it merges flat again.
    args[3] = json!("cube");
    scene.apply(world.run_block(ID, "shape_voxel", &args, "me"));
    assert_eq!(scene.triangles(), flat);
    // Air has no shape, so shaping it does nothing.
    args[1] = json!(9);
    args[3] = json!("post");
    assert!(world.run_block(ID, "shape_voxel", &args, "me").is_empty());

    // The saved edit line gives the same dip when a world starts.
    let mut payload = small_flat();
    payload["edits"] = json!(["shape 4 4 8 top slab"]);
    let mut again = hosted(CodeModule::Native(module()));
    let mut saved = Scene::default();
    saved.apply(again.start(&resources(payload)));
    assert!(saved.triangles() > flat);
}

#[test]
fn a_scene_tool_casts_a_ray_and_its_command_saves_an_edit() {
    let contributions = contributions();
    let mut world = hosted(CodeModule::Native(module()));
    let mut scene = Scene::default();
    scene.apply(world.start(&resources(small_flat())));
    // Straight down onto the floor's top cell (4, 4, 8).
    let ray = json!({"x": 12.25, "y": 6.0, "z": 0.25, "dx": 0, "dy": -1, "dz": 0, "reach": 200});
    let tool = contributions
        .tools
        .iter()
        .find(|tool| tool.name == "paint")
        .unwrap();
    let hit = world.query(ID, &tool.cast, &ray).unwrap();
    assert_eq!(hit["cell"], json!([4, 4, 8]));
    assert_eq!(hit["before"], json!([4, 5, 8]));
    // A ray into the sky is a miss, and an op the module lacks an error.
    let sky = json!({"x": 12.25, "y": 6.0, "z": 0.25, "dx": 0, "dy": 1, "dz": 0, "reach": 20});
    assert_eq!(world.query(ID, "cast", &sky).unwrap()["hit"], json!(false));
    assert!(world.query(ID, "nonsense", &ray).is_err());

    let line = |tool: &str, options: Value| {
        let tool = contributions.tools.iter().find(|t| t.name == tool).unwrap();
        let args = tool.resolve_args(&hit, &options).unwrap();
        let command = contributions.command(&tool.command).unwrap();
        let CommandAction::SetResourceField {
            template: Some(template),
            ..
        } = &command.action
        else {
            panic!("a brush appends a templated edit line");
        };
        blockloom_plugin_api::schema::fill_template(template, &args).unwrap()
    };
    assert_eq!(line("paint", json!({})), "set 4 5 8 stone");
    assert_eq!(line("paint", json!({"material": "wood"})), "set 4 5 8 wood");
    assert_eq!(line("erase", json!({})), "set 4 4 8 air");
    assert_eq!(line("ball", json!({"radius": 2})), "sphere 4 5 8 2 stone");
    assert_eq!(
        line("shape", json!({"shape": "stair north"})),
        "shape 4 4 8 stair north"
    );

    // The saved lines make the same world a run would.
    let mut payload = small_flat();
    payload["edits"] = json!([
        line("paint", json!({"material": "wood"})),
        line("erase", json!({}))
    ]);
    let mut again = hosted(CodeModule::Native(module()));
    again.start(&resources(payload));
    let mut at = |cell: [i64; 3]| {
        again
            .read(ID, "voxel_at", &cell.map(|c| json!(c)), "me")
            .unwrap()
    };
    assert_eq!(at([4, 5, 8]), json!(5), "wood");
    assert_eq!(at([4, 4, 8]), json!(0), "erased");
}

#[test]
fn bad_settings_and_edits_are_refused_with_a_reason() {
    let mut world = hosted(CodeModule::Native(module()));
    // The reason is logged; the call itself reports that it failed.
    let outcomes = world.start(&resources(json!({"size": [4096, 64, 4096]})));
    let text = format!("{outcomes:?}");
    assert!(
        text.contains("1 to 1024") && text.contains("world.start"),
        "{text}"
    );

    let mut world = hosted(CodeModule::Native(module()));
    // Nothing is built until the game starts.
    let early = world.run_block(
        ID,
        "set_voxel",
        &[json!(0), json!(0), json!(0), json!("stone")],
        "me",
    );
    assert!(
        format!("{early:?}").contains("press Play first"),
        "{early:?}"
    );
    world.start(&resources(small_flat()));
    let unknown = world.run_block(
        ID,
        "set_voxel",
        &[json!(0), json!(0), json!(0), json!("lava")],
        "me",
    );
    let text = format!("{unknown:?}");
    assert!(text.contains("no material called lava"), "{text}");
    let preset = world.run_block(ID, "generate_terrain", &[json!("moon"), json!(1)], "me");
    assert!(format!("{preset:?}").contains("island"), "{preset:?}");
}

#[test]
fn a_default_world_is_what_an_absent_resource_means() {
    let mut world = hosted(CodeModule::Native(module()));
    let mut scene = Scene::default();
    scene.apply(world.start(&|_| json!({"records": [], "resources": []})));
    assert!(scene.said[0].contains("64x32x64"), "{:?}", scene.said);
    // 4 x 2 x 4 chunks, the island's air above and below left out.
    assert!(!scene.meshes.is_empty() && scene.meshes.len() <= 32);
    let again = {
        let mut other = hosted(CodeModule::Native(module()));
        let mut scene = Scene::default();
        scene.apply(other.start(&|_| json!({"records": [], "resources": []})));
        scene
    };
    // The same seed, the same meshes.
    assert_eq!(scene.meshes, again.meshes);
}

/// A Voxel world anchor hangs the world off its actor: every chunk moves by
/// where the actor starts.
#[test]
fn a_world_anchor_moves_the_world_to_its_actor() {
    let start = |records: Value| {
        let mut world = hosted(CodeModule::Native(module()));
        let mut scene = Scene::default();
        scene.apply(world.start(&|_| {
            json!({"records": records.clone(), "resources": [{
                "type_id": "world", "schema_version": 1, "payload": small_flat(),
            }]})
        }));
        scene
    };
    let plain = start(json!([]));
    let anchored = start(json!([{
        "type_id": "voxel_world", "actor": "a", "position": [100.0, 2.0, 0.0], "payload": {},
    }]));
    assert!(!plain.meshes.is_empty());
    assert_eq!(plain.meshes.len(), anchored.meshes.len());
    for (name, mesh) in &plain.meshes {
        let moved = &anchored.meshes[name];
        assert_eq!(moved.positions, mesh.positions, "{name}");
        let shift: Vec<f32> = moved
            .origin
            .iter()
            .zip(mesh.origin)
            .map(|(a, b)| a - b)
            .collect();
        assert_eq!(shift, vec![100.0, 2.0, 0.0], "{name}");
    }
}

fn portable(path: &Path, entry: &PortableEntry) -> PortableModule {
    PortableModule::load(
        &std::fs::read(path).unwrap(),
        entry,
        BTreeSet::new(),
        default_services("0.0.1".to_string()),
    )
    .unwrap()
}

/// The sealed package is engine-tier: its crate ships as source for the
/// project runtime, and there is no portable module any more.
#[test]
fn the_sealed_package_is_an_engine_plugin() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join(ID);
    package::copy_dir(&package_dir(), &root).unwrap();
    package::seal(&root).unwrap();
    let package = Package::load(&root).unwrap();
    assert_eq!(package.manifest.id, ID);
    assert_eq!(
        package.contributions.blocks.len(),
        contributions().blocks.len()
    );
    assert!(
        package
            .contributions
            .blocks
            .iter()
            .any(|b| b.type_id == "voxel_surface")
    );
    assert!(package.manifest.runtime.portable.is_none());
    let adapter = package.manifest.runtime.adapter.clone().unwrap();
    assert!(root.join(&adapter.crate_dir).join("Cargo.toml").is_file());
}

#[test]
fn stamps_match_through_native_and_portable_calls() {
    let Some(wasm) = build_wasm() else {
        return;
    };
    let entry = PortableEntry {
        module: "portable/voxel.wasm".into(),
        memory_limit_mib: 256,
        call_limit_ms: 10000,
    };
    let mut portable = portable(&wasm, &entry);
    let native = module();
    let mut both = |op: &str, args: Value| {
        let answer = native.call_json(op, &args).unwrap();
        assert_eq!(portable.call_json(op, &args).unwrap(), answer, "{op}");
        answer
    };
    both(
        "world.start",
        json!({"resources":[{"type_id":"world","payload":{
            "preset":"empty","size":[64,16,16],"min_cell":[-32,0,0],"solid":true,
            "edits":["set -1 2 4 stone","set 1 2 4 wood","shape -1 2 4 stair north"]
        }}]}),
    );
    let doc = both(
        "capture_stamp",
        json!({"selection":{"from":[-1,2,4],"to":[1,2,4],"pivot":[0,2,4],"clear":[[0,2,4]]}}),
    );
    assert_eq!(doc["status"], "captured", "{doc}");
    let ready = both(
        "preview_stamp",
        json!({"stamp":doc["value"],"x":0,"y":1,"z":7,"turns":2}),
    );
    assert_eq!(ready["status"], "ready", "{ready}");
    let apply = json!({"preview":ready["value"]});
    let details = both("stamp_info", apply.clone());
    assert_eq!(details["value"]["clear"], 1);
    let outline = both("show_stamp", apply.clone());
    assert_eq!(outline["effects"][0]["name"], "tools/stamp");
    assert_eq!(outline["effects"][0]["collider"], false);
    assert_eq!(both("place_stamp", apply.clone())["status"], "accepted");
    assert_eq!(
        both("get", json!({"x":1,"y":1,"z":7}))["shape"],
        "stair south"
    );
    assert_eq!(both("place_stamp", apply)["status"], "stale");
    assert_eq!(
        both("edit_history", json!({"direction":"undo"}))["status"],
        "accepted"
    );
}

#[test]
fn local_bridge_reports_match_native_and_portable_execution() {
    let Some(wasm) = build_wasm() else {
        return;
    };
    let entry = PortableEntry {
        module: "portable/voxel.wasm".into(),
        memory_limit_mib: 256,
        call_limit_ms: 10000,
    };
    let mut portable = portable(&wasm, &entry);
    let native = module();
    let start = json!({"resources":[{"type_id":"world","payload":{
        "preset":"empty","size":[64,16,16],"min_cell":[-32,0,0],"solid":true,
        "edits":["fill -8 0 4 6 0 4 wood"]
    }}]});
    let step = json!({"actor":"walker","x":-0.5,"y":1.5,"z":4.5,"tx":5.5,"ty":1.5,"tz":4.5});
    let mut after = 0;
    let mut cut = false;
    for (op, args) in [
        ("world.start", start),
        ("walk_step", step.clone()),
        (
            "edit_batch",
            json!({"ops":[{"op":"remove","cell":[0,0,4]}]}),
        ),
        ("walk_step", step.clone()),
        ("regions", json!({"after":0})),
        ("edit_history", json!({"direction":"undo"})),
        ("regions", json!({"after":1})),
        ("walk_step", step),
    ] {
        let result = native.call_json(op, &args).unwrap();
        assert_eq!(result, portable.call_json(op, &args).unwrap(), "{op}");
        if op == "regions" {
            after += 1;
            assert_eq!(result["sequence"], after);
            let batches = result["batches"].as_array().unwrap();
            assert_eq!(batches.len(), 1);
            assert_eq!(
                batches[0]["regions"][0]["bounds"],
                json!([[0, 0, 4], [0, 0, 4]])
            );
            assert!(batches[0]["regions"][0]["installed"].is_null());
        } else if op == "edit_batch" || op == "edit_history" {
            assert_eq!(result["status"], "accepted");
            cut = op == "edit_batch";
        } else if op == "walk_step" {
            assert_eq!(result["blocked"], cut);
            assert_eq!(result["route"], !cut);
            if cut {
                assert_eq!(result["reason"], "unreachable");
            } else {
                assert_eq!(result["cell"], json!([0, 1, 4]));
            }
        }
    }
}

#[test]
fn smooth_worlds_match_native_and_portable_execution() {
    let Some(wasm) = build_wasm() else {
        return;
    };
    let entry = PortableEntry {
        module: "portable/voxel.wasm".into(),
        memory_limit_mib: 256,
        call_limit_ms: 10000,
    };
    let mut portable = portable(&wasm, &entry);
    let native = module();
    let start = json!({"resources": [{"type_id":"world","payload": {
        "surface":"smooth","preset":"island"
    }}]});
    let began = std::time::Instant::now();
    let expected = native.call_json("world.start", &start).unwrap();
    println!(
        "smooth payload {} bytes, {} vertices",
        serde_json::to_vec(&expected).unwrap().len(),
        expected["effects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["positions"].as_str().map_or(0, |p| p.len() * 3 / 4 / 12))
            .sum::<usize>()
    );
    let actual = portable.call_json("world.start", &start).unwrap();
    println!(
        "default smooth native and wasm worlds took {:?}",
        began.elapsed()
    );
    assert_eq!(expected, actual);
    for (op, args) in [
        (
            "sphere",
            json!({"x":16,"y":8,"z":16,"radius":3.2,"material":"air"}),
        ),
        ("shape", json!({"x":8,"y":1,"z":8,"shape":"ramp north"})),
        (
            "cast",
            json!({"x":16.5,"y":30,"z":16.5,"dx":0,"dy":-1,"dz":0,"reach":100}),
        ),
        (
            "lod_select",
            json!({"position":[16,16,-50],"forward":[0,0,1],"up":[0,1,0],
            "viewport_width":1280,"viewport_height":720,"fov_y":60,"render_distance":256,
            "split_pixels":160,"merge_pixels":120}),
        ),
        ("lod_sample", json!({"level":4,"x":1,"y":0,"z":1})),
        ("set", json!({"x":31,"y":1,"z":31,"material":"glow"})),
        (
            "lod_select",
            json!({"position":[16,16,-50],"forward":[0,0,1],"up":[0,1,0],
            "viewport_width":1280,"viewport_height":720,"fov_y":60,"render_distance":256,
            "split_pixels":160,"merge_pixels":120}),
        ),
        ("lod_sample", json!({"level":4,"x":1,"y":0,"z":1})),
        ("lod_sample", json!({"level":1,"x":15,"y":0,"z":15})),
        ("lod_mesh", json!({"level":1,"x":1,"y":0,"z":1})),
        ("count", json!({})),
        ("generate", json!({"preset":"empty","seed":3})),
        (
            "lod_select",
            json!({"position":[16,16,-50],"forward":[0,0,1],"up":[0,1,0],
            "viewport_width":1280,"viewport_height":720,"fov_y":60,"render_distance":256,
            "split_pixels":160,"merge_pixels":120}),
        ),
        ("lod_sample", json!({"level":4,"x":1,"y":0,"z":1})),
        ("lod_mesh", json!({"level":4,"x":0,"y":0,"z":0})),
        ("set", json!({"x":31,"y":1,"z":31,"material":"glow"})),
        ("shape", json!({"x":31,"y":1,"z":31,"shape":"post"})),
        ("lod_mesh", json!({"level":4,"x":0,"y":0,"z":0})),
        ("lod_mesh", json!({"level":4,"x":0,"y":0,"z":0})),
        ("set", json!({"x":31,"y":1,"z":31,"material":"air"})),
        ("lod_mesh", json!({"level":4,"x":0,"y":0,"z":0})),
        ("lod_mesh", json!({"level":4,"x":0,"y":0,"z":0})),
        ("count", json!({})),
    ] {
        assert_eq!(
            native.call_json(op, &args).unwrap(),
            portable.call_json(op, &args).unwrap(),
            "{op}"
        );
    }
}

#[test]
fn visual_lod_publication_matches_native_and_portable_execution() {
    let wasm = build_wasm();
    let Some(wasm) = wasm else {
        return;
    };
    let native = module();
    let entry = PortableEntry {
        module: "portable/voxel.wasm".into(),
        memory_limit_mib: 256,
        call_limit_ms: 10000,
    };
    let mut portable = portable(&wasm, &entry);
    let start = json!({"resources":[{"type_id":"world","payload":{"size":[32,16,16],"preset":"flat","surface":"smooth","visual_lod":true}}]});
    assert_eq!(
        native.call_json("world.start", &start).unwrap(),
        portable.call_json("world.start", &start).unwrap()
    );
    let mut saw_requests = false;
    for z in [-200, -5] {
        let mut frame = json!({"view":{"position":[16,8,z],"forward":[0,0,1],"up":[0,1,0],"viewport_width":800,"viewport_height":800,"fov_y":90}});
        let mut ready = false;
        for _ in 0..150 {
            let response = native.call_json("hook.stream", &frame).unwrap();
            assert_eq!(response, portable.call_json("hook.stream", &frame).unwrap());
            for effect in response["effects"].as_array().unwrap() {
                if effect["effect"] == "lod_tiles" {
                    let set: blockloom_plugin_api::lod::TileSet =
                        serde_json::from_value(effect.clone()).unwrap();
                    set.check().unwrap();
                    saw_requests |= !set.tiles.is_empty();
                    let visible: Vec<_> = set
                        .tiles
                        .last()
                        .map(|tile| tile.id.clone())
                        .into_iter()
                        .collect();
                    frame["lod_feedback"] = json!([blockloom_plugin_api::lod::Feedback {
                        name: set.name,
                        generation: set.generation,
                        revision: set.revision,
                        visible
                    }]);
                }
            }
            let count = native.call_json("count", &json!({})).unwrap();
            assert_eq!(count, portable.call_json("count", &json!({})).unwrap());
            if count["visual_lod_active"] == true && count["visual_lod_pending"] == 0 {
                ready = true;
                break;
            }
        }
        assert!(ready);
    }
    assert!(saw_requests);
    let edit = json!({"x":4,"y":4,"z":4,"material":"glow"});
    assert_eq!(
        native.call_json("set", &edit).unwrap(),
        portable.call_json("set", &edit).unwrap()
    );
    let frame = json!({"view":{"position":[16,8,-5],"forward":[0,0,1],"up":[0,1,0],"viewport_width":800,"viewport_height":800,"fov_y":90}});
    let mut ready = false;
    for _ in 0..150 {
        let response = native.call_json("hook.stream", &frame).unwrap();
        assert_eq!(response, portable.call_json("hook.stream", &frame).unwrap());
        let count = native.call_json("count", &json!({})).unwrap();
        assert_eq!(count, portable.call_json("count", &json!({})).unwrap());
        if count["visual_lod_pending"] == 0
            && count["visual_lod_revision"] == count["voxel_revision"]
        {
            ready = true;
            break;
        }
    }
    assert!(ready);
    for (op, args) in [("hook.stream", json!({})), ("world.stop", json!({}))] {
        assert_eq!(
            native.call_json(op, &args).unwrap(),
            portable.call_json(op, &args).unwrap()
        );
    }
}

#[test]
fn mixed_resolution_seams_and_edits_match_native_and_portable_execution() {
    let Some(wasm) = build_wasm() else { return };
    let native = module();
    let entry = PortableEntry {
        module: "portable/voxel.wasm".into(),
        memory_limit_mib: 256,
        call_limit_ms: 10000,
    };
    let mut portable = portable(&wasm, &entry);
    for surface in ["cubes", "smooth"] {
        let start = json!({"resources":[{"type_id":"world","payload":{"size":[64,16,16],"preset":"flat","surface":surface,"visual_lod":true,"lod_split_pixels":450,"lod_merge_pixels":350}}]});
        assert_eq!(
            native.call_json("world.start", &start).unwrap(),
            portable.call_json("world.start", &start).unwrap()
        );
        let view = json!({"position":[0,8,-5],"forward":[1,0,1],"up":[0,1,0],"viewport_width":800,"viewport_height":800,"fov_y":90});
        let mut inspect = view.clone();
        inspect["render_distance"] = json!(256);
        inspect["split_pixels"] = json!(450);
        inspect["merge_pixels"] = json!(350);
        let selection = native.call_json("lod_select", &inspect).unwrap();
        assert_eq!(
            selection,
            portable.call_json("lod_select", &inspect).unwrap()
        );
        let levels: std::collections::BTreeSet<_> = selection["selection"]["leaves"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["level"].as_u64().unwrap())
            .collect();
        assert!(levels.len() > 1, "fixture needs a mixed cut: {selection}");
        let frame = json!({"view":view});
        for edited in [false, true] {
            if edited {
                let args = json!({"x":32,"y":4,"z":4,"material":"glow"});
                assert_eq!(
                    native.call_json("set", &args).unwrap(),
                    portable.call_json("set", &args).unwrap()
                );
            }
            let mut ready = false;
            for _ in 0..400 {
                let response = native.call_json("hook.stream", &frame).unwrap();
                assert_eq!(response, portable.call_json("hook.stream", &frame).unwrap());
                assert!(
                    !response["effects"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|e| e["effect"] == "error"),
                    "{response}"
                );
                let count = native.call_json("count", &json!({})).unwrap();
                assert_eq!(count, portable.call_json("count", &json!({})).unwrap());
                if count["visual_lod_active"] == true
                    && count["visual_lod_pending"] == 0
                    && count["visual_lod_revision"] == count["voxel_revision"]
                {
                    ready = true;
                    break;
                }
            }
            assert!(ready);
        }
        assert_eq!(
            native.call_json("world.stop", &json!({})).unwrap(),
            portable.call_json("world.stop", &json!({})).unwrap()
        );
    }
}

/// Water placed in a run flows on the tick hook, and a chest broken by an
/// edit raises `entity_broken` with what it held.
#[test]
fn the_tick_hook_flows_water_and_a_broken_chest_says_what_it_held() {
    let native = module();
    let start = json!({"resources":[{"type_id":"world","payload":{"size":[32,16,32],"preset":"flat",
        "blocks":[r##"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":1}}"##,
            r##"{"name":"chest","id":40,"entity":{"kind":"chest","slots":9}}"##]}}]});
    native.call_json("world.start", &start).unwrap();
    let top = native.call_json("height", &json!({"x":5,"z":5})).unwrap()["value"]
        .as_i64()
        .unwrap() as i32;
    let y = top + 1;
    native
        .call_json("set", &json!({"x":5,"y":y,"z":5,"material":"water"}))
        .unwrap();
    let mut flowed = false;
    for tick in 0..20 {
        let answer = native
            .call_json("hook.tick", &json!({"tick":tick}))
            .unwrap();
        flowed |= answer["effects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["effect"] == "mesh");
    }
    assert!(flowed);
    let side = native
        .call_json("get", &json!({"x":7,"y":y,"z":5}))
        .unwrap();
    assert_eq!(side["material"], 22, "two cells out is level 2");
    native
        .call_json("set", &json!({"x":9,"y":y,"z":20,"material":"chest"}))
        .unwrap();
    let cell = json!({"x":9,"y":y,"z":20});
    let mut args = cell.clone();
    args["item"] = json!("apple");
    args["count"] = json!(3);
    assert_eq!(native.call_json("add_items", &args).unwrap()["value"], 0);
    assert_eq!(native.call_json("item_count", &args).unwrap()["value"], 3);
    let broken = native
        .call_json("set", &json!({"x":9,"y":y,"z":20,"material":"air"}))
        .unwrap();
    let event = broken["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["effect"] == "event")
        .unwrap()
        .clone();
    assert_eq!(event["name"], "entity_broken");
    assert_eq!(event["args"], json!(["chest", 9, y, 20, "apple x3"]));
    assert!(
        native.call_json("add_items", &args).is_err(),
        "air holds nothing"
    );
}

/// Drawing, picking and swimming agree on where a pool's surface is: the
/// mesh's top, a water ray, a point query and a wading box all put the
/// level 3 cell's surface five ninths up its cell.
#[test]
fn water_is_drawn_picked_and_waded_at_one_surface() {
    let native = module();
    let start = json!({"resources":[{"type_id":"world","payload":{"size":[32,16,32],"preset":"flat",
        "voxel_size":0.5,"origin":[10,0,-4],
        "blocks":[r##"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":1}}"##]}}]});
    native.call_json("world.start", &start).unwrap();
    let top = native.call_json("height", &json!({"x":5,"z":5})).unwrap()["value"]
        .as_i64()
        .unwrap() as i32;
    let y = top + 1;
    let placed = native
        .call_json("set", &json!({"x":5,"y":y,"z":5,"material":23}))
        .unwrap();
    let voxel = 0.5;
    let world = |cell: f64| cell * voxel;
    let surface = world(f64::from(y) + 5.0 / 9.0);
    let close = |a: &Value, b: f64| (a.as_f64().unwrap() - b).abs() < 1e-3;

    // The mesh: the water's highest upward face is its surface.
    let mut highest = f64::MIN;
    for effect in placed["effects"].as_array().unwrap() {
        if effect["effect"] != "mesh" || !effect["name"].as_str().unwrap().contains("glow23") {
            continue;
        }
        let mesh: blockloom_plugin_api::mesh::MeshData =
            serde_json::from_value(effect.clone()).unwrap();
        for v in 0..mesh.positions.len() / 3 {
            if mesh.normals[v * 3 + 1] == 1.0 {
                highest = highest.max(f64::from(mesh.positions[v * 3 + 1]));
            }
        }
    }
    assert!((highest - surface).abs() < 1e-3, "{highest} {surface}");

    let (x, z) = (10.0 + world(5.5), -4.0 + world(5.5));
    // A point just under the surface is in water, one just over it is not.
    let under = native
        .call_json("water_at", &json!({"x":x,"y":surface - 0.01,"z":z}))
        .unwrap();
    assert_eq!(under["water"], true);
    assert_eq!(under["level"], 3);
    assert!(close(&under["surface"], surface));
    let over = native
        .call_json("water_at", &json!({"x":x,"y":surface + 0.01,"z":z}))
        .unwrap();
    assert_eq!(over["water"], false);

    // A ray asked for water stops at the surface; the solid cast still
    // looks through it to the floor.
    let ray = json!({"x":x,"y":world(f64::from(y) + 4.0),"z":z,"dx":0,"dy":-1,"dz":0,"reach":20});
    let wet = native.call_json("water_cast", &ray).unwrap();
    assert_eq!(wet["hit"], true);
    assert_eq!(wet["cell"], json!([5, y, 5]));
    assert_eq!(wet["normal"], json!([0, 1, 0]));
    assert!(close(&wet["point"][1], surface));
    assert!(close(&wet["distance"], world(f64::from(y) + 4.0) - surface));
    let dry = native.call_json("cast", &ray).unwrap();
    assert_eq!(dry["cell"], json!([5, top, 5]));
    // Sideways at a height over the surface, the ray misses the water.
    let skim = json!({"x":x - 2.0,"y":surface + 0.05,"z":z,"dx":1,"dy":0,"dz":0,"reach":4});
    assert_eq!(native.call_json("water_cast", &skim).unwrap()["hit"], false);

    // A box standing on the floor two cells tall is wet to the surface.
    let wade =
        json!({"x":x - 0.1,"y":world(f64::from(y)),"z":z - 0.1,"sx":0.2,"sy":world(2.0),"sz":0.2});
    let wading = native.call_json("submerged", &wade).unwrap();
    assert!(close(&wading["fraction"], 5.0 / 18.0), "{wading}");
    assert!(close(&wading["surface"], surface));
    let mut bad = wade.clone();
    bad["sy"] = json!(0);
    assert!(native.call_json("submerged", &bad).is_err());
}

#[test]
fn assembly_reporter_and_local_stroke_bind_the_named_moving_deck() {
    let mut world = hosted(CodeModule::Native(module()));
    world.start(&resources(small_flat()));
    let make = |world: &mut WorldPlugins, x: i32| {
        world.run_block(
            ID,
            "assemble_voxels",
            &[
                json!(x),
                json!(4),
                json!(8),
                json!(x + 1),
                json!(4),
                json!(8),
                json!("deck"),
                json!("kinematic"),
            ],
            "me",
        )
    };
    let find = |world: &mut WorldPlugins| {
        world
            .read(ID, "voxel_assembly_id", &[json!("deck")], "me")
            .unwrap()
    };
    assert_eq!(find(&mut world), 0);
    make(&mut world, 4);
    assert_eq!(find(&mut world), 1);
    let ray = [
        json!(12.2),
        json!(6),
        json!(0.2),
        json!(0),
        json!(-1),
        json!(0),
        json!(10),
        json!(false),
        json!(false),
    ];
    let pick = world.read(ID, "voxel_surface", &ray, "me").unwrap();
    let ops = json!([{"op":"place","cell":[0,1,0],"material":"wood"}]);
    for expected in ["accepted", "stale"] {
        let answer = world.run_block(
            ID,
            "voxel_member_stroke",
            &[pick.clone(), json!(ops.to_string())],
            "me",
        );
        let receipt = world.read(ID, "voxel_edit_receipt", &[], "me").unwrap();
        let reply: Value = serde_json::from_str(receipt.as_str().unwrap()).unwrap();
        assert_eq!(reply["status"], expected, "{reply} {answer:?}");
        if expected == "accepted" {
            assert_eq!(reply["assembly"], 1);
            assert_eq!(reply["revision"], 2);
        }
    }
    make(&mut world, 7);
    assert_eq!(find(&mut world), 0);
    world.run_block(ID, "dock_voxel_assembly", &[json!(1)], "me");
    assert_eq!(find(&mut world), 2);
}

fn pilot_service(epoch: &Arc<AtomicU64>) -> Box<blockloom_plugin_host::native::ServiceFn> {
    let epoch = epoch.clone();
    let fallback = default_services("0.0.1".into());
    Box::new(move |name, input| {
        if name != "world.actor" {
            return fallback(name, input);
        }
        let query: Value = serde_json::from_slice(input).unwrap();
        Ok(serde_json::to_vec(&json!({"found":query["actor"]=="player",
            "position":[5.5,4.,3.5], "controller":{"enabled":true,"radius":0.35,"height":1.8},
            "guest_epoch":epoch.load(Ordering::Relaxed)}))
        .unwrap())
    })
}

fn reassigned_pilot(w: &mut WorldPlugins, epoch: &AtomicU64) -> Value {
    let mount = json!({"actor":"player","id":2,"seat":"driver"});
    let input = |lease, seq| json!({"actor":"player","lease":lease,"seq":seq,"mode":"velocity","target":31});
    assert!(w.act_with_answer(ID, "assembly_mount", &mount).is_err());
    epoch.store(1, Ordering::Relaxed);
    let first = w.act_with_answer(ID, "assembly_mount", &mount).unwrap().0;
    let old = first["lease"].as_u64().unwrap();
    w.act_with_answer(ID, "assembly_pilot_input", &input(old, 1))
        .unwrap();
    // A new guest can take the same actor between successive host ticks.
    epoch.store(2, Ordering::Relaxed);
    assert!(
        w.act_with_answer(ID, "assembly_pilot_input", &input(old, 2))
            .is_err()
    );
    assert!(
        w.act_with_answer(
            ID,
            "assembly_dismount",
            &json!({"actor":"player","lease":old})
        )
        .is_err()
    );
    let (_, tick) = w
        .act_with_answer(ID, "hook.tick", &json!({"dt":1./60.}))
        .unwrap();
    assert!(
        tick.iter().any(|o| matches!(
            o,
            Outcome::Effect {
                effect: Effect::Pilot(_),
                ..
            }
        )),
        "{tick:?}"
    );
    assert_eq!(
        w.query(ID, "pilot_status", &json!({})).unwrap()["seated"],
        false
    );
    let next = w.act_with_answer(ID, "assembly_mount", &mount).unwrap().0;
    assert_ne!(next["lease"], old);
    assert!(
        w.act_with_answer(ID, "assembly_pilot_input", &input(old, 2))
            .is_err()
    );
    epoch.store(0, Ordering::Relaxed);
    w.act_with_answer(ID, "hook.tick", &json!({"dt":1./60.}))
        .unwrap();
    let state = w.query(ID, "world.save", &json!({})).unwrap();
    assert_eq!(state["state"]["joints"][0]["motor"]["mode"], "off");
    assert_eq!(state["state"]["next_lease"], 3);
    state
}

fn powered_lift(module: CodeModule, epoch: &AtomicU64) -> Value {
    let mut world = hosted(module);
    let settings = json!({"preset":"empty","size":[16,16,16],"lighting":false,"ticks":false,
        "edits":["fill 0 2 0 3 2 3 stone", "fill 4 2 0 7 2 3 wood"]});
    world.start(&resources(settings));
    let run = |w: &mut WorldPlugins, block: &str, args: Value| {
        let result = w.run_block(ID, block, args.as_array().unwrap(), "player");
        assert!(
            !result
                .iter()
                .any(|event| matches!(event, Outcome::Error { .. })),
            "{block} {result:?}"
        );
        result
    };
    let joint = |w: &mut WorldPlugins| {
        w.read(ID, "voxel_joint_id", &[json!("lift")], "player")
            .unwrap()
    };
    assert_eq!(joint(&mut world), 0);
    run(
        &mut world,
        "assemble_voxels",
        json!([0, 2, 0, 3, 2, 3, "chassis", "kinematic"]),
    );
    run(
        &mut world,
        "assemble_voxels",
        json!([4, 2, 0, 7, 2, 3, "deck", "kinematic"]),
    );
    run(
        &mut world,
        "set_voxel_assembly_authority",
        json!([2.0, "dynamic"]),
    );
    run(
        &mut world,
        "voxel_face_socket",
        json!([1.0, "base", "east", 3, 0, 2, 0, 0, 1]),
    );
    run(
        &mut world,
        "voxel_face_socket",
        json!([2.0, "pin", "west", 0, 0, 2, 0, 0, 1]),
    );
    let joined = run(
        &mut world,
        "join_voxel_assembly",
        json!([2.0, "pin", 1.0, "base", "lift", "hinge", 0, 45]),
    );
    assert!(joined.iter().any(|o| matches!(
        o,
        Outcome::Effect {
            effect: Effect::MeshJoint(_),
            ..
        }
    )));
    assert_eq!(joint(&mut world), 1);
    run(
        &mut world,
        "drive_voxel_joint",
        json!([1.0, "velocity", 36, 2000000, 100, 1000000, true]),
    );
    run(
        &mut world,
        "add_voxel_assembly_seat",
        json!([2.0, "driver", 1, 0, 3, 1.0, 36, 0, 0.1, 2.5]),
    );
    run(
        &mut world,
        "edit_voxel_assembly",
        json!([2, 0, 0, 0, "stone"]),
    );
    let saved = world.query(ID, "world.save", &json!({})).unwrap();
    let bodies = &saved["state"]["assemblies"];
    for (i, dx) in [(0, 2.), (1, -2.)] {
        let anchor = &bodies[i]["sockets"][0]["anchor"];
        assert_eq!(anchor, &json!([dx, 0.5, 0.5]));
        assert_eq!(bodies[i]["position"][0].as_f64().unwrap() + dx, 4.);
    }
    assert_eq!(bodies[1]["seats"][0]["joint"], 1);
    assert_eq!(saved["state"]["joints"][0]["motor"]["target"], 36.);
    let retired = reassigned_pilot(&mut world, epoch);
    run(&mut world, "remove_voxel_joint", json!([1.0]));
    assert_eq!(joint(&mut world), 0);
    let after = world.query(ID, "world.save", &json!({})).unwrap();
    assert_eq!(after["state"]["assemblies"][1]["seats"][0]["joint"], 0);
    json!([saved, retired, after])
}

#[test]
fn powered_lift_blocks_bind_the_same_face_in_native_and_portable_hosts() {
    let epoch = Arc::new(AtomicU64::new(0));
    let module = unsafe {
        NativeModule::from_entry(
            blockloom_voxel::blockloom_plugin_entry_v1,
            BTreeSet::new(),
            pilot_service(&epoch),
        )
    }
    .unwrap();
    let native = powered_lift(CodeModule::Native(module), &epoch);
    let Some(path) = build_wasm() else { return };
    let entry = PortableEntry {
        module: "portable/voxel.wasm".into(),
        memory_limit_mib: 256,
        call_limit_ms: 10000,
    };
    let module = PortableModule::load(
        &std::fs::read(path).unwrap(),
        &entry,
        BTreeSet::new(),
        pilot_service(&epoch),
    )
    .unwrap();
    let other = powered_lift(CodeModule::Portable(Box::new(module)), &epoch);
    assert_eq!(native, other);
}

#[test]
fn surface_rules_match_through_native_and_portable_calls() {
    let Some(wasm) = build_wasm() else {
        return;
    };
    let entry = PortableEntry {
        module: "portable/voxel.wasm".into(),
        memory_limit_mib: 256,
        call_limit_ms: 10000,
    };
    let mut portable = portable(&wasm, &entry);
    let native = module();
    let mut both = |op: &str, args: Value| {
        let result = native.call_json(op, &args).unwrap();
        assert_eq!(portable.call_json(op, &args).unwrap(), result, "{op}");
        result
    };
    both(
        "world.start",
        json!({"resources":[{"type_id":"world","payload":{
            "preset":"empty","size":[64,16,16],"min_cell":[-32,0,0],"solid":true,
            "blocks":[r#"{"name":"ore","id":60,"tags":["mineral"],"properties":{"grade":["low","high"]}}"#],
            "edits":["set -1 1 2 ore[grade=high]","set 1 1 2 wood"]
        }}]}),
    );
    let initial = both("world.save", json!({}));
    let pick = both(
        "surface_pick",
        json!({"x":-0.5,"y":3.5,"z":2.5,"dx":0,"dy":-1,"dz":0,"reach":5}),
    )["value"]
        .take();
    let info = both("surface_info", json!({"pick":pick}));
    assert_eq!(info["value"]["x"], -1);
    assert_eq!(info["value"]["hit"], true);
    let rule = json!({"version":1,"when":{"tags":["mineral"],"state":{"grade":"high"}},"action":"remove",
        "inputs":[{"cell":[1,1,2],"material":"wood"}],"outputs":[{"cell":[1,1,3],"material":"glow"}]});
    let edit = json!({"pick":pick,"rule":rule.to_string()});
    assert_eq!(both("surface_edit", edit.clone())["status"], "accepted");
    assert_eq!(both("edit_info", json!({}))["value"]["changed"], 3);
    assert_eq!(both("surface_edit", edit)["status"], "stale");
    assert_eq!(both("edit_info", json!({}))["value"]["status"], "stale");
    both("edit_history", json!({"direction":"undo"}));
    assert_eq!(both("world.save", json!({})), initial);
}

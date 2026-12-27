//! Real block assets through the converter, native and portable plugin hosts.
mod common;
#[path = "solid_models/games.rs"]
mod games;
#[path = "solid_models/stamps.rs"]
mod stamps;

use blockloom_plugin_api::manifest::{Capability, PortableEntry};
use blockloom_plugin_host::{
    native::NativeModule, portable::PortableModule, services::HostServices, storage::DiskStore,
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path, process::Command, sync::Arc};

const ID: &str = "com.blockworked.voxel";
const CORNER: &str = "assets/blocks/corner.blockdef";
const INDEX: &str = "project.blockloom";
const WORLD: &str = "assets/worlds/world.blockworld";

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn project() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/signed-dock");
    fs::create_dir_all(root.join("assets/blocks")).unwrap();
    for path in [
        "assets/blocks/dock.blockset",
        CORNER,
        "assets/blocks/wedge.blockdef",
    ] {
        fs::copy(source.join(path), root.join(path)).unwrap();
    }
    let payload = json!({
        "preset":"empty","size":[64,16,16],"min_cell":[-32,0,0],
        "lighting":false,"ticks":false,"persistent":true,
        "block_set":"assets/blocks/dock.blockset",
        "edits":["set -1 1 2 corner[facing=east]", "set 0 1 2 corner[facing=north]",
        "set 1 1 2 roof[facing=west]","shape 1 1 2 force_cube", "set -3 1 0 wood"]
    });
    let index = json!({"plugin_resources":[{"plugin":ID,"type_id":"world","payload":payload}]});
    fs::write(root.join(INDEX), index.to_string()).unwrap();
    temp
}

fn start(root: &Path) -> Value {
    json!({"resources":read(&root.join(INDEX))["plugin_resources"]})
}

fn convert(root: &Path) -> Result<(), String> {
    let output = Command::new(env!("CARGO_BIN_EXE_blockloom-voxel-convert"))
        .arg(root)
        .output()
        .unwrap();
    if !output.status.success() {
        return Err(String::from_utf8(output.stderr).unwrap());
    }
    let file = fs::read(root.join(WORLD)).unwrap();
    assert_eq!(&file[..12], b"BLKWORLD\x02\0\0\0");
    let args = start(root);
    assert_eq!(args["resources"][0]["payload"]["edits"], json!([]));
    assert_eq!(args["resources"][0]["payload"]["world_file"], WORLD);
    Ok(())
}

fn services(root: &Path, slot: &str) -> HostServices {
    HostServices::new("0.0.1")
        .with_assets(root.to_path_buf())
        .with_save_store(Arc::new(DiskStore::new(root.join(slot), false)))
}

fn native(root: &Path) -> NativeModule {
    unsafe {
        NativeModule::from_entry(
            blockloom_voxel::blockloom_plugin_entry_v1,
            BTreeSet::from([Capability::ProjectStorage]),
            services(root, "native").for_plugin(ID),
        )
    }
    .unwrap()
}

fn get(m: &NativeModule, x: i32) -> Value {
    m.call_json("get", &json!({"x":x,"y":1,"z":2})).unwrap()
}

#[test]
fn warn_on_material_aliases_without_changing_the_graph_or_saved_ids() {
    let temp = project();
    let root = temp.path();
    let source = "assets/blocks/test.blockgen";
    let graph = json!({"constants":{"base":2},"biomes":[{"name":"test",
        "terrain":{"type":"curve","points":[[-16,16],[16,-16]],"input":{"type":"base_height","name":"base"}},
        "materials":{"type":"solidity","solid":"STONE"}}]}).to_string();
    fs::write(root.join(source), &graph).unwrap();
    let player = native(root);
    for (id, expected) in [(9, [1, 9, 1]), (1, [1, 1, 1])] {
        let mut args = start(root);
        let payload = &mut args["resources"][0]["payload"];
        payload["preset"] = json!("graph");
        payload["worldgen_file"] = json!(source);
        payload["save_slot"] = json!(format!("case{id}"));
        payload["blocks"] = json!([json!({"id":id,"name":"STONE","color":"#FF0077"}).to_string()]);
        payload["edits"] = json!(["set -1 1 2 STONE", format!("set 0 1 2 {id}")]);
        let result = player.call_json("editor.check", &args).unwrap();
        assert_eq!(result["valid"], true);
        let warnings = result["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), usize::from(id == 9));
        if id == 9 {
            assert!(
                warnings[0]["message"]
                    .as_str()
                    .unwrap()
                    .contains("\"STONE\" (ID 9) selects \"stone\" (ID 1)")
            );
        }
        player.call_json("world.start", &args).unwrap();
        let cells = |m: &NativeModule| [-1, 0, 1].map(|x| get(m, x)["material"].as_u64().unwrap());
        assert_eq!(cells(&player), expected);
        let state = player.call_json("world.save", &json!({})).unwrap();
        player.call_json("world.stop", &json!({})).unwrap();
        let other = native(root);
        other.call_json("world.start", &args).unwrap();
        assert_eq!(cells(&other), expected);
        assert_eq!(other.call_json("world.save", &json!({})).unwrap(), state);
        assert_eq!(fs::read_to_string(root.join(source)).unwrap(), graph);
    }
}

#[test]
fn solid_world_resolves_saved_states_and_rejects_a_changed_recipe() {
    let temp = project();
    let root = temp.path();
    convert(root).unwrap();
    let file = root.join(CORNER);
    let mut def = read(&file);
    def["id"] = json!(100);
    def["properties"]["facing"]
        .as_array_mut()
        .unwrap()
        .reverse();
    fs::write(&file, def.to_string()).unwrap();
    let m = native(root);
    m.call_json("world.start", &start(root)).unwrap();
    for (x, id, shape) in [
        (-1, 100, "dock:corner east"),
        (0, 101, "dock:corner north"),
        (1, 45, "cube"),
    ] {
        let cell = get(&m, x);
        assert_eq!(cell["material"], id, "{cell}");
        assert_eq!(cell["shape"], shape, "{cell}");
    }
    m.call_json("shape", &json!({"x":1,"y":1,"z":2,"shape":"default"}))
        .unwrap();
    assert_eq!(get(&m, 1)["shape"], "dock:roof west");
    m.call_json("save", &json!({})).unwrap();
    drop(m);
    let key = root.join("native").join(ID).join("voxel/world.json");
    let saved = fs::read(&key).unwrap();
    assert_eq!(read(&key)["version"], 5);
    for (path, change, reason) in [
        ("/model/revision", json!(3), "geometry"),
        ("/model/boxes/2/1/0", json!(0.375), "geometry"),
        ("/properties/facing", json!(["west", "north"]), "resolve"),
        ("/model/boxes/1/0/1", json!(0.125), "overlap"),
        ("/id", json!(200), "definitions"),
    ] {
        let mut incompatible = def.clone();
        *incompatible.pointer_mut(path).unwrap() = change;
        fs::write(&file, incompatible.to_string()).unwrap();
        let m = native(root);
        m.call_json("world.start", &start(root)).unwrap_err();
        let log = format!("{:?}", m.take_logs());
        assert!(log.contains(reason), "{path} {log}");
        let _ = m.call_json("world.stop", &json!({}));
        assert_eq!(fs::read(&key).unwrap(), saved);
    }
    fs::write(&file, def.to_string()).unwrap();
    let m = native(root);
    m.call_json("world.start", &start(root)).unwrap();
    assert_eq!(get(&m, 1)["shape"], "dock:roof west");
}

#[test]
fn solid_converter_preserves_original_lines_on_any_failure() {
    for line in ["set 2 1 2 missing", "shape -1 1 2 invented", "destroy"] {
        let temp = project();
        let root = temp.path();
        let index = root.join(INDEX);
        let mut project = read(&index);
        project["plugin_resources"][0]["payload"]["edits"]
            .as_array_mut()
            .unwrap()
            .push(json!(line));
        let bytes = project.to_string();
        fs::write(&index, &bytes).unwrap();
        let error = convert(root).unwrap_err();
        assert!(error.contains(line), "{error}");
        assert_eq!(fs::read_to_string(index).unwrap(), bytes);
        assert!(!root.join(WORLD).exists());
    }
}

fn portable(root: &Path) -> Option<PortableModule> {
    let wasm = common::build_wasm()?;
    let entry = PortableEntry {
        module: "portable/voxel.wasm".into(),
        memory_limit_mib: 256,
        call_limit_ms: 10000,
    };
    Some(
        PortableModule::load(
            &fs::read(wasm).unwrap(),
            &entry,
            BTreeSet::from([Capability::ProjectStorage]),
            services(root, "portable").for_plugin(ID),
        )
        .unwrap(),
    )
}

#[test]
fn solid_world_matches_portable_geometry_and_reload() {
    let temp = project();
    let root = temp.path();
    let roof = root.join("assets/blocks/wedge.blockdef");
    let mut def = read(&roof);
    def["emission"] = json!(2);
    fs::write(roof, def.to_string()).unwrap();
    convert(root).unwrap();
    let Some(mut guest) = portable(root) else {
        return;
    };
    let player = native(root);
    for (op, args) in [
        ("world.start", start(root)),
        ("get", json!({"x":-1,"y":1,"z":2})),
        ("get", json!({"x":0,"y":1,"z":2})),
        ("shape", json!({"x":1,"y":1,"z":2,"shape":"default"})),
        (
            "set",
            json!({"x":-1,"y":1,"z":2,"material":"corner[facing=south]"}),
        ),
        (
            "surface_pick",
            json!({"x":-0.5,"y":4,"z":2.5,"dx":0,"dy":-1,"dz":0,"reach":6}),
        ),
        (
            "surface_pick",
            json!({"x":1.5,"y":4,"z":2.5,"dx":0,"dy":-1,"dz":0,"reach":6}),
        ),
        (
            "edit_batch",
            json!({"ops":[
                {"op":"set","cell":[-2,1,2],"material":"corner[facing=north]"},
                {"op":"shape","cell":[1,1,2],"shape":"force_cube"},
                {"op":"chip","cell":[1,1,2],"region":[[0,4,0],[8,8,8]]}
            ]}),
        ),
        ("last_edit", json!({})),
        ("edit_history", json!({"direction":"undo"})),
        ("edit_history", json!({"direction":"redo"})),
        (
            "edit_batch",
            json!({"ops":[{"op":"set","cell":[-3,1,0],"material":0},{"op":"place","cell":[0,1,2],"material":"wood"}]}),
        ),
        (
            "set",
            json!({"x":2,"y":1,"z":2,"material":"roof[facing=east]"}),
        ),
        (
            "assemble",
            json!({"x1":-2,"y1":1,"z1":2,"x2":2,"y2":1,"z2":2,"label":"shapes","authority":"dynamic"}),
        ),
        ("save", json!({})),
        ("load", json!({})),
        ("dock", json!({"id":1})),
        ("save", json!({})),
        ("load", json!({})),
        ("get", json!({"x":1,"y":1,"z":2})),
        ("world.save", json!({})),
    ] {
        let expected = player.call_json(op, &args).unwrap();
        if op == "assemble" {
            let body = expected["effects"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["name"] == "assembly/1")
                .unwrap();
            assert_eq!(body["collider_hulls"][0].as_array().unwrap().len(), 6);
            assert_eq!(body["collider_boxes"].as_array().unwrap().len(), 10);
            assert!(body["emission"].is_null());
            let materials = body["material_groups"].as_array().unwrap();
            assert_eq!(materials.len(), 3);
            assert!(materials[0]["emission"].is_null());
            assert!(materials[1]["emission"].is_array());
            assert!(materials[2]["emission"].is_array());
        }
        if op == "edit_batch" || op == "edit_history" {
            let status = if args["ops"][1]["op"] == "place" {
                "occupied"
            } else {
                "accepted"
            };
            assert_eq!(expected["status"], status, "{op} {expected}");
        }
        assert_eq!(guest.call_json(op, &args).unwrap(), expected, "{op}");
    }
    assert_eq!(get(&player, -1)["shape"], "dock:corner south");
    assert_eq!(get(&player, -2)["shape"], "dock:corner north");
    assert_eq!(
        read(&root.join("portable").join(ID).join("voxel/world.json")),
        read(&root.join("native").join(ID).join("voxel/world.json"))
    );
}

#[test]
fn a_converted_hex_post_turns_and_redocks_with_the_same_portable_hull() {
    let temp = project();
    let root = temp.path();
    let post = "assets/blocks/basalt.blockdef";
    let blockset = root.join("assets/blocks/dock.blockset");
    let mut set = read(&blockset);
    set["blocks"].as_array_mut().unwrap().push(json!(post));
    fs::write(blockset, set.to_string()).unwrap();
    fs::write(
        root.join(post),
        include_str!("../samples/signed-dock/basalt.blockdef"),
    )
    .unwrap();
    let mut index = read(&root.join(INDEX));
    let settings = &mut index["plugin_resources"][0]["payload"];
    settings["voxel_size"] = json!(1.);
    settings["origin"] = json!([0, 0, 0]);
    settings["edits"] = json!(["set -1 1 2 basalt[facing=south]"]);
    fs::write(root.join(INDEX), index.to_string()).unwrap();
    convert(root).unwrap();
    let Some(mut other) = portable(root) else {
        return;
    };
    let local = native(root);
    for (op, args) in [
        ("world.start", start(root)),
        ("get", json!({"x":-1,"y":1,"z":2})),
        (
            "surface_pick",
            json!({"x":-0.5,"y":4,"z":2.5,"dx":0,"dy":-1,"dz":0,"reach":6}),
        ),
        ("sync.sections", json!({"since":0})),
        (
            "assemble",
            json!({"x1":-1,"y1":1,"z1":2,"x2":-1,"y2":1,"z2":2,"label":"obelisk","authority":"dynamic"}),
        ),
        (
            "assembly_authority",
            json!({"id":1,"authority":"kinematic"}),
        ),
        (
            "assembly_place",
            json!({"id":1,"x":0.5,"y":1,"z":2.5,"yaw":90}),
        ),
        ("assembly_authority", json!({"id":1,"authority":"dynamic"})),
        ("save", json!({})),
        ("load", json!({})),
        ("sync.sections", json!({"since":0})),
        ("dock", json!({"id":1})),
        ("save", json!({})),
        ("load", json!({})),
        ("get", json!({"x":0,"y":1,"z":2})),
        ("world.save", json!({})),
    ] {
        let answer = local
            .call_json(op, &args)
            .unwrap_or_else(|why| panic!("{op} {why:?}"));
        match op {
            "get" => assert_eq!(
                answer["shape"],
                if args["x"] == -1 {
                    "quarry:post south"
                } else {
                    "quarry:post east"
                }
            ),
            "surface_pick" => assert_eq!(answer["model"]["id"], "quarry:post"),
            "assemble" => {
                let member = answer["effects"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|e| e["name"] == "assembly/1")
                    .unwrap();
                let hulls = member["collider_hulls"].as_array().unwrap();
                assert_eq!(hulls.len(), 1);
                assert_eq!(hulls[0].as_array().unwrap().len(), 12);
                assert!(
                    member["collider_boxes"]
                        .as_array()
                        .is_none_or(Vec::is_empty)
                );
            }
            "sync.sections" => assert_eq!(answer["atomic"], true),
            "dock" => assert_eq!(answer["docked"], 1),
            _ => {}
        }
        assert_eq!(other.call_json(op, &args).unwrap(), answer, "{op}");
    }
    let save = root.join("native").join(ID).join("voxel/world.json");
    let bytes = fs::read(&save).unwrap();
    assert_eq!(
        fs::read(root.join("portable").join(ID).join("voxel/world.json")).unwrap(),
        bytes
    );
    let changed = root.join(post);
    let mut model = read(&changed);
    model["model"]["extrusion"]["y"] = json!([0.25, 1]);
    fs::write(changed, model.to_string()).unwrap();
    let fresh = native(root);
    fresh.call_json("world.start", &start(root)).unwrap_err();
    assert!(format!("{:?}", fresh.take_logs()).contains("geometry"));
    let _ = fresh.call_json("world.stop", &json!({}));
    assert_eq!(fs::read(save).unwrap(), bytes);
}

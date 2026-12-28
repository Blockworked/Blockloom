//! Generated trees and a gate share signed page seams with editable terrain.
use super::*;
#[path = "gates.rs"]
mod gates;

const GRAPH_FILE: &str = "assets/worlds/grove.blockgen";

fn fixture() -> (tempfile::TempDir, Value) {
    let dir = tempfile::tempdir().unwrap();
    let dock = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/signed-dock");
    copy(
        &dock.join("assets/blocks"),
        &dir.path().join("assets/blocks"),
    );
    std::fs::create_dir_all(dir.path().join("assets/worlds")).unwrap();
    std::fs::copy(dock.join("grove.blockgen"), dir.path().join(GRAPH_FILE)).unwrap();
    let world = json!({
        "min_cell":[-128,-32,-128],"size":[256,64,256],"preset":"graph","seed":7,
        "block_set":"assets/blocks/dock.blockset","worldgen_file":GRAPH_FILE,
        "surface":"cubes","solid":true,"streamed":true,"stream_radius":1,"vertical_radius":1,
        "max_pages":24,"pages_per_tick":4,"stream_center":[-0.5,2.,6.5],"render_distance":32,
        "lighting":false,"ticks":false
    });
    (dir, world)
}

fn visit(world: &NativeModule, x: i32, z: i32) {
    // Each stream call can generate one page, including the halo needed for meshing.
    for _ in 0..768 {
        let progress = call(world, "stream", json!({"x":x,"y":2,"z":z}));
        assert!(progress["resident"].as_u64().unwrap() <= 24);
        if progress["pending"] == 0 {
            return;
        }
    }
    panic!("pages never settled at ({x},{z})");
}

fn block(world: &NativeModule, [x, y, z]: [i32; 3]) -> Value {
    call(world, "get", json!({"x":x,"y":y,"z":z}))["material"].clone()
}

#[test]
fn preview_and_game_share_the_signed_grove_gate_and_tree() {
    let (root, world) = fixture();
    let editor = module(root.path());
    let game = module(root.path());
    let preview = |seed: i32, view: &str, z: i32| {
        call(
            &editor,
            "worldgen.preview",
            json!({
                "$project":{"resources":[{"type_id":"world","payload":world}]},
                "view":view,"seed":seed,"x0":-11,"x1":5,"z0":-12,"z1":4,"y0":-4,"y1":12,"z":z
            }),
        )
    };
    let overview = preview(7, "map", 0);
    start(&game, world.clone());
    visit(&game, -1, 6);
    let grass = id_of(&game, "grass");
    let sand = id_of(&game, "sand");
    let wood = id_of(&game, "wood");
    assert_eq!(block(&game, [-1, 0, 0]), grass);
    assert_eq!(block(&game, [0, 0, 0]), sand);
    assert_eq!(block(&game, [-8, 1, -9]), wood);
    assert_eq!(block(&game, [-6, 1, 0]), wood);
    for (cell, id) in [
        ([-2, 6, -7], 47),
        ([2, 6, -7], 45),
        ([0, 7, -7], 43),
        ([0, 2, -7], 0),
    ] {
        assert_eq!(block(&game, cell), id, "{cell:?}");
    }
    for i in 0..256 {
        let x = i as i32 % 16 - 11;
        let z = i as i32 / 16 - 12;
        let y = call(&game, "height", json!({"x":x,"z":z}))["height"]
            .as_i64()
            .unwrap() as i32;
        assert_eq!(overview["heights"][i], y, "{x} {z}");
        assert_eq!(overview["blocks"][i], block(&game, [x, y, z]), "{x} {z}");
    }
    for z in [-9, -7, 0] {
        let slice = preview(7, "slice", z);
        for i in 0..256 {
            let cell = [i as i32 % 16 - 11, 11 - i as i32 / 16, z];
            assert_eq!(slice["blocks"][i], block(&game, cell), "{cell:?}");
        }
    }
    let different = preview(23, "map", 0);
    assert_ne!(overview["generator"], different["generator"]);
    assert_ne!(overview["heights"], different["heights"]);
    assert_eq!(overview, preview(7, "map", 0));
}

#[test]
fn one_stroke_survives_eviction_and_restore_without_regenerating_the_gate() {
    let (root, world) = fixture();
    let game = module(root.path());
    start(&game, world.clone());
    visit(&game, -1, 6);
    let sample = |game: &NativeModule| {
        [
            [0, 7, -7],
            [-8, 1, -9],
            [-8, -1, -9],
            [-2, 6, -7],
            [2, 6, -7],
        ]
        .map(|cell| block(game, cell))
    };
    let original = sample(&game);
    let stroke = json!({"ops":[
        {"op":"remove","cell":[0,7,-7]},
        {"op":"box","cell":[-10,-1,-11],"end":[-6,8,-7],"material":"air"}
    ]});
    let edit = call(&game, "edit_batch", stroke.clone());
    assert_eq!(edit["status"], "accepted", "{edit}");
    let changed = sample(&game);
    assert_eq!(
        changed,
        [json!(0), json!(0), json!(0), json!(47), json!(45)]
    );
    for (direction, expected) in [("undo", &original), ("redo", &changed)] {
        let result = call(&game, "edit_history", json!({"direction":direction}));
        assert_eq!(result["status"], "accepted", "{result}");
        assert_eq!(&sample(&game), expected);
    }
    visit(&game, 96, 96);
    assert_eq!(call(&game, "edit_batch", stroke)["status"], "unloaded");
    visit(&game, -1, 6);
    assert_eq!(sample(&game), changed);
    let save = call(&game, "world.save", json!({}));
    let resumed = module(root.path());
    start(&resumed, world);
    call(&resumed, "world.restore", save);
    visit(&resumed, -1, 6);
    assert_eq!(sample(&resumed), changed);
}

#[test]
fn a_reordered_palette_can_restore_the_grove_but_reassigned_states_must_be_migrated() {
    let (dir, world) = fixture();
    let root = dir.path();
    let before = module(root);
    start(&before, world.clone());
    call(
        &before,
        "set",
        json!({"x":-1,"y":3,"z":-7,"material":"roof[facing=west]"}),
    );
    let checkpoint = call(&before, "world.save", json!({}));
    let blocks = root.join("assets/blocks");
    let index = blocks.join("dock.blockset");
    let mut set: Value = serde_json::from_slice(&std::fs::read(&index).unwrap()).unwrap();
    set["blocks"].as_array_mut().unwrap().reverse();
    std::fs::write(index, set.to_string()).unwrap();
    let path = blocks.join("wedge.blockdef");
    let mut roof: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    roof["color"] = "#d6ba8a".into();
    std::fs::write(&path, roof.to_string()).unwrap();
    let styled = module(root);
    start(&styled, world.clone());
    call(&styled, "world.restore", checkpoint.clone());
    assert_eq!(block(&styled, [-1, 3, -7]), 45);
    roof["id"] = 100.into();
    std::fs::write(path, roof.to_string()).unwrap();
    let reassigned = module(root);
    start(&reassigned, world);
    assert_eq!(block(&reassigned, [2, 6, -7]), 101);
    let clean = call(&reassigned, "world.save", json!({}));
    assert_ne!(clean["state"]["worldgen"], checkpoint["state"]["worldgen"]);
    assert!(reassigned.call_json("world.restore", &checkpoint).is_err());
    assert_eq!(call(&reassigned, "world.save", json!({})), clean);
}

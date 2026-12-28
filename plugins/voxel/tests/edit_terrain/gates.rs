//! A pinned prefab and a manual stroke over the same pair of solid walls.
use super::*;

const GATE: &str = "assets/stamps/gate.blockstamp";
const GRAPH: &str = include_str!("../../samples/signed-dock/gate.blockgen");
const STAMP: &str = include_str!("../../samples/signed-dock/gate.blockstamp");

fn pair() -> (tempfile::TempDir, Value) {
    let (dir, world) = fixture();
    std::fs::create_dir_all(dir.path().join("assets/stamps")).unwrap();
    std::fs::write(dir.path().join(GATE), STAMP).unwrap();
    std::fs::write(dir.path().join(GRAPH_FILE), GRAPH).unwrap();
    (dir, world)
}

fn gate(m: &NativeModule, x: i32) -> Vec<Value> {
    (1..=5)
        .flat_map(|y| (-2..=2).map(move |dx| block(m, [x + dx, y, -4])))
        .collect()
}

fn preview(editor: &NativeModule, world: &Value) -> Value {
    call(
        editor,
        "worldgen.preview",
        json!({
            "$project":{"resources":[{"type_id":"world","payload":world}]},
            "view":"slice","x0":-4,"x1":9,"y0":0,"y1":7,"z":-4
        }),
    )
}

#[test]
fn generated_and_hand_placed_gates_match_through_eviction_undo_and_restart() {
    let (dir, world) = pair();
    let root = dir.path();
    let editor = module(root);
    let slice = preview(&editor, &world);
    let game = module(root);
    start(&game, world.clone());
    visit(&game, -1, 6);
    for i in 0..91 {
        let cell = [(i % 13) as i32 - 4, 6 - (i / 13) as i32, -4];
        assert_eq!(slice["blocks"][i], block(&game, cell), "{cell:?}");
    }
    let golden = json!([
        1, 0, 0, 0, 1, 5, 0, 0, 0, 5, 5, 0, 0, 0, 5, 41, 5, 5, 5, 43, 7, 47, 7, 45, 7
    ])
    .as_array()
    .unwrap()
    .clone();
    assert_eq!(gate(&game, -1), golden);
    let original = gate(&game, 5);
    assert!(original[..20].iter().all(|b| *b == id_of(&game, "dirt")));
    let plan = call(
        &game,
        "preview_stamp",
        json!({"stamp":GATE,"x":5,"y":1,"z":-4,"turns":1,"mode":"replace"}),
    );
    assert_eq!(plan["counts"]["leave"], 2, "{plan}");
    assert_eq!(plan["counts"]["clear"], 9);
    let done = call(&game, "place_stamp", json!({"preview":plan["value"]}));
    assert_eq!(done["status"], "accepted", "{done}");
    assert_eq!(gate(&game, 5), golden);
    let history = |direction| {
        let receipt = call(&game, "edit_history", json!({"direction":direction}));
        assert_eq!(receipt["status"], "accepted");
    };
    history("undo");
    assert_eq!(gate(&game, 5), original);
    assert_eq!(gate(&game, -1), golden);
    history("redo");
    let chip = json!({"ops":[{"op":"remove","cell":[-3,4,-4]}]});
    assert_eq!(call(&game, "edit_batch", chip)["status"], "accepted");
    let mut cut = golden.clone();
    cut[15] = json!(0);
    assert_eq!(gate(&game, -1), cut);
    visit(&game, 96, 96);
    visit(&game, -1, 6);
    assert_eq!(gate(&game, 5), golden);
    assert_eq!(gate(&game, -1), cut);
    let saved = call(&game, "world.save", json!({}));
    assert_eq!(saved["state"]["worldgen"], slice["generator"]);
    let loaded = module(root);
    start(&loaded, world.clone());
    call(&loaded, "world.restore", saved);
    visit(&loaded, -1, 6);
    assert_eq!(gate(&loaded, -1), cut);
    assert_eq!(gate(&loaded, 5), golden);
    assert_eq!(preview(&editor, &world)["blocks"], slice["blocks"]);
}

#[test]
fn saved_gates_pin_their_openings_while_new_worlds_take_the_edited_stamp() {
    let (dir, world) = pair();
    let root = dir.path();
    let file = root.join(GATE);
    let editor = module(root);
    let game = module(root);
    start(&game, world.clone());
    let saved = call(&game, "world.save", json!({}));
    let old = preview(&editor, &world);
    assert_eq!(saved["state"]["version"], 11);
    assert_eq!(saved["state"]["stamps"][GATE], STAMP);
    // Save before either side of the gate has been visited.
    visit(&game, -1, 6);
    let baseline = gate(&game, -1);
    let mut stamp: Value = serde_json::from_str(STAMP).unwrap();
    stamp["place"].as_array_mut().unwrap().reverse();
    std::fs::write(&file, stamp.to_string()).unwrap();
    assert_eq!(preview(&editor, &world)["generator"], old["generator"]);
    stamp["clear"].as_array_mut().unwrap().remove(0);
    std::fs::write(&file, stamp.to_string()).unwrap();
    let new = preview(&editor, &world);
    assert_ne!(old["generator"], new["generator"]);
    assert_ne!(old["blocks"], new["blocks"]);
    let fresh = module(root);
    start(&fresh, world.clone());
    visit(&fresh, -1, 6);
    assert_ne!(gate(&fresh, -1), baseline);
    let before = call(&fresh, "world.save", json!({}));
    for bad in [
        Value::Null,
        json!({}),
        json!({GATE:"{"}),
        json!({GATE: stamp.to_string()}),
    ] {
        let mut tampered = saved.clone();
        tampered["state"]["stamps"] = bad;
        assert!(fresh.call_json("world.restore", &tampered).is_err());
        assert_eq!(call(&fresh, "world.save", json!({})), before);
    }
    call(&fresh, "world.restore", saved.clone());
    visit(&fresh, 96, 96);
    visit(&fresh, -1, 6);
    assert_eq!(gate(&fresh, -1), baseline);
    assert_eq!(call(&fresh, "world.save", json!({})), saved);
    std::fs::write(root.join(GRAPH_FILE), GRAPH.replace("[5, -4]", "[6, -4]")).unwrap();
    let incompatible = module(root);
    start(&incompatible, world);
    let changed = call(&incompatible, "world.save", json!({}));
    assert!(incompatible.call_json("world.restore", &saved).is_err());
    assert_eq!(call(&incompatible, "world.save", json!({})), changed);
}

#[test]
fn invalid_stamp_paths_overrides_turns_and_malformed_data_fail_in_the_editor() {
    let (dir, world) = pair();
    let root = dir.path();
    let editor = module(root);
    for (graph, doc, reason) in [
        (
            GRAPH.replace(GATE, "assets/../gate.blockstamp"),
            STAMP,
            "Invalid stamp path",
        ),
        (
            GRAPH.replace("\"turns\": 1", "\"turns\": 4"),
            STAMP,
            "turns",
        ),
        (
            GRAPH.to_owned(),
            include_str!("../../samples/signed-dock/arch.blockstamp"),
            "Shape override",
        ),
        (GRAPH.to_owned(), "{", "Invalid stamp data"),
    ] {
        std::fs::write(root.join(GATE), doc).unwrap();
        std::fs::write(root.join(GRAPH_FILE), graph).unwrap();
        let args = json!({"$project":{"resources":[{"type_id":"world","payload":world}]}});
        let answer = call(&editor, "worldgen.outline", args.clone());
        assert!(answer["generator"].is_null());
        assert!(
            answer["problem"].as_str().unwrap().contains(reason),
            "{}",
            answer["problem"]
        );
        assert!(editor.call_json("worldgen.preview", &args).is_err());
    }
}

#[test]
fn preview_reports_the_three_competing_plans_and_only_samples_its_slice() {
    let (dir, world) = pair();
    let editor = module(dir.path());
    let slice = preview(&editor, &world);
    let stats = &slice["generation"];
    assert_eq!(stats["pages"], 2, "{stats}");
    assert_eq!(stats["stamp_budget"]["candidates"], 1);
    assert_eq!(stats["stamp_budget"]["cell_visits"], 23);
    let plans = stats["plans"].as_array().unwrap();
    assert_eq!(plans.len(), 3, "{stats}");
    let gate = &plans[0];
    assert_eq!(gate["rule"], 0);
    assert_eq!(gate["anchor"], json!([-1, 1, -4]));
    assert_eq!(gate["from"], json!([-3, 1, -4]));
    assert_eq!(gate["to"], json!([1, 5, -4]));
    assert_eq!(gate["placed"], 14);
    assert_eq!(gate["cleared"], 9);
    assert_eq!(gate["blocked"], 0);
    assert_eq!(gate["sources"][0]["file"], GATE);
    assert_eq!(gate["sources"][0]["turns"], 1);
    assert_eq!(gate["sources"][0]["pivot"], gate["anchor"]);
    assert_eq!(gate["sources"][0]["cells"], 23);
    assert_eq!(plans[1]["placed"], 2);
    assert_eq!(plans[1]["blocked"], 23);
    assert_eq!(plans[2]["placed"], 25);
    assert_eq!(stats["truncated"], false);
    let cropped = call(
        &editor,
        "worldgen.preview",
        json!({
            "$project":{"resources":[{"type_id":"world","payload":world}]},
            "view":"map","x0":-2,"x1":1,"z0":-4,"z1":-3
        }),
    );
    let part = &cropped["generation"]["plans"];
    assert_eq!(part.as_array().unwrap().len(), 2);
    assert_eq!(part[0]["id"], gate["id"]);
    assert_eq!(part[0]["sources"], gate["sources"]);
    assert_eq!(part[0]["placed"], 6);
    assert_eq!(part[0]["cleared"], 9);
    assert_eq!(part[1]["blocked"], 15);
    let wall_first = GRAPH.replace("\"priority\": 1", "\"priority\": -1");
    std::fs::write(dir.path().join(GRAPH_FILE), wall_first).unwrap();
    let other = preview(&editor, &world);
    let lost = &other["generation"]["plans"][2];
    assert_eq!(lost["blocked"], 23);
    assert_eq!(lost["blocked_clears"], 9);
    assert_eq!(lost["id"], gate["id"]);
    assert_ne!(slice["generator"], other["generator"]);
}

#[test]
fn renamed_variants_keep_their_keys_and_pin_every_entry_even_before_its_first_visit() {
    let (dir, world) = pair();
    let root = dir.path();
    let second = "assets/stamps/other.blockstamp";
    let renamed = "assets/stamps/moved.blockstamp";
    let mut graph: Value = serde_json::from_str(GRAPH).unwrap();
    let mut variant: Value = serde_json::from_str(STAMP).unwrap();
    variant["place"][0]["slot"] = json!(3);
    let variant = variant.to_string();
    std::fs::write(root.join(second), &variant).unwrap();
    let piece = json!({"type":"prefab","turns":1,"files":[
        {"file":GATE,"id":"classic","weight":3},{"file":second,"id":"lit","weight":2}
    ]});
    graph["structures"][0]["pieces"][0] = piece;
    std::fs::write(root.join(GRAPH_FILE), graph.to_string()).unwrap();
    let game = module(root);
    start(&game, world.clone());
    let saved = call(&game, "world.save", json!({}));
    let pins = &saved["state"]["stamps"];
    assert_eq!(pins["@stamp/classic"], STAMP);
    assert_eq!(pins["@stamp/lit"], variant);
    visit(&game, -1, 6);
    let expected = gate(&game, -1);
    let list = graph["structures"][0]["pieces"][0]["files"]
        .as_array_mut()
        .unwrap();
    list[1]["file"] = json!(renamed);
    list.reverse();
    std::fs::rename(root.join(second), root.join(renamed)).unwrap();
    std::fs::write(root.join(GRAPH_FILE), graph.to_string()).unwrap();
    let editor = module(root);
    let same = preview(&editor, &world);
    assert_eq!(saved["state"]["worldgen"], same["generator"]);
    let selected = same["generation"]["plans"][0]["sources"][0]["key"]
        .as_str()
        .unwrap();
    let (unused, alternate) = if selected == "@stamp/classic" {
        (renamed, STAMP)
    } else {
        assert_eq!(selected, "@stamp/lit");
        (GATE, variant.as_str())
    };
    std::fs::write(root.join(unused), alternate).unwrap();
    let changed = preview(&editor, &world);
    assert_eq!(same["blocks"], changed["blocks"]);
    assert_ne!(same["generator"], changed["generator"]);
    let resumed = module(root);
    start(&resumed, world);
    let mut missing = saved.clone();
    missing["state"]["stamps"]
        .as_object_mut()
        .unwrap()
        .remove("@stamp/lit");
    assert!(resumed.call_json("world.restore", &missing).is_err());
    call(&resumed, "world.restore", saved.clone());
    visit(&resumed, -1, 6);
    assert_eq!(gate(&resumed, -1), expected);
    assert_eq!(call(&resumed, "world.save", json!({})), saved);
}

#[test]
fn stamped_highlands_reseed_the_pinned_sky_and_reject_different_guest_recipes() {
    let (dir, mut settings) = pair();
    let root = dir.path();
    let graph = GRAPH
        .replace("[-1, -4]", "[63, 60]")
        .replace("[5, -4]", "[69, 60]")
        .replace("\"y\": [1, 1]", "\"y\": [514, 514]");
    std::fs::write(root.join(GRAPH_FILE), graph).unwrap();
    settings["preset"] = json!("infinite");
    settings["min_cell"] = json!([0, 0, 0]);
    settings["size"] = json!([512, 3072, 512]);
    settings["stream_center"] = json!([63, 514, 60]);
    settings["packed_terrain"] = json!(true);
    settings["noise"] = json!(["noise foothills scale 112 octaves 3 amplitude 44 seed 11"]);
    let host = module(root);
    start(&host, settings.clone());
    call(&host, "generate", json!({"preset":"infinite","seed":77}));
    let original = [61, 517, 60];
    let opening = [63, 514, 60];
    assert_eq!(block(&host, original), 41);
    assert_eq!(block(&host, opening), 0);
    call(
        &host,
        "set",
        json!({"x":61,"y":517,"z":60,"material":"air"}),
    );
    let saved = call(&host, "world.save", json!({}));
    assert_eq!(saved["state"]["version"], 11);
    assert_eq!(saved["state"]["active_seed"], 77);
    assert!(saved["state"]["worldgen"].is_string());
    let sections = call(&host, "sync.sections", json!({}));
    let mut edited: Value = serde_json::from_str(STAMP).unwrap();
    edited["clear"] = json!([]);
    std::fs::write(root.join(GATE), edited.to_string()).unwrap();
    let changed = module(root);
    start(&changed, settings);
    assert_eq!(block(&changed, opening), 2);
    let before = call(&changed, "world.save", json!({}));
    assert!(changed.call_json("sync.apply", &sections).is_err());
    assert_eq!(call(&changed, "world.save", json!({})), before);
    call(&changed, "world.restore", saved.clone());
    assert_eq!(block(&changed, original), 0);
    assert_eq!(block(&changed, opening), 0);
    assert_eq!(block(&changed, [65, 517, 60]), 43);
    assert_eq!(call(&changed, "world.save", json!({})), saved);
}

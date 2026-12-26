//! Editing a world's terrain from the editor: a `.blockgen` draft previews
//! exactly what Play then builds, undo and layout-only edits keep the same
//! generator, and worlds reaching below zero preview and save like any other.
use blockloom_plugin_api::manifest::Capability;
use blockloom_plugin_host::{native::NativeModule, services::HostServices};
use serde_json::{Value, json};
#[path = "edit_terrain/grove.rs"]
mod grove;
#[path = "edit_terrain/sources.rs"]
mod sources;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

const ID: &str = "com.blockworked.voxel";
const GRAPH: &str = "assets/worlds/survival.blockgen";
/// A seed whose sample window is part meadow, part dunes.
const SEED: i64 = 14;
const MEADOW_HILLS: &str = r#"{"type": "import", "name": "hills"}, 6]"#;

fn sample() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("samples/mini-survival")
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A copy of the mini-survival sample that the test may edit.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy(&sample(), dir.path());
    dir
}

fn module(assets: &Path) -> NativeModule {
    unsafe {
        NativeModule::from_entry(
            blockloom_voxel::blockloom_plugin_entry_v1,
            BTreeSet::from([Capability::ProjectStorage]),
            HostServices::new("0.0.1")
                .with_assets(assets.to_path_buf())
                .for_plugin(ID),
        )
    }
    .unwrap()
}

fn call(m: &NativeModule, op: &str, args: Value) -> Value {
    m.call_json(op, &args)
        .unwrap_or_else(|e| panic!("{op}: {e:?}"))
}

fn settings(extra: Value) -> Value {
    let text = std::fs::read_to_string(sample().join("world.json")).unwrap();
    let mut settings: Value = serde_json::from_str(&text).unwrap();
    for (key, value) in extra.as_object().unwrap() {
        settings[key] = value.clone();
    }
    settings
}

fn start(m: &NativeModule, settings: Value) {
    let started = call(
        m,
        "world.start",
        json!({"resources":[{"type_id":"world","payload":settings}]}),
    );
    let errors: Vec<_> = started["effects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["effect"] == "error")
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

fn id_of(m: &NativeModule, name: &str) -> i64 {
    call(m, "blocks", json!({}))["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["name"] == name)
        .unwrap_or_else(|| panic!("no block {name}"))["id"]
        .as_i64()
        .unwrap()
}

fn map(m: &NativeModule, args: Value) -> Value {
    let mut args = args;
    args["view"] = "map".into();
    for (key, value) in [("x0", 0), ("x1", 96), ("z0", 0), ("z1", 96)] {
        if args[key].is_null() {
            args[key] = value.into();
        }
    }
    call(m, "worldgen.preview", args)
}

fn ints(answer: &Value, key: &str) -> Vec<i64> {
    answer[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap())
        .collect()
}

#[test]
fn a_terrain_edit_previews_what_play_builds_and_undo_puts_it_back() {
    let dir = project();
    let file = dir.path().join(GRAPH);
    let saved = std::fs::read_to_string(&file).unwrap();
    assert_eq!(saved.matches(MEADOW_HILLS).count(), 1, "the meadow hills");
    let draft = saved.replace(MEADOW_HILLS, &MEADOW_HILLS.replace("6]", "12]"));

    let m = module(dir.path());
    start(&m, settings(json!({"seed": SEED})));
    let before = map(&m, json!({"token": 1}));
    let preview = map(&m, json!({"text": draft, "token": 2}));
    assert_eq!(before["token"], 1);
    assert_eq!(preview["token"], 2);
    assert_ne!(before["generator"], preview["generator"]);
    let (old, new) = (ints(&before, "heights"), ints(&preview, "heights"));
    assert!(
        old.iter().zip(&new).any(|(a, b)| a != b),
        "taller meadow hills change the land"
    );

    // The answer carries a picture the editor draws as it comes.
    let picture = &preview["picture"];
    assert_eq!(picture["sampling"], "nearest");
    assert_eq!(
        (picture["width"].as_i64(), picture["height"].as_i64()),
        (Some(96), Some(96))
    );
    let rgb = picture["rgb"].as_str().unwrap();
    assert_eq!(rgb.len(), 96 * 96 * 6);
    assert!(rgb.bytes().all(|b| b.is_ascii_hexdigit()));

    // The editor has no running world: it passes the project's world
    // resource, and the preview is the same.
    let editor = module(dir.path());
    let project =
        json!({"resources":[{"type_id":"world","payload":settings(json!({"seed": SEED}))}]});
    let unstarted = map(&editor, json!({"text": draft, "$project": project}));
    assert_eq!(unstarted["generator"], preview["generator"]);
    assert_eq!(unstarted["picture"], preview["picture"]);
    assert!(
        editor
            .call_json("worldgen.preview", &json!({"view": "map"}))
            .is_err()
    );

    // Deep in the dunes, away from any meadow blend, nothing moves.
    let sand = id_of(&m, "sand");
    let water = id_of(&m, "water");
    let tops = ints(&before, "blocks");
    let dune = |x: i64, z: i64| {
        let top = tops[(z * 96 + x) as usize];
        top == sand || top == water
    };
    let mut desert = 0;
    for z in 0..96i64 {
        for x in 0..96i64 {
            let near = (z - 9..=z + 9)
                .flat_map(|nz| (x - 9..=x + 9).map(move |nx| (nx, nz)))
                .filter(|(nx, nz)| (0..96).contains(nx) && (0..96).contains(nz));
            if tops[(z * 96 + x) as usize] == sand && near.into_iter().all(|(nx, nz)| dune(nx, nz))
            {
                desert += 1;
                let at = (z * 96 + x) as usize;
                assert_eq!(old[at], new[at], "dune column {x},{z} moved");
            }
        }
    }
    assert!(desert > 0, "the sample shows some desert");

    // Save the draft and Play it: every column matches the preview.
    std::fs::write(&file, &draft).unwrap();
    let play = module(dir.path());
    start(&play, settings(json!({"seed": SEED})));
    let blocks = ints(&preview, "blocks");
    for z in 0..96 {
        for x in 0..96 {
            let at = (z * 96 + x) as usize;
            let top = call(&play, "height", json!({"x": x, "z": z}))["height"]
                .as_i64()
                .unwrap();
            assert_eq!(top, new[at], "height at {x},{z}");
            let block = call(&play, "get", json!({"x": x, "y": top, "z": z}))["material"]
                .as_i64()
                .unwrap();
            assert_eq!(block, blocks[at], "top block at {x},{z}");
        }
    }
    // Reopened from the file, the saved draft is the same generator.
    let reopened = map(&play, json!({}));
    assert_eq!(reopened["generator"], preview["generator"]);
    assert_eq!(ints(&reopened, "heights"), new);
    let named = map(&m, json!({"file": GRAPH}));
    assert_eq!(named["generator"], preview["generator"]);

    // Undo writes the old text back: the old generator and the old land.
    std::fs::write(&file, &saved).unwrap();
    let undone = map(&play, json!({}));
    assert_eq!(undone["generator"], before["generator"]);
    assert_eq!(ints(&undone, "heights"), old);
    assert_eq!(ints(&undone, "blocks"), tops);

    // A reformat that changes only layout is the same generator.
    let parsed: Value = serde_json::from_str(&saved).unwrap();
    for layout in [
        serde_json::to_string(&parsed).unwrap(),
        serde_json::to_string_pretty(&parsed).unwrap(),
    ] {
        assert_ne!(layout, saved);
        let same = map(&m, json!({"text": layout}));
        assert_eq!(same["generator"], before["generator"]);
    }
}

#[test]
fn a_world_below_zero_previews_slices_and_saves_its_cells() {
    let dir = project();
    let m = module(dir.path());
    start(
        &m,
        settings(json!({"size": [64, 128, 64], "min_cell": [0, -64, 0]})),
    );
    let stone = id_of(&m, "stone");

    // A slice through rock under zero shows what Play holds there.
    let slice = call(
        &m,
        "worldgen.preview",
        json!({"view": "slice", "x0": 0, "x1": 64, "y0": -64, "y1": 64, "z": 10}),
    );
    assert_eq!(slice["origin"], json!([0, 63, 10]));
    let blocks = ints(&slice, "blocks");
    for (row, y) in (-64..64).rev().enumerate() {
        for x in 0..64 {
            let held = call(&m, "get", json!({"x": x, "y": y, "z": 10}))["material"]
                .as_i64()
                .unwrap();
            assert_eq!(blocks[row * 64 + x as usize], held, "cell {x},{y},10");
        }
    }
    assert!(blocks.contains(&stone), "rock below zero");

    // The land above zero is the land of the same world without the depth.
    let shallow = module(dir.path());
    start(&shallow, settings(json!({"size": [64, 48, 64]})));
    let window = json!({"x1": 64, "z1": 64});
    assert_eq!(
        ints(&map(&m, window.clone()), "heights"),
        ints(&map(&shallow, window), "heights")
    );

    // A cell dug below zero survives a save.
    let deep = json!({"x": 20, "y": -40, "z": 20});
    assert_eq!(call(&m, "get", deep.clone())["material"], stone);
    let mut dig = deep.clone();
    dig["material"] = "air".into();
    call(&m, "set", dig);
    let state = call(&m, "world.save", json!({}));
    let mut fill = deep.clone();
    fill["material"] = "stone".into();
    call(&m, "set", fill);
    call(&m, "world.restore", state);
    assert_eq!(call(&m, "get", deep)["material"], 0);
}

#[test]
fn saves_and_lan_guests_keep_to_the_graph_that_made_them() {
    let dir = project();
    let file = dir.path().join(GRAPH);
    let saved = std::fs::read_to_string(&file).unwrap();
    let small = settings(json!({"size": [32, 48, 32]}));
    let host = module(dir.path());
    start(&host, small.clone());
    let state = call(&host, "world.save", json!({}));
    assert!(state["state"]["worldgen"].is_string());
    let sections = call(&host, "sync.sections", json!({}));

    // The same graph takes the save and the host's sections.
    let same = module(dir.path());
    start(&same, small.clone());
    call(&same, "world.restore", state.clone());
    call(&same, "sync.apply", sections.clone());

    // Another graph refuses both, and keeps its own land.
    std::fs::write(
        &file,
        saved.replace(MEADOW_HILLS, &MEADOW_HILLS.replace("6]", "12]")),
    )
    .unwrap();
    let other = module(dir.path());
    start(&other, small);
    let before = map(&other, json!({"x1": 32, "z1": 32}));
    // The native host keeps only the status; the wording is checked in the
    // plugin's own tests.
    assert!(other.call_json("world.restore", &state).is_err());
    assert!(other.call_json("sync.apply", &sections).is_err());
    assert_eq!(
        ints(&map(&other, json!({"x1": 32, "z1": 32})), "heights"),
        ints(&before, "heights")
    );
}

#[test]
fn the_editor_sets_one_value_at_a_time_and_keeps_the_rest_of_the_file() {
    let dir = project();
    let saved = std::fs::read_to_string(dir.path().join(GRAPH)).unwrap();
    let editor = module(dir.path());
    let project =
        json!({"resources":[{"type_id":"world","payload":settings(json!({"seed": SEED}))}]});
    let with = |mut args: Value| {
        args["$project"] = project.clone();
        args
    };

    // The saved graph outlines as cards, with the generator Play would use.
    let outline = call(&editor, "worldgen.outline", with(json!({"token": 3})));
    assert_eq!(outline["token"], 3);
    assert_eq!(
        outline["edit"],
        json!({"command": "set_worldgen_value", "expose": "expose_worldgen_value", "file": GRAPH})
    );
    assert_eq!(outline["problem"], Value::Null);
    let shown = map(&editor, with(json!({})));
    assert_eq!(outline["generator"], shown["generator"]);
    let nodes = outline["nodes"].as_array().unwrap();
    // The meadow's hill height is a bare 6 beside an import of hills.
    let six = nodes
        .iter()
        .find(|n| {
            n["literal"] == true
                && n["fields"][0]["value"] == 6
                && n["id"].as_str().unwrap().starts_with("/biomes/0/")
        })
        .expect("the meadow's 6");
    let path = six["id"].as_str().unwrap();

    // Setting it changes those bytes and nothing else, and previews as the
    // same draft typed by hand.
    let set = |text: &str, path: &str, value: &str| {
        call(
            &editor,
            "worldgen.set",
            with(json!({"text": text, "path": path, "value": value})),
        )
    };
    let taller = set(&saved, path, "12");
    let by_hand = saved.replace(MEADOW_HILLS, &MEADOW_HILLS.replace("6]", "12]"));
    assert_eq!(taller["text"], by_hand.as_str());
    assert_eq!(
        taller["generator"],
        map(&editor, with(json!({"text": by_hand})))["generator"]
    );
    assert_ne!(taller["generator"], outline["generator"]);
    // Setting what is there already leaves the file byte for byte.
    let same = set(&saved, path, "6");
    assert_eq!(same["text"], saved.as_str());
    assert_eq!(same["generator"], outline["generator"]);

    // An export feeds every import of it: its scale moves the land.
    let wider = set(&saved, "/exports/hills/scale", "80");
    assert_ne!(wider["generator"], outline["generator"]);
    // The outline counts what each import copies in, and a note at the top
    // changes no cell, so saves made before it still load.
    let hills = outline["exports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "hills")
        .unwrap();
    assert!(hills["imports"].as_u64().unwrap() >= 1);
    assert!(hills["nodes"].as_u64().unwrap() >= hills["imports"].as_u64().unwrap());
    assert_eq!(outline["max_nodes"], 4096);
    let noted = saved.replacen('{', r#"{"note": "second pass", "#, 1);
    let with_note = map(&editor, with(json!({"text": noted})));
    assert_eq!(with_note["generator"], shown["generator"]);

    // A half-done draft still outlines, saying what stops it.
    let import = nodes
        .iter()
        .find(|n| n["type"] == "import" && n["inputs"][0]["from"] == "/exports/hills")
        .unwrap();
    let broken = set(
        &saved,
        &format!("{}/name", import["id"].as_str().unwrap()),
        "gone",
    );
    assert_eq!(broken["generator"], Value::Null);
    assert!(broken["problem"].as_str().unwrap().contains("gone"));
    let card = broken["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == import["id"])
        .unwrap();
    assert_eq!(card["inputs"][0]["missing"], "gone");
    // The catalog's checks name the field and how to fix it.
    let errors = |o: &Value| {
        o["checks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["severity"] == "error")
            .cloned()
            .collect::<Vec<_>>()
    };
    assert!(errors(&outline).is_empty(), "{:?}", outline["checks"]);
    let named = errors(&broken);
    assert_eq!(named.len(), 1, "{named:?}");
    assert_eq!(named[0]["code"], "missing_input");
    assert_eq!(
        named[0]["path"],
        format!("{}/name", import["id"].as_str().unwrap())
    );
    let catalog = call(&editor, "worldgen.catalog", json!({}));
    assert!(
        catalog["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["id"] == "voxel:noise2d" && n["family"] == "density")
    );

    // Only values are set: a card, or a place with nothing in it, is refused.
    let refuse = |path: &str| {
        editor
            .call_json(
                "worldgen.set",
                &with(json!({"text": saved, "path": path, "value": "1"})),
            )
            .is_err()
    };
    assert!(refuse("/exports/hills"));
    assert!(refuse("/no/such/value"));

    // Exposing the 6 as a parameter keeps the cells and the generator, and
    // the parameter's card is wired into where the 6 was.
    let expose = |text: &str, path: &str, name: &str| {
        editor.call_json(
            "worldgen.expose",
            &with(json!({"text": text, "path": path, "name": name})),
        )
    };
    let exposed = expose(&saved, path, "hill_height").unwrap();
    assert_eq!(exposed["generator"], outline["generator"]);
    assert_eq!(exposed["parameters"][0]["name"], "hill_height");
    assert_eq!(exposed["parameters"][0]["value"], 6);
    let text = exposed["text"].as_str().unwrap().to_string();
    assert!(text.contains(r#"{"parameter": "hill_height"}"#));
    let wired = exposed["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|n| n["inputs"].as_array().unwrap())
        .any(|i| i["from"] == "/parameters/hill_height");
    assert!(wired);
    // Its value is the one number to tune: 12 there is the 12 set by hand.
    let tuned = set(&text, "/parameters/hill_height/value", "12");
    assert_eq!(tuned["generator"], taller["generator"]);
    // A value outside the parameter's range says so and doesn't generate.
    let ranged = text.replace(
        r#""hill_height": {"value": 6}"#,
        r#""hill_height": {"value": 6, "max": 10}"#,
    );
    assert_ne!(ranged, text);
    let high = set(&ranged, "/parameters/hill_height/value", "12");
    assert_eq!(high["generator"], Value::Null);
    assert!(high["problem"].as_str().unwrap().contains("outside"));
    // A name in use, a bad name or something that isn't a number is refused.
    assert!(expose(&text, "/exports/hills/scale", "hill_height").is_err());
    assert!(expose(&saved, "/exports/hills/scale", "2wide").is_err());
    assert!(expose(&saved, "/exports/hills/type", "kind").is_err());

    // A preview seed changes only the preview.
    let other = map(&editor, with(json!({"seed": "99"})));
    assert_eq!(other["seed"], 99);
    assert_ne!(other["generator"], shown["generator"]);
    let same_seed = map(&editor, with(json!({"seed": ""})));
    assert_eq!(same_seed["generator"], shown["generator"]);
    assert!(
        editor
            .call_json("worldgen.preview", &with(json!({"seed": "tall"})))
            .is_err()
    );
}

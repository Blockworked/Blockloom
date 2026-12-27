use super::*;

const STAMP: &str = "assets/stamps/arch.blockstamp";

fn call(m: &NativeModule, op: &str, args: Value) -> Value {
    m.call_json(op, &args)
        .unwrap_or_else(|e| panic!("{e}: {:?}", m.take_logs()))
}

fn removed(v: &Value) -> bool {
    v["effects"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|e| e["effect"] == "remove_mesh" && e["name"] == "tools/stamp")
}

fn arch(root: &Path) -> (Value, Value) {
    let scene: Value =
        serde_json::from_str(include_str!("../../samples/signed-dock/arch.json")).unwrap();
    let mut args = start(root);
    let data = &mut args["resources"][0]["payload"];
    data["edits"] = scene["edits"].clone();
    data["min_cell"] = json!([-32, 0, -32]);
    data["size"] = json!([64, 16, 64]);
    fs::create_dir_all(root.join("assets/stamps")).unwrap();
    fs::write(
        root.join(STAMP),
        include_str!("../../samples/signed-dock/arch.blockstamp"),
    )
    .unwrap();
    (args, json!({"selection":scene["selection"]}))
}

fn request(source: Value, mode: &str) -> Value {
    json!({"stamp":source,"x":-1.0,"y":1,"z":0,"turns":1.0,"mode":mode})
}

#[test]
fn capture_asset_and_preview_describe_the_same_arch_and_persist_only_one_placement() {
    let temp = project();
    let root = temp.path();
    let (start, selection) = arch(root);
    let m = native(root);
    call(&m, "world.start", start.clone());
    let save = |m: &NativeModule| call(m, "world.save", json!({}));
    let before = save(&m);
    let doc = call(&m, "capture_stamp", selection);
    let asset = read(&root.join(STAMP));
    assert_eq!(doc["stamp"], asset, "{doc}");
    let preview = |s: Value, mode: &str| call(&m, "preview_stamp", request(s, mode));
    let strict = preview(json!(STAMP), "strict");
    assert_eq!(
        strict["counts"],
        json!({"place":14,"clear":9,"leave":2,"changed":20,"destructive":6,"conflicts":6}),
        "{strict}"
    );
    let blocked = json!({"preview":strict["value"]});
    let info = call(&m, "stamp_info", blocked.clone());
    assert_eq!(
        info["value"]["writes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["conflict"] == true)
            .count(),
        6
    );
    let overlay = call(&m, "show_stamp", blocked.clone());
    let mesh = &overlay["effects"][0];
    assert_eq!(mesh["name"], "tools/stamp");
    assert_eq!(mesh["collider"], false);
    assert_eq!(mesh["body"], Value::Null);
    assert_eq!(save(&m), before);
    let rejected = call(&m, "place_stamp", blocked);
    assert_eq!(rejected["status"], "occupied");
    assert_eq!(rejected["undo"], Value::Null);
    assert!(removed(&rejected));
    assert_eq!(save(&m), before);
    let live = preview(doc["value"].clone(), "replace");
    let planned = preview(json!(STAMP), "replace");
    assert_eq!(live["writes"], planned["writes"]);
    assert_eq!(live["counts"], planned["counts"]);
    let put = json!({"preview":planned["value"]});
    let ready = call(&m, "show_stamp", put.clone());
    assert_eq!(ready["status"], "ready");
    assert_ne!(ready["effects"][0]["positions"], mesh["positions"]);
    let path = root.join(STAMP);
    let bytes = fs::read(&path).unwrap();
    fs::write(&path, asset.to_string()).unwrap();
    let stale = call(&m, "place_stamp", put.clone());
    assert_eq!(stale["status"], "stale");
    assert!(removed(&stale));
    assert_eq!(save(&m), before);
    fs::write(&path, &bytes).unwrap();
    let result = call(&m, "place_stamp", put);
    assert_eq!(result["status"], "accepted", "{result}");
    assert_eq!(result["changed"], 20);
    let after = save(&m);
    let saved = root.join("native").join(ID).join("voxel/world.json");
    let auto = fs::read(&saved).unwrap();
    for (action, state) in [("undo", &before), ("redo", &after)] {
        let receipt = call(&m, "edit_history", json!({"direction":action}));
        assert_eq!(receipt["status"], "accepted", "{receipt}");
        assert_eq!(&save(&m), state);
    }
    assert_eq!(fs::read(&saved).unwrap(), auto);
    let equal = preview(json!(STAMP), "strict");
    assert_eq!(equal["status"], "no_change", "{equal}");
    let post = json!({"preview":equal["value"]});
    call(&m, "show_stamp", post.clone());
    assert!(removed(&call(&m, "world.stop", json!({}))));
    drop(m);
    fs::remove_file(&path).unwrap();
    let loaded = native(root);
    call(&loaded, "world.start", start);
    assert_eq!(save(&loaded), after);
    assert_eq!(
        call(&loaded, "preview_stamp", request(json!(STAMP), "replace"))["status"],
        "rejected"
    );
    let at = |x: i32, y: i32| call(&loaded, "get", json!({"x":x,"y":y,"z":0}));
    for (x, y, shape) in [
        (-3, 4, "dock:corner west"),
        (1, 4, "dock:corner east"),
        (-2, 5, "dock:roof east"),
        (0, 5, "dock:roof west"),
        (-1, 4, "stair north"),
    ] {
        assert_eq!(at(x, y)["shape"], shape);
    }
    assert_ne!(at(-1, 5)["material"], 0);
    for x in [-3, 1] {
        assert_eq!(at(x, 5)["material"], at(-1, 5)["material"]);
    }
    for x in -2..=0 {
        for y in 1..=3 {
            assert_eq!(at(x, y)["material"], 0);
        }
    }
    assert_eq!(save(&loaded), after);
}

#[test]
fn ordinary_edits_and_hiding_retire_the_outline_without_changing_the_undo_stack() {
    let temp = project();
    let root = temp.path();
    let (start, _) = arch(root);
    let m = native(root);
    call(&m, "world.start", start.clone());
    let plan = call(&m, "preview_stamp", request(json!(STAMP), "replace"));
    let p = json!({"preview":plan["value"]});
    let show = || call(&m, "show_stamp", p.clone());
    assert_eq!(show()["status"], "ready");
    assert!(removed(&call(&m, "show_stamp", json!({"preview":""}))));
    assert_eq!(show()["status"], "ready");
    let edit = call(
        &m,
        "edit_batch",
        json!({"ops":[{"op":"place","cell":[-1,3,0],"material":"stone"}]}),
    );
    assert_eq!(edit["status"], "accepted", "{edit}");
    assert!(removed(&edit));
    assert_eq!(show()["status"], "stale");
    let stale = call(&m, "place_stamp", p);
    assert_eq!(stale["status"], "stale");
    assert_eq!(stale["undo"], edit["undo"]);
    assert_eq!(
        call(&m, "edit_history", json!({"direction":"undo"}))["undo"],
        Value::Null
    );
}

fn editor_args(start: &Value) -> Value {
    json!({"$project":start,"file":STAMP,"pivot":[-1.0,1,0],"turns":1,"mode":"replace"})
}

#[test]
fn editor_queries_copy_project_terrain_and_save_exact_independent_lines() {
    let temp = project();
    let root = temp.path();
    let (mut setup, _) = arch(root);
    let data = &mut setup["resources"][0]["payload"];
    data["streamed"] = json!(true);
    data["stream_radius"] = json!(1);
    data["pages_per_tick"] = json!(4);
    data["vertical_radius"] = json!(0);
    data["stream_center"] = json!([-0.5, 2.0, 6.5]);
    let original = setup.clone();
    let m = native(root);
    let take = json!({"$project":setup,"name":"my_gate","from":[-10.0,1,1],"to":[-10,5,5],
        "pivot":[-10,1.0,3],"opening":true,"opening_from":[-10,1,2],"opening_to":[-10,3,4]});
    let saved = call(&m, "editor.capture_stamp", take.clone());
    let value: Value = serde_json::from_str(saved["output"].as_str().unwrap()).unwrap();
    assert_eq!(value, read(&root.join(STAMP)));
    assert_eq!(saved["picture"]["width"], 80);
    assert_eq!(saved["picture"]["height"], 80);
    assert_eq!(saved["picture"]["sampling"], "nearest");
    assert!(
        saved["summary"]
            .as_str()
            .unwrap()
            .contains("Place 14, clear 9, leave 2")
    );
    let mut args = editor_args(&setup);
    args["mode"] = json!("strict");
    let blocked = call(&m, "editor.preview_stamp", args.clone());
    assert!(blocked["output"].is_null());
    assert!(blocked["summary"].as_str().unwrap().contains("Blocked"));
    args["mode"] = json!("replace");
    let result = call(&m, "editor.preview_stamp", args.clone());
    assert_eq!(result, call(&m, "editor.preview_stamp", args.clone()));
    assert_ne!(blocked["picture"], result["picture"]);
    let lines = result["output"].as_array().unwrap();
    assert_eq!(lines.len(), 20, "{lines:?}");
    assert!(lines.contains(&json!("override -1 4 0 wood stair north")));
    assert!(lines.contains(&json!("override -3 4 0 corner[facing=west]")));
    assert!(lines.contains(&json!("override -2 5 0 roof[facing=east]")));
    assert_eq!(
        lines
            .iter()
            .filter(|v| v.as_str().unwrap().ends_with(" air"))
            .count(),
        6
    );
    assert!(!root.join("native").exists());
    setup["resources"][0]["payload"]["edits"]
        .as_array_mut()
        .unwrap()
        .extend_from_slice(lines);
    let no_change = call(&m, "editor.preview_stamp", editor_args(&setup));
    assert!(no_change["output"].is_null());
    assert!(
        no_change["summary"]
            .as_str()
            .unwrap()
            .contains("already match")
    );
    call(&m, "world.start", original.clone());
    let frame = call(&m, "preview_stamp", request(json!(STAMP), "replace"));
    assert_eq!(frame["status"], "ready", "{frame}");
    let receipt = call(&m, "place_stamp", json!({"preview":frame["value"]}));
    assert_eq!(receipt["changed"], 20, "{receipt}");
    let runtime = call(&m, "world.save", json!({}));
    assert_eq!(result, call(&m, "editor.preview_stamp", args));
    assert_eq!(saved, call(&m, "editor.capture_stamp", take));
    assert_eq!(runtime, call(&m, "world.save", json!({})));
    call(&m, "world.stop", json!({}));
    fs::remove_file(root.join(STAMP)).unwrap();
    let other = native(root);
    setup["resources"][0]["payload"]["save_slot"] = json!("authored");
    call(&other, "world.start", setup);
    let replayed = call(&other, "world.save", json!({}));
    assert_eq!(replayed["state"]["grid"], runtime["state"]["grid"]);
    assert!(runtime["state"]["grid"].is_object());
}

#[test]
fn editor_queries_reject_bad_coordinates_and_placements_that_cannot_be_replayed() {
    let tmp = project();
    let root = tmp.path();
    let (mut s, _) = arch(root);
    let m = native(root);
    let mut selection = json!({"$project":s,"from":[-10,1,1],"to":[-10,5,5],"pivot":[-10,1,3]});
    for invalid in [
        json!([0.01, 2, 3]),
        json!([2147483648_i64, 0, 0]),
        json!([0, 0]),
        json!("test"),
    ] {
        selection["pivot"] = invalid;
        assert!(m.call_json("editor.capture_stamp", &selection).is_err());
    }
    for file in [
        "assets/../a.blockstamp",
        "assets/blocks/dock.blockset",
        "../stamps/a.blockstamp",
    ] {
        let mut args = editor_args(&s);
        args["file"] = json!(file);
        assert!(m.call_json("editor.preview_stamp", &args).is_err());
    }
    s["resources"][0]["payload"]["edits"]
        .as_array_mut()
        .unwrap()
        .resize(4090, json!("set -10 1 1 stone"));
    m.take_logs();
    assert!(
        m.call_json("editor.preview_stamp", &editor_args(&s))
            .is_err()
    );
    let messages = m.take_logs();
    assert!(
        messages
            .iter()
            .any(|(_, m)| m.contains("Too many saved edits")),
        "{messages:?}"
    );
    assert!(!root.join("native").exists());
}

#[test]
fn portable_and_native_agree_on_generated_claims_and_an_edited_checkpoint() {
    let temp = project();
    let root = temp.path();
    let graph = "assets/worlds/gate.blockgen";
    let gate = "assets/stamps/gate.blockstamp";
    for (file, contents) in [
        (
            graph,
            include_str!("../../samples/signed-dock/gate.blockgen"),
        ),
        (
            gate,
            include_str!("../../samples/signed-dock/gate.blockstamp"),
        ),
    ] {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }
    let Some(mut guest) = portable(root) else {
        return;
    };
    let native = native(root);
    let mut both = |op: &str, args: Value| {
        let answer = call(&native, op, args.clone());
        let other = guest
            .call_json(op, &args)
            .unwrap_or_else(|e| panic!("{op}: {e}"));
        assert_eq!(answer, other, "{op}");
        answer
    };
    let settings = json!({
        "seed":7,"preset":"graph","worldgen_file":graph,"block_set":"assets/blocks/dock.blockset",
        "min_cell":[-32,0,-32],"size":[64,32,32],"streamed":true,"stream_center":[-1.,2.,-4.],
        "stream_radius":1,"vertical_radius":0,"lighting":false,"ticks":false,"pages_per_tick":1
    });
    let start = json!({"resources":[{"type_id":"world","payload":settings}]});
    let preview = both(
        "worldgen.preview",
        json!({
            "$project":start,"view":"slice","x0":-4,"x1":9,"y0":0,"y1":7,"z":-4
        }),
    );
    assert_eq!(preview["generation"]["plans"][0]["cleared"], 9);
    both("world.start", start);
    for _ in 0..8 {
        if both("stream", json!({"x":-1,"y":2,"z":-4}))["pending"] == 0 {
            break;
        }
    }
    let corner = json!({"x":-3,"y":4,"z":-4});
    assert_eq!(both("get", corner.clone())["material"], 41);
    let receipt = both(
        "edit_batch",
        json!({"ops":[{"op":"remove","cell":[-3,4,-4]}]}),
    );
    assert_eq!(receipt["status"], "accepted");
    let save = both("world.save", json!({}));
    assert_eq!(save["state"]["version"], 11);
    assert_eq!(save["state"]["worldgen"], preview["generator"]);
    both("world.restore", save.clone());
    assert_eq!(both("world.save", json!({})), save);
    assert_eq!(both("get", corner)["material"], 0);
}

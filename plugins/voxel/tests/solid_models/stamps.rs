use super::*;

const STAMP: &str = "assets/stamps/arch.blockstamp";

fn call(m: &NativeModule, op: &str, args: Value) -> Value {
    m.call_json(op, &args).unwrap()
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

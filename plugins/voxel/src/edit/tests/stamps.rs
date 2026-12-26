use super::*;

fn query(w: &mut World, op: &str, args: Value) -> Value {
    w.stamp(op, args, |p| panic!("unexpected asset read {p}"))
}

fn arch() -> Value {
    let mut source = dock(true);
    let south = source.registry.state_id("corner[facing=south]").unwrap();
    for (cell, id) in [
        ([-8, 1, 1], 1),
        ([-8, 1, 3], south),
        ([-8, 3, 2], 5),
        ([-8, 2, 2], 50),
    ] {
        assert!(source.grid.set(cell, id));
    }
    source.grid.reshape_named([-8, 3, 2], "stair east").unwrap();
    let before = source.checkpoint();
    let capture = query(
        &mut source,
        "capture_stamp",
        json!({"selection":{
            "from":[-8,1,1],"to":[-8,3,3],"pivot":[-8,1,2],"clear":[[-8,1,2]],"leave":[[-8,2,2]]
        }}),
    );
    assert_eq!(capture["status"], "captured", "{capture}");
    assert_eq!(source.checkpoint(), before);
    assert_eq!(capture["stamp"]["pivot"], json!([0, 0, 1]));
    assert_eq!(capture["stamp"]["place"].as_array().unwrap().len(), 3);
    assert_eq!(capture["stamp"]["clear"], json!([[0, 0, 1]]));
    capture["stamp"].clone()
}

fn placement(stamp: Value) -> Value {
    json!({"stamp":stamp,"x":0,"y":2,"z":8,"turns":1,"mode":"strict"})
}

fn put(w: &mut World, p: &Value) -> Value {
    query(w, "place_stamp", json!({"preview":p["value"]}))
}

fn hill() -> World {
    let mut settings = dock(true).settings;
    settings.blocks[0] = settings.blocks[0].replace("\"id\": 40", "\"id\": 90");
    let mut w = World::new(&settings).unwrap();
    w.generate("empty", 0).unwrap();
    w.regions.active = true;
    for page in [[-1, 0, 0], [0; 3]] {
        w.grid.load_page(page);
        w.visible.insert(page);
    }
    for at in [[-1, 4, 8], [0, 2, 8], [1, 2, 8]] {
        assert!(w.grid.set(at, 2));
    }
    w.grid.take_dirty_tiles();
    w.pending.clear();
    w
}

#[test]
fn rotated_stamp_remaps_states_and_matches_a_manual_stroke_across_the_seam() {
    let mut w = hill();
    let before = w.checkpoint();
    let mut args = placement(arch());
    let proposal = query(&mut w, "preview_stamp", args.clone());
    assert_eq!(proposal["status"], "occupied", "{proposal}");
    assert_eq!(
        proposal["counts"],
        json!({"place":3,"clear":1,"leave":5,"changed":4,"destructive":2,"conflicts":2})
    );
    assert_eq!(proposal["destructive"], json!([[0, 2, 8], [1, 2, 8]]));
    assert_eq!(put(&mut w, &proposal)["status"], "occupied");
    assert!(w.history.undo.is_empty());
    assert_eq!(w.checkpoint(), before);
    assert!(w.grid.take_dirty_tiles().is_empty());
    args["mode"] = json!("replace");
    let ready = query(&mut w, "preview_stamp", args.clone());
    assert_eq!(ready["status"], "ready", "{ready}");
    assert_eq!(ready["counts"]["conflicts"], 0);
    assert_eq!(ready["counts"]["destructive"], 2);
    assert_eq!(w.checkpoint(), before);
    let result = accepted(put(&mut w, &ready));
    assert_eq!(result["tiles"], ready["tiles"]);
    assert_eq!(result["bounds"], ready["bounds"]);
    assert_eq!(result["changed"], ready["counts"]["changed"]);
    for (i, write) in ready["writes"].as_array().unwrap().iter().enumerate() {
        assert_eq!(write["cell"], result["changes"][i]["cell"]);
        assert_eq!(write["material"], result["changes"][i]["after"]["material"]);
        assert_eq!(write["shape"], result["changes"][i]["after"]["shape"]);
    }
    assert_eq!(w.grid.get([-1, 4, 8]), 2);
    assert_eq!(w.grid.get([0, 2, 8]), 0);
    assert_eq!(w.grid.get([1, 2, 8]), 93);
    assert_eq!(w.grid.shape_name([1, 2, 8]), "dock:corner east");
    assert_eq!(w.grid.shape_name([0, 4, 8]), "stair north");
    let mut manual = hill();
    let by_hand = accepted(stroke(
        &mut manual,
        json!([
            {"op":"set","cell":[-1,2,8],"material":"stone"},
            {"op":"remove","cell":[0,2,8]},
            {"op":"set","cell":[1,2,8],"material":"corner[facing=east]"},
            {"op":"set","cell":[0,4,8],"material":"wood"},
            {"op":"shape","cell":[0,4,8],"shape":"stair north"}
        ]),
    ));
    assert_eq!(result, by_hand);
    assert_eq!(w.pending, manual.pending);
    assert_eq!(w.partial, manual.partial);
    assert_eq!(w.regions.pending(), 2);
    let saved = w.checkpoint();
    assert_eq!(saved, manual.checkpoint());
    let (grid, ..) = decode_checkpoint(&w, saved.clone()).unwrap();
    assert_eq!(json!(grid.snapshot()), saved["grid"]);
    assert_eq!(put(&mut w, &ready)["status"], "stale");
    let same = query(&mut w, "preview_stamp", args);
    assert_eq!(same["status"], "no_change");
    assert_eq!(put(&mut w, &same)["status"], "no_change");
    assert_eq!(w.history.undo.len(), 1);
    accepted(history(&mut w, "undo"));
    assert_eq!(w.checkpoint(), before);
    accepted(history(&mut w, "redo"));
    assert_eq!(w.checkpoint(), saved);
}

#[test]
fn preview_is_recomputed_for_a_changed_file_pose_or_world() {
    let mut w = dock(true);
    let text = arch().to_string();
    let path = "assets/gates/arch.blockstamp";
    let intent = placement(json!(path));
    let ready = w.stamp("preview_stamp", intent.clone(), |p| {
        assert_eq!(p, path);
        Ok(text.clone())
    });
    assert_eq!(ready["status"], "ready", "{ready}");
    let commit = json!({"preview":ready["value"]});
    let original = w.checkpoint();
    let changed = w.stamp("place_stamp", commit.clone(), |_| Ok(format!("{text}\n")));
    assert_eq!(changed["status"], "stale");
    let missing = w.stamp("place_stamp", commit.clone(), |_| Err("gone".into()));
    assert_eq!(missing["status"], "rejected");
    for (key, value) in [
        ("x", json!(1)),
        ("turns", json!(2)),
        ("mode", json!("replace")),
    ] {
        let mut other: Value =
            blockloom_plugin_sdk::serde_json::from_str(ready["value"].as_str().unwrap()).unwrap();
        other["request"][key] = value;
        assert_eq!(
            w.stamp(
                "place_stamp",
                json!({"preview":other}),
                |_| Ok(text.clone())
            )["status"],
            "stale"
        );
    }
    w.grid.retain_pages(&BTreeSet::from([[0; 3]]));
    let unloaded = w.stamp("place_stamp", commit.clone(), |_| Ok(text.clone()));
    assert_eq!(unloaded["status"], "unloaded");
    assert!(!w.grid.resident_at([-1, 2, 8]));
    assert_eq!(w.checkpoint(), original);
    w.grid.load_page([-1, 0, 0]);
    w.grid.set([1, 2, 8], 2);
    w.grid.set([1, 2, 8], 0);
    assert_eq!(
        w.stamp("place_stamp", commit, |_| panic!("early stale check"))["status"],
        "stale"
    );
    assert!(w.history.undo.is_empty());
    let fresh = w.stamp("preview_stamp", intent, |_| Ok(text.clone()));
    let changed = accepted(
        w.stamp("place_stamp", json!({"preview":fresh["value"]}), |_| {
            Ok(text)
        }),
    );
    assert_eq!(changed["changed"], 3);
}

#[test]
fn replace_rechecks_tint_and_ticks_even_with_no_geometry_revision() {
    let mut w = hill();
    let mut args = placement(arch());
    args["mode"] = json!("replace");
    let ready = query(&mut w, "preview_stamp", args.clone());
    let at = [1, 2, 8];
    w.grid.set_paint_tint(at, Some([12, 13, 14]), None).unwrap();
    let before = w.checkpoint();
    assert_eq!(put(&mut w, &ready)["status"], "protected");
    assert_eq!(w.checkpoint(), before);
    w.grid.set_paint_tint(at, None, None).unwrap();
    w.ticks.put_back(vec![(at, 10)]);
    let before = w.checkpoint();
    assert_eq!(put(&mut w, &ready)["status"], "protected");
    assert_eq!(w.checkpoint(), before);
    assert_eq!(query(&mut w, "preview_stamp", args)["status"], "protected");
    assert!(w.history.undo.is_empty());
}

#[test]
fn capture_refuses_attachments_and_malformed_or_unknown_data() {
    let mut w = dock(true);
    let at = [-1, 2, 1];
    let one = json!({"from":at,"to":at,"pivot":at});
    let grab =
        |w: &mut World, selection: Value| query(w, "capture_stamp", json!({"selection":selection}));
    for selection in [
        one.clone(),
        json!({"from":[i32::MIN,0,0],"to":[i32::MAX,0,0],"pivot":at}),
        json!({"from":[0,0,0],"to":[32,31,0],"pivot":[0,0,0]}),
        json!({"from":at,"to":at,"pivot":[15,0,0]}),
        json!({"from":at,"to":at,"pivot":at,"clear":[at],"leave":[at]}),
        json!({"from":at,"to":at,"pivot":at,"unknown":true}),
    ] {
        assert!(grab(&mut w, selection)["reason"].is_string());
    }
    for id in [20, 50] {
        assert!(w.grid.set(at, id));
        assert_eq!(grab(&mut w, one.clone())["status"], "protected");
    }
    assert!(w.grid.set(at, 1));
    accepted(stroke(
        &mut w,
        json!([
            {"op":"chip","cell":at,"region":[[0,0,0],[4,4,4]]},
            {"op":"embed","cell":at,"region":[[0,0,0],[2,2,2]],"material":"lamp"}
        ]),
    ));
    let before = w.checkpoint();
    assert_eq!(grab(&mut w, one)["status"], "protected");
    let original = arch();
    for patch in 0..8 {
        let mut stamp = original.clone();
        match patch {
            0 => stamp["place"][0]["slot"] = json!(999),
            1 => stamp["clear"][0] = stamp["place"][0]["at"].clone(),
            2 => stamp["place"][0]["at"] = json!([0, 0, i32::MIN]),
            3 => stamp["place"][1]["shape"] = json!("stair east garbage"),
            4 => stamp["palette"]["states"]["1"]["properties"]["facing"] = json!("up"),
            5 => stamp["version"] = json!(2),
            6 => stamp["palette"]["solids"]["dock:corner"]["revision"] = json!(9),
            _ => stamp["size"] = json!([257, 1, 1]),
        }
        let p = query(&mut w, "preview_stamp", placement(stamp));
        assert!(p["reason"].is_string(), "case {patch}: {p}");
    }
    for bad in [
        json!("../stamps/bad.blockstamp"),
        json!("assets/../bad.blockstamp"),
        json!("assets/other.txt"),
    ] {
        assert_eq!(
            query(&mut w, "preview_stamp", placement(bad))["status"],
            "rejected"
        );
    }
    let mut far = placement(original);
    far["x"] = json!(i32::MAX);
    assert_eq!(query(&mut w, "preview_stamp", far)["status"], "rejected");
    assert_eq!(w.checkpoint(), before);
}

#[test]
fn stock_and_declared_turns_share_the_pivot() {
    for (turns, face, shape, at) in [
        (0, "south", "stair east", [0, 2, 9]),
        (1, "east", "stair north", [1, 2, 8]),
        (2, "north", "stair west", [0, 2, 7]),
        (3, "west", "stair south", [-1, 2, 8]),
    ] {
        let mut w = dock(true);
        let mut args = placement(arch());
        args["turns"] = json!(turns as f64);
        let ready = query(&mut w, "preview_stamp", args);
        assert_eq!(ready["status"], "ready", "{ready}");
        accepted(put(&mut w, &ready));
        assert_eq!(w.grid.shape_name(at), format!("dock:corner {face}"));
        assert_eq!(w.grid.shape_name([0, 4, 8]), shape);
    }
}

#[test]
fn identical_cells_still_need_the_previewed_turn_and_source() {
    let mut w = dock(true);
    assert!(w.grid.set([-1, 2, 2], 1));
    let cell = [-1, 2, 2];
    let doc = query(
        &mut w,
        "capture_stamp",
        json!({"selection":{"from":cell,"to":cell,"pivot":cell}}),
    );
    let first = query(&mut w, "preview_stamp", placement(doc["stamp"].clone()));
    let mut other = first.clone();
    other["request"]["turns"] = json!(2);
    let second = query(&mut w, "preview_stamp", other["request"].clone());
    assert_eq!(first["writes"], second["writes"]);
    assert_ne!(first["expected"]["intent"], second["expected"]["intent"]);
    assert_eq!(
        query(&mut w, "place_stamp", json!({"preview":other}))["status"],
        "stale"
    );
    let from = |p: &str| json!({"stamp":p,"x":0,"y":2,"z":8});
    let path = "assets/a.blockstamp";
    let load = |_: &str| Ok(doc["value"].as_str().unwrap().to_owned());
    let mut file = w.stamp("preview_stamp", from(path), load);
    file["request"]["stamp"] = json!("assets/b.blockstamp");
    assert_eq!(
        w.stamp("place_stamp", json!({"preview":file}), load)["status"],
        "stale"
    );
    assert_eq!(w.grid.get([0, 2, 8]), 0);
    assert!(w.history.undo.is_empty());
    accepted(query(&mut w, "place_stamp", json!({"preview":first})));
}

#[test]
fn outline_is_visual_only_faces_outward_and_expires_with_either_page() {
    for retained in [[-1, 0, 0], [0; 3]] {
        let mut w = hill();
        let initial = w.checkpoint();
        let p = query(&mut w, "preview_stamp", placement(arch()));
        let result = query(&mut w, "show_stamp", json!({"preview":p["value"]}));
        assert_eq!(result["status"], "occupied");
        let effect = &result["effects"][0];
        assert_eq!(effect["effect"], "mesh");
        let mesh = crate::unpack(effect);
        mesh.check().unwrap();
        assert!(!mesh.collider);
        assert!(mesh.body.is_none() && mesh.member.is_none());
        assert!(!mesh.indices.is_empty());
        let point = |i: u32| [0, 1, 2].map(|a| mesh.positions[3 * i as usize + a]);
        for tri in mesh.indices.chunks_exact(3) {
            let a = point(tri[0]);
            let diff = |b: [f32; 3]| [0, 1, 2].map(|i| b[i] - a[i]);
            let u = diff(point(tri[1]));
            let v = diff(point(tri[2]));
            let area = (0..3)
                .map(|i| {
                    let (j, k) = ((i + 1) % 3, (i + 2) % 3);
                    mesh.normals[3 * tri[0] as usize + i] * (u[j] * v[k] - u[k] * v[j])
                })
                .sum::<f32>();
            assert!(area > 0.);
        }
        assert!(!w.stamp_outdated());
        assert!(w.history.undo.is_empty() && w.grid.take_dirty_tiles().is_empty());
        assert_eq!(w.checkpoint(), initial);
        w.grid.retain_pages(&[retained].into_iter().collect());
        assert!(w.stamp_outdated());
        let hidden = query(&mut w, "show_stamp", json!({"preview":p["value"]}));
        assert_eq!(hidden["status"], "unloaded");
        assert_eq!(hidden["effects"][0]["effect"], "remove_mesh");
        assert_eq!(hidden["effects"][0]["name"], mesh.name);
        assert!(w.hide_stamp().is_none());
        assert_eq!(w.checkpoint(), initial);
    }
}

#[test]
fn largest_sparse_outline_stays_within_one_mesh_and_one_preview() {
    let mut w = dock(true);
    let mut clear = Vec::new();
    for x in -8..8 {
        for y in 1..=8 {
            for z in 0..8 {
                if (x + y + z) % 2 == 0 {
                    assert!(w.grid.set([x, y, z], 1));
                    clear.push([x + 8, y - 1, z]);
                }
            }
        }
    }
    let asset = json!({"version":1,"size":[16,8,8],"pivot":[8,0,0],"palette":{"states":{},"solids":{}},
        "place":[],"clear":clear});
    let request = json!({"stamp":asset,"x":0,"y":1,"z":0});
    let p = query(&mut w, "preview_stamp", request);
    assert_eq!(p["counts"]["conflicts"], 512, "{}", p["reason"]);
    assert_eq!(p["counts"]["leave"], 512);
    let before = w.checkpoint();
    let result = query(&mut w, "show_stamp", json!({"preview":p["value"]}));
    assert_eq!(result["status"], "occupied");
    assert_eq!(result["effects"].as_array().unwrap().len(), 1);
    let mesh = crate::unpack(&result["effects"][0]);
    mesh.check().unwrap();
    assert_eq!(mesh.vertex_count(), 512 * 6 * 7 * 4);
    assert_eq!(w.checkpoint(), before);
}

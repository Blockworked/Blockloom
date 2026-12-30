use super::items::{self, Add, LISTS};
use super::{Backend, GROUPS, Inspector, Spec, Value, available, checked, json, merge, selected};
use super::{corridor, worldgen};
use blockloom_core::{registry::default_component, scene::Mode};

#[test]
fn inspector_forms_round_trip_every_offered_component_in_both_dimensions() {
    for three in [false, true] {
        let mode = if three { Mode::ThreeD } else { Mode::TwoD };
        for &(tag, _) in GROUPS.iter().flat_map(|g| g.1) {
            if !available(tag, three) {
                continue;
            }
            let raw = json!(
                default_component(tag, mode).unwrap_or_else(|| panic!("no default for {tag}"))
            );
            let spec = Spec::new(tag, three);
            let form = spec.form(&raw);
            // A machine is edited in its own panel.
            if matches!(tag, "Persist" | "Machine") {
                assert!(form.fields.is_empty());
                continue;
            }
            assert!(!form.fields.is_empty(), "{tag}");
            assert_eq!(spec.record(&raw, form.value), raw, "{tag}");
        }
    }
    assert!(!available("Light2d", true));
    assert!(!available("Fracture", false));
}

#[test]
fn normalized_arrays_preserve_other_axes_and_unexposed_depth() {
    let spec = Spec::new("Room", false);
    let room = json!({"component":"Room","room":{"size":[1,7],"depth":11,"camera":true,"stream":false,"blend":2}});
    let mut displayed = spec.display(&room);
    assert_eq!(displayed["size"]["1"], 7);
    displayed["size"]["0"] = json!(-3);
    let value = json!(checked(spec.record(&room, displayed)).unwrap());
    assert_eq!(value["room"]["size"], json!([1., 7.]));
    assert_eq!(value["room"]["depth"], 11.);
    assert!(spec.form(&room).fields.iter().all(|f| f["name"] != "depth"));
}

#[test]
fn queued_volume_override_preserves_a_later_weight_change() {
    let original = json!(default_component("Volume", Mode::ThreeD).unwrap());
    let spec = Spec::new("Volume", true);
    let mut next = spec.display(&original);
    next["overrides"]["exposure"]["on"] = true.into();
    let mut live = original.clone();
    live["volume"]["weight"] = json!(0.35);
    merge(&mut live, &original, &spec.record(&original, next)).unwrap();
    assert_eq!(live["volume"]["weight"], 0.35);
    assert_eq!(live["volume"]["overrides"]["exposure"]["on"], true);
    assert_eq!(
        live["volume"]["overrides"]["exposure"]["value"],
        original["volume"]["overrides"]["exposure"]["value"]
    );
    let mut conflict = original.clone();
    conflict["volume"]["weight"] = json!(0.1);
    assert!(merge(&mut live, &original, &conflict).is_err());
}

#[test]
fn encounter_zone_form_edits_bounds_and_zone_while_preserving_zone_id() {
    let mut raw = json!(default_component("EncounterZone", Mode::ThreeD).unwrap());
    raw["zone_id"] = json!("zone-keep-me");
    let spec = Spec::new("EncounterZone", true);
    let mut displayed = spec.display(&raw);
    assert!(displayed.get("zone_id").is_none());
    displayed["zone"]["label"] = json!("Airlock Alpha");
    displayed["bounds"]["half_extents"]["0"] = json!(6.0);
    let edited = spec.record(&raw, displayed);
    assert_eq!(edited["zone_id"], "zone-keep-me");
    assert_eq!(edited["zone"]["label"], "Airlock Alpha");
    assert_eq!(edited["bounds"]["half_extents"][0], 6.0);
    let checked_val = json!(checked(edited).unwrap());
    assert_eq!(checked_val["zone_id"], "zone-keep-me");
    assert_eq!(checked_val["zone"]["label"], "Airlock Alpha");
}

#[test]
fn component_commands_target_the_actor_and_undo_independently() {
    const CHILD: &str = "BLOCKLOOM_COMPONENTS_TEST";
    let Some(root) = std::env::var_os(CHILD) else {
        let tmp = tempfile::tempdir().unwrap();
        assert!(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap()])
                .env(CHILD, tmp.path())
                .env("HOME", tmp.path())
                .env("BLOCKLOOM_DATA_DIR", tmp.path())
                .status()
                .unwrap()
                .success()
        );
        return;
    };
    let backend = Backend::start(blockloom_app::AppHandle::new(|_| {}));
    let run = |name: &str, args: Value| backend.dispatch(name, args).unwrap();
    run(
        "create_project",
        json!({"name":"Scenery","mode":"TwoD","location":std::path::Path::new(&root)}),
    );
    let state = || run("get_state", json!({}));
    let scope = selected(&state()).unwrap().0;
    let edit = |action: &str, before: Value, after: Value| {
        Inspector::edit_component(
            &backend,
            json!({"scope":scope,"tag":"Light2d","action":action,"before":before,"after":after}),
        )
    };
    let read = || {
        selected(&state())
            .unwrap()
            .1
            .iter()
            .find(|v| v["component"] == "Light2d")
            .cloned()
            .unwrap_or_default()
    };
    edit("add", Value::Null, Value::Null).unwrap();
    let original = read();
    let mut first = original.clone();
    first["light2d"]["intensity"] = json!(2.5);
    edit("edit", original.clone(), first).unwrap();
    let mut second = original.clone();
    second["light2d"]["shadows"] = true.into();
    edit("edit", original, second).unwrap();
    assert_eq!(read()["light2d"]["shadows"], true);
    assert_eq!(read()["light2d"]["intensity"], 2.5);
    run("undo", json!({}));
    assert_eq!(read()["light2d"]["shadows"], false);
    assert_eq!(read()["light2d"]["intensity"], 2.5);
    edit("remove", Value::Null, Value::Null).unwrap();
    assert!(read().is_null());
    run("undo", json!({}));
    assert_eq!(read()["light2d"]["intensity"], 2.5);
    let other = run("add_actor", json!({"name":"Other","shape":"Circle"}));
    run("select_actor", json!({"actorId":other}));
    assert!(edit("add", Value::Null, Value::Null).is_err());
    backend.shutdown();
}

#[test]
fn a_corridor_says_what_it_is_or_what_is_wrong_with_it() {
    let mut value = json!(default_component("Corridor", Mode::ThreeD).unwrap())["corridor"].take();
    assert_eq!(corridor::status(&value), ("Not baked yet.".into(), false));
    value["baked"] = json!({"stats": {"length": 41.26, "triangles": 900}});
    assert_eq!(
        corridor::status(&value),
        ("41.3 m, 900 triangles".into(), false)
    );
    value["baked"]["source"] = json!({});
    assert!(corridor::status(&value).0.contains("wait"));
    value["refused"] = json!({"trouble": {"message": "Too tight: widen it"}});
    let (line, trouble) = corridor::status(&value);
    assert!(trouble && line.ends_with("Too tight: widen it") && line.starts_with("The last good"));
}

#[test]
fn a_generator_says_what_it_grew_and_what_waits() {
    let mut value = json!(default_component("Worldgen", Mode::ThreeD).unwrap())["worldgen"].take();
    assert!(worldgen::status(&value).starts_with("Pick a graph"));
    value["graph"] = "assets/land.blockgen".into();
    assert_eq!(worldgen::status(&value), "Not grown yet.");
    value["grown"] = json!({"seed": 1, "made": [{"key": "a"}, {"key": "b", "yours": true}]});
    assert_eq!(
        worldgen::status(&value),
        "Grown from seed 1, with one thing built on it; 1 more stay as you changed them."
    );
    value["seed"] = 9.into();
    assert!(worldgen::status(&value).ends_with("Seed 9 waits to be grown."));
}

#[test]
fn a_corridors_lists_open_item_by_item_and_write_back_what_they_hold() {
    let valley = {
        let mut c = blockloom_core::corridor::Corridor::starter(Default::default());
        c.source.attachments = blockloom_core::corridor::Preset::Road.attachments();
        c.source.attachments.push(Default::default());
        json!({"component": "Corridor", "corridor": c})
    };
    let own = Spec::new("Corridor", true).form(&valley);
    let shown = serde_json::to_string(&own.fields).unwrap();
    for name in [
        "knots",
        "strips",
        "surfaces",
        "lanes",
        "attachments",
        "joins",
    ] {
        assert!(!shown.contains(&format!("\"name\":\"{name}\"")), "{name}");
    }
    let land = json!(default_component("Worldgen", Mode::ThreeD).unwrap());
    for list in LISTS {
        let holder = match list.path.starts_with("/worldgen/") {
            true => &land,
            false => &valley,
        };
        let mut all = items::items(holder, list).to_vec();
        if let Add::Last(fresh) = list.add {
            all.push(fresh(holder, all.len()));
        }
        assert!(!all.is_empty(), "{}", list.path);
        for item in &all {
            let spec = (list.spec)(holder, item);
            let held = json!({ "item": item });
            let form = spec.form(&held);
            assert_eq!(
                &spec.record(&held, form.value)["item"],
                item,
                "{}",
                list.path
            );
        }
        let next = items::with_items(holder, list, all.clone());
        let next = json!(checked(next).unwrap());
        assert_eq!(items::items(&next, list).len(), all.len(), "{}", list.path);
    }

    // A box's size is three named numbers, and what it's made of is a pick.
    let list = LISTS
        .iter()
        .find(|l| l.path.ends_with("attachments"))
        .unwrap();
    let post = &items::items(&valley, list)[0];
    let spec = (list.spec)(&valley, post);
    let form = spec.form(&json!({ "item": post }));
    let text = serde_json::to_string(&form.fields).unwrap();
    assert!(
        form.value["shape"]["size"]["1"].is_number(),
        "{}",
        form.value
    );
    assert!(
        text.contains("\"type\":\"choice\"") && !text.contains("vec3"),
        "{text}"
    );
}

#[test]
fn a_strips_points_are_lines_of_two_numbers() {
    let mut strip = json!(blockloom_core::corridor::kernel::Strip::default());
    strip["points"] = json!([[-3.0, 0.15f32], [3.0, 0.15f32]]);
    let list = LISTS.iter().find(|l| l.path.ends_with("strips")).unwrap();
    let held = json!({ "item": strip });
    let spec = (list.spec)(&json!({}), &strip);
    let mut shown = spec.display(&held);
    assert_eq!(shown["points"], "-3, 0.15\n3, 0.15");
    shown["points"] = "-3,0.2\n\n 3 , 0.25\n4,1".into();
    let next = spec.record(&held, shown.clone());
    assert_eq!(
        next["item"]["points"],
        json!([[-3.0, 0.2], [3.0, 0.25], [4.0, 1.0]])
    );

    let corridor = json!(default_component("Corridor", Mode::ThreeD).unwrap());
    shown["points"] = "3 and a bit".into();
    let bad = spec.record(&held, shown)["item"].take();
    let refused = checked(items::with_items(&corridor, list, vec![bad])).unwrap_err();
    assert!(refused.contains("check the edited field"), "{refused}");
}

#[test]
fn a_flat_world_can_grow_its_tile_map() {
    assert!(
        super::model::available("Worldgen", false) && super::model::available("Worldgen", true)
    );
    let flat = json!(default_component("Worldgen", Mode::TwoD).unwrap());
    assert_eq!(flat["worldgen"]["form"], "Side");
    let land = json!(default_component("Worldgen", Mode::ThreeD).unwrap());
    assert_eq!(land["worldgen"]["form"], "Terrain");
}

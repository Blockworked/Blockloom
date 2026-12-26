//! Looking at a marker must preserve the game's choice of break events.
use super::*;

fn markers() -> Value {
    json!({
        "preset":"empty","size":[64,8,8],"min_cell":[-32,0,0],
        "lighting":false,
        "blocks":[r#"{"name":"marker","id":40,"entity":{"kind":"sign","slots":0}}"#,
                  r#"{"name":"locker","id":41,"entity":{"kind":"chest","slots":2,"stack":4}}"#],
        "edits":["fill -1 1 1 0 1 1 marker","fill 1 1 1 2 1 1 locker"]
    })
}

fn setup() -> NativeModule {
    let m = module();
    m.call_json("world.start", &resources(markers())(ID))
        .unwrap();
    m.call_json(
        "add_items",
        &json!({"x":2,"y":1,"z":1,"item":"apple","count":1}),
    )
    .unwrap();
    m.call_json("set", &json!({"x":2,"y":1,"z":1,"material":"air"}))
        .unwrap();
    m
}

fn events(m: &NativeModule, x: i32) -> Vec<Value> {
    let answer = m
        .call_json("set", &json!({"x":x,"y":1,"z":1,"material":"air"}))
        .unwrap();
    assert_eq!(answer["changed"], 1);
    answer["effects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["name"] == "entity_broken")
        .map(|e| e["args"].clone())
        .collect()
}

fn count(m: &NativeModule) -> u64 {
    m.call_json("ticks", &json!({})).unwrap()["entities"]
        .as_u64()
        .unwrap()
}

fn last(m: &NativeModule) -> Value {
    m.call_json("last_broken_entity", &json!({})).unwrap()["entity"].clone()
}

fn saved(m: &NativeModule) -> Value {
    m.call_json("world.save", &json!({})).unwrap()
}

fn inspect(m: &NativeModule, x: i32) -> Value {
    m.call_json("inspect_block_entity", &json!({"x":x,"y":1,"z":1}))
        .unwrap()["value"]
        .clone()
}

#[test]
fn inspect_marker_and_locker_matches_portable_before_and_after_a_write() {
    let Some(wasm) = build_wasm() else {
        return;
    };
    let mut guest = portable(
        &wasm,
        &PortableEntry {
            module: "portable/voxel.wasm".into(),
            memory_limit_mib: 256,
            call_limit_ms: 10000,
        },
    );
    let host = module();
    for (op, args) in [
        ("world.start", resources(markers())(ID)),
        ("inspect_block_entity", json!({"x":-1,"y":1,"z":1})),
        ("inspect_block_entity", json!({"x":1,"y":1,"z":1})),
        ("world.save", json!({})),
        (
            "set_block_data",
            json!({"x":1,"y":1,"z":1,"key":"label","value":"Pier"}),
        ),
        (
            "add_items",
            json!({"x":1,"y":1,"z":1,"item":"rope","count":6}),
        ),
        ("inspect_block_entity", json!({"x":1,"y":1,"z":1})),
        ("set", json!({"x":-1,"y":1,"z":1,"material":"air"})),
        ("set", json!({"x":1,"y":1,"z":1,"material":"air"})),
        ("last_broken_entity", json!({})),
        ("world.save", json!({})),
    ] {
        let a = host.call_json(op, &args).unwrap();
        let b = guest.call_json(op, &args).unwrap();
        assert!(a == b, "{op}");
    }
}

#[test]
fn inspecting_twins_preserves_the_save_and_the_prior_break() {
    let m = setup();
    let before = saved(&m);
    let prior = last(&m);
    for _ in 0..2 {
        assert_eq!(
            inspect(&m, -1),
            json!({"kind":"sign","items":[],"data":{},"contents":""})
        );
    }
    assert!(
        m.call_json("inspect_block_entity", &json!({"x":2,"y":1,"z":1}))
            .is_err()
    );
    assert_eq!(count(&m), 0);
    assert_eq!(saved(&m), before);
    for x in [-1, 0] {
        assert!(events(&m, x).is_empty());
        assert_eq!(last(&m), prior);
    }
}

#[test]
fn a_label_and_multiple_stacks_survive_a_read_before_breaking() {
    let m = setup();
    assert_eq!(inspect(&m, 1)["items"], json!([null, null]));
    m.call_json(
        "set_block_data",
        &json!({"x":1,"y":1,"z":1,"key":"label","value":"Pier"}),
    )
    .unwrap();
    m.call_json(
        "add_items",
        &json!({"x":1,"y":1,"z":1,"item":"rope","count":6}),
    )
    .unwrap();
    let snapshot = inspect(&m, 1);
    assert_eq!(
        snapshot["items"],
        json!([{"item":"rope","count":4},{"item":"rope","count":2}])
    );
    assert_eq!(snapshot["data"]["label"], "Pier");
    let save = saved(&m);
    let other = setup();
    other.call_json("world.restore", &save).unwrap();
    assert_eq!(inspect(&other, 1), snapshot);
    assert_eq!(saved(&other), save);
    assert_eq!(
        events(&other, 1),
        [json!(["chest", 1, 1, 1, "rope x4, rope x2"])]
    );
    assert_eq!(last(&other)["data"], snapshot["data"]);
    assert_eq!(last(&other)["items"], snapshot["items"]);
}

#[test]
fn hosted_inspection_has_a_typed_label_without_seeding_the_entity() {
    let mut world = hosted(CodeModule::Native(module()));
    world.start(&resources(markers()));
    let args = [json!(-1), json!(1), json!(1)];
    let read = |w: &mut WorldPlugins| {
        let result = w.read(ID, "inspect_block_entity", &args, "reader").unwrap();
        assert!(
            w.returns(ID, "inspect_block_entity")
                .unwrap()
                .check_value(&result)
                .is_empty()
        );
        result
    };
    assert_eq!(read(&mut world)["kind"], "sign");
    assert_eq!(world.query(ID, "ticks", &json!({})).unwrap()["entities"], 0);
    world.run_block(
        ID,
        "set_block_data",
        &[json!("label"), json!(-1), json!(1), json!(1), json!("Pier")],
        "writer",
    );
    assert_eq!(read(&mut world)["data"]["label"], "Pier");
}

#[test]
fn legacy_observations_reserve_one_record_and_one_break_event() {
    for route in [
        None,
        Some("block_entity"),
        Some("block_data"),
        Some("item_count"),
    ] {
        let m = setup();
        let before = saved(&m);
        let prior = last(&m);
        assert_eq!(prior["contents"], "apple x1");
        assert_eq!(count(&m), 0);
        if let Some(op) = route {
            for _ in 0..2 {
                m.call_json(
                    op,
                    &json!({"x":-1,"y":1,"z":1,"key":"label","item":"apple"}),
                )
                .unwrap();
            }
            assert_eq!(count(&m), 1);
            assert_ne!(saved(&m)["state"]["entities"], before["state"]["entities"]);
            assert_eq!(events(&m, -1), [json!(["sign", -1, 1, 1, ""])]);
            assert_eq!(last(&m)["kind"], "sign");
        } else {
            assert!(events(&m, -1).is_empty());
            assert_eq!(last(&m), prior);
        }
        let after = last(&m);
        assert!(events(&m, 0).is_empty());
        assert_eq!(last(&m), after);
        assert_eq!(count(&m), 0);
    }
}

//! Multiplayer section sync: a guest's copy laid from the host's sections
//! ends up cell for cell what the host has.
use blockloom_plugin_api::manifest::Capability;
use blockloom_plugin_host::{native::NativeModule, services::HostServices};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[path = "sync/motion.rs"]
mod motion;

fn module() -> NativeModule {
    unsafe {
        NativeModule::from_entry(
            blockloom_voxel::blockloom_plugin_entry_v1,
            BTreeSet::from([Capability::ProjectStorage]),
            HostServices::new("0.0.1").for_plugin("com.blockworked.voxel"),
        )
    }
    .unwrap()
}

fn call(m: &NativeModule, op: &str, args: Value) -> Value {
    m.call_json(op, &args)
        .unwrap_or_else(|e| panic!("{op}: {e:?}"))
}

fn start(settings: &Value) -> NativeModule {
    let m = module();
    call(
        &m,
        "world.start",
        json!({"resources":[{"type_id":"world","payload":settings}]}),
    );
    m
}

fn get(m: &NativeModule, c: [i32; 3]) -> (i64, Value) {
    let cell = json!({"x":c[0],"y":c[1],"z":c[2]});
    let answer = call(m, "get", cell);
    (
        answer["material"].as_i64().unwrap(),
        answer["shape"].clone(),
    )
}

/// Every cell of both worlds agrees.
fn same(host: &NativeModule, guest: &NativeModule, size: [i32; 3]) {
    for x in 0..size[0] {
        for y in 0..size[1] {
            for z in 0..size[2] {
                assert_eq!(
                    get(host, [x, y, z]),
                    get(guest, [x, y, z]),
                    "at {x} {y} {z}"
                );
            }
        }
    }
}

fn sync(host: &NativeModule, guest: &NativeModule, since: u64, generation: Option<u64>) -> Value {
    let mut args = json!({"since":since});
    if let Some(g) = generation {
        args["generation"] = json!(g);
    }
    let sent = call(host, "sync.sections", args);
    let applied = call(
        guest,
        "sync.apply",
        json!({"identity":sent["identity"],"sections":sent["sections"]}),
    );
    assert!(
        !applied["effects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["effect"] == "error"),
        "{applied}"
    );
    sent
}

#[test]
fn a_guest_copy_follows_the_hosts_edits_and_regeneration() {
    let settings = json!({"preset":"island","seed":3,"size":[48,24,40],"solid":false});
    let host = start(&settings);
    let guest = start(&settings);
    // Nothing edited yet: the guest's own generation is already the host's.
    let first = sync(&host, &guest, 0, None);
    assert!(first["sections"].as_array().unwrap().is_empty());

    call(
        &host,
        "sphere",
        json!({"x":20,"y":10,"z":20,"radius":5,"material":"air"}),
    );
    call(
        &host,
        "fill",
        json!({"x1":0,"y1":20,"z1":0,"x2":40,"y2":20,"z2":3,"material":"stone"}),
    );
    call(
        &host,
        "shape",
        json!({"x":2,"y":20,"z":1,"shape":"stair east"}),
    );
    let second = sync(&host, &guest, 0, first["generation"].as_u64());
    let sent = second["sections"].as_array().unwrap().len();
    assert!(sent > 0 && sent < 4, "only edited sections travel ({sent})");
    same(&host, &guest, [48, 24, 40]);

    // A later sync sends only what changed since.
    call(&host, "set", json!({"x":45,"y":1,"z":38,"material":"glow"}));
    let rev = second["revision"].as_u64().unwrap();
    let third = sync(&host, &guest, rev, second["generation"].as_u64());
    assert_eq!(third["sections"].as_array().unwrap().len(), 1);
    same(&host, &guest, [48, 24, 40]);

    // Regenerating drops the edits on both.
    call(&host, "generate", json!({"preset":"caves","seed":9}));
    call(&host, "set", json!({"x":1,"y":1,"z":1,"material":"sand"}));
    let fourth = sync(
        &host,
        &guest,
        third["revision"].as_u64().unwrap(),
        third["generation"].as_u64(),
    );
    assert_ne!(fourth["generation"], third["generation"]);
    same(&host, &guest, [48, 24, 40]);

    // A copy made for other settings refuses the host's sections.
    let other = start(&json!({"preset":"island","seed":4,"size":[48,24,40]}));
    let sent = call(&host, "sync.sections", json!({}));
    assert!(
        other
            .call_json(
                "sync.apply",
                &json!({"identity":sent["identity"],"sections":[]})
            )
            .is_err()
    );
}

#[test]
fn a_streamed_world_sends_only_its_edits() {
    let settings =
        json!({"preset":"island","seed":5,"size":[64,32,64],"streamed":true,"solid":false});
    let host = start(&settings);
    let guest = start(&settings);
    call(
        &host,
        "fill",
        json!({"x1":3,"y1":3,"z1":3,"x2":6,"y2":6,"z2":6,"material":"air"}),
    );
    call(
        &host,
        "set",
        json!({"x":40,"y":30,"z":40,"material":"stone"}),
    );
    let sent = sync(&host, &guest, 0, None);
    assert_eq!(sent["sections"].as_array().unwrap().len(), 2);
    // A generated cell travels as "keep", not as its block.
    let runs = &sent["sections"][0]["data"]["runs"];
    assert!(runs.as_array().unwrap().iter().any(|r| r[1] == 65535));
    same(&host, &guest, [64, 32, 64]);
}

#[test]
fn a_guest_copy_gets_carved_cells_and_their_parts() {
    let settings = json!({"preset":"empty","size":[16,16,16],"solid":false,
        "blocks":[r#"{"name":"lamp","id":20,"emission":2,"embed":{"into":["*"]}}"#]});
    let host = start(&settings);
    let guest = start(&settings);
    let first = sync(&host, &guest, 0, None);
    call(&host, "set", json!({"x":4,"y":4,"z":4,"material":"stone"}));
    let hole = json!({"x":4,"y":4,"z":4,"x0":3,"y0":6,"z0":3,"x1":5,"y1":8,"z1":5});
    call(&host, "carve", hole.clone());
    let mut lamp = hole.clone();
    lamp["material"] = json!("lamp");
    call(&host, "embed", lamp);
    let contents = |m: &NativeModule| call(m, "contents", json!({"x":4,"y":4,"z":4}));
    let second = sync(&host, &guest, 0, first["generation"].as_u64());
    assert_eq!(contents(&guest)["parts"], contents(&host)["parts"]);
    assert_eq!(contents(&guest)["host"], contents(&host)["host"]);
    assert_eq!(get(&guest, [4, 4, 4]), get(&host, [4, 4, 4]));
    // Breaking the wall on the host clears it on the guest, which drops
    // nothing itself.
    call(&host, "set", json!({"x":4,"y":4,"z":4,"material":"air"}));
    let sent = call(
        &host,
        "sync.sections",
        json!({"since":second["revision"],"generation":second["generation"]}),
    );
    let applied = call(
        &guest,
        "sync.apply",
        json!({"identity":sent["identity"],"sections":sent["sections"]}),
    );
    assert!(
        applied["effects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["name"] != "part_dropped"),
        "{applied}"
    );
    assert_eq!(contents(&guest)["carved"], false);
    assert_eq!(get(&guest, [4, 4, 4]).0, 0);
}

fn signed() -> Value {
    json!({"preset":"empty","size":[96,8,8],"min_cell":[-32,0,0],
        "solid":false, "lighting":false, "ticks":false,
        "blocks":[r#"{"name":"lamp","id":30,"emission":4,"embed":{"into":["*"]}}"#,
            r#"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":2}}"#,
            include_str!("../samples/signed-dock/assets/blocks/corner.blockdef")]})
}

fn pocket(host: &NativeModule, x: i32) {
    let at = [x, 2, 3];
    let receipt = call(
        host,
        "edit_batch",
        json!({"ops":[
            {"op":"place","cell":at,"material":"stone"},
            {"op":"chip","cell":at,"region":[[1,2,1],[7,8,7]]},
            {"op":"embed","cell":at,"region":[[3,2,3],[5,8,5]],"material":"lamp"},
            {"op":"pour","cell":at,"sub":[1,2,1],"material":"water","amount":96},
            {"op":"source","cell":[x,2,4],"material":"water"},
            {"op":"place","cell":[x,2,5],"material":"corner[facing=east]"}
        ]}),
    );
    assert_eq!(receipt["status"], "accepted", "{receipt}");
}

fn state(m: &NativeModule) -> Value {
    call(m, "world.save", json!({}))["state"].clone()
}

#[test]
fn rejected_second_section_leaves_the_entire_guest_untouched() {
    let host = start(&signed());
    let guest = start(&signed());
    pocket(&host, 0);
    let first = sync(&host, &guest, 0, None);
    let before = state(&guest);
    pocket(&host, -1);
    call(&host, "set", json!({"x":1,"y":1,"z":1,"material":"sand"}));
    let batch = call(
        &host,
        "sync.sections",
        json!({"since":first["revision"],"generation":first["generation"]}),
    );
    assert_eq!(batch["sections"].as_array().unwrap().len(), 2);
    let mut invalid = batch.clone();
    invalid["sections"][1]["data"]["runs"] = json!([[0, 1]]);
    assert!(guest.call_json("sync.apply", &invalid).is_err());
    assert_eq!(get(&guest, [-1, 2, 3]).0, 0, "first section leaked through");
    assert_eq!(
        call(&guest, "contents", json!({"x":0,"y":2,"z":3}))["carved"],
        true
    );
    assert_eq!(state(&guest), before);
    call(&guest, "sync.apply", batch);
    assert_eq!(state(&guest), state(&host));
}

#[test]
fn generation_and_payload_validation_precede_replacement() {
    let host = start(&signed());
    let guest = start(&signed());
    call(&host, "set", json!({"x":35,"y":1,"z":0,"material":"sand"}));
    let old = sync(&host, &guest, 0, None);
    let baseline = state(&guest);
    call(&host, "generate", json!({"preset":"empty","seed":12}));
    for x in [-1, 0] {
        pocket(&host, x);
    }
    let full = call(&host, "sync.sections", json!({}));
    let first = &full["sections"][0]["data"];
    let bad = [
        ("/sections/1/key", json!("section/0/1/0")),
        (
            "/sections/1/data/carved/0/parts/0/0",
            first["carved"][0]["parts"][0][0].clone(),
        ),
        ("/sections/1/data/carved/0/parts/0/0", json!(u64::MAX)),
        ("/sections/1/data/carved/0/water/0", json!(1)),
        (
            "/sections/1/data/sources/0/1",
            first["sources"][0][1].clone(),
        ),
        ("/sections/1/data/sources/0/0", json!([0, 2, 5])),
        ("/sections/1/data/content_versions", json!([0])),
        ("/sections/1/data/shapes", json!([[[0, 2, 3], "slab"]])),
        ("/sections/1/data/densities", json!([[[0, 2, 5], -6]])),
        ("/sections/1/data/densities", json!([[[1, 10, 5], 6]])),
        ("/identity/clock/next_source", json!(1)),
        ("/identity/clock/next_part", json!(0)),
        ("/sections/1/revision", json!(u64::MAX)),
        ("/identity/generation", json!(0)),
        ("/sections", json!([full["sections"][0]])),
        (
            "/sections",
            json!([full["sections"][0], full["sections"][0]]),
        ),
    ];
    for (path, change) in bad {
        let mut packet = full.clone();
        *packet
            .pointer_mut(path)
            .unwrap_or_else(|| panic!("missing {path}")) = change;
        assert!(guest.call_json("sync.apply", &packet).is_err(), "{path}");
        assert_eq!(state(&guest), baseline, "{path}");
    }
    call(&guest, "sync.apply", full.clone());
    let actual = state(&host);
    assert_eq!(state(&guest), actual);
    for stale in [old, full] {
        assert_eq!(call(&guest, "sync.apply", stale)["effects"], json!([]));
        assert_eq!(state(&guest), actual);
    }
}

#[test]
fn revisions_source_and_paint_survive_two_guests_retry_and_read_only_hooks() {
    let host = start(&signed());
    let guest = start(&signed());
    pocket(&host, -1);
    call(&host, "set", json!({"x":1,"y":1,"z":2,"material":"wood"}));
    let initial = sync(&host, &guest, 0, None);
    let point = json!({"x":-1,"y":2,"z":3});
    assert_eq!(
        call(&host, "contents", point.clone()),
        call(&guest, "contents", point)
    );
    for v in 0..3 {
        call(
            &host,
            "paint_commit",
            json!({"color":[12,45,70+v],"edits":[{"cell":[1,1,2],"expected_version":v}]}),
        );
    }
    let later = sync(
        &host,
        &guest,
        initial["revision"].as_u64().unwrap(),
        initial["generation"].as_u64(),
    );
    assert_eq!(later["sections"].as_array().unwrap().len(), 1);
    assert_eq!(
        call(&guest, "get", json!({"x":1,"y":1,"z":2}))["paint_version"],
        3
    );
    let other = start(&signed());
    sync(&host, &other, 0, None);
    let current = state(&host);
    for client in [&guest, &other] {
        assert_eq!(current, state(client));
        for packet in [later.clone(), initial.clone()] {
            assert_eq!(call(client, "sync.apply", packet)["effects"], json!([]));
        }
        for (op, args) in [
            ("set", json!({"x":-1,"y":2,"z":3,"material":"air"})),
            ("generate", json!({"preset":"empty","seed":4})),
            ("world.restore", json!({"state":current})),
            (
                "assemble",
                json!({"x1":1,"y1":1,"z1":2,"x2":1,"y2":1,"z2":2}),
            ),
            ("save", json!({})),
            ("clear_save", json!({})),
            ("sync.sections", json!({})),
        ] {
            assert!(client.call_json(op, &args).is_err(), "{op}");
        }
        for op in ["hook.poses", "hook.tick"] {
            assert_eq!(call(client, op, json!({"dt":0.1}))["effects"], json!([]));
        }
        assert_eq!(
            call(
                client,
                "edit_batch",
                json!({"ops":[{"op":"remove","cell":[1,1,2]}]})
            )["status"],
            "rejected"
        );
        assert_eq!(state(client), current);
    }
}

#[test]
fn restored_host_republishes_evicted_air_and_does_not_allocate_a_guest_page() {
    let settings = json!({"preset":"island","seed":5,"size":[384,32,384],"streamed":true,
        "render_distance":32,"solid":false,"lighting":false,"ticks":false});
    let host = start(&settings);
    let guest = start(&settings);
    let centre = json!({"x":1,"y":1,"z":1});
    let point = json!({"x":192,"y":1,"z":192});
    assert_ne!(call(&host, "get", point.clone())["material"], 0);
    let mut hole = point.clone();
    hole["material"] = json!("air");
    call(&host, "set", hole);
    call(
        &host,
        "set",
        json!({"x":300,"y":30,"z":311,"material":"sand"}),
    );
    let checkpoint = state(&host);
    let mut resident = Value::Null;
    for _ in 0..24 {
        call(&host, "stream", centre.clone());
        resident = call(&guest, "stream", centre.clone())["resident"].clone();
    }
    let loaded = start(&settings);
    call(&loaded, "world.restore", json!({"state":checkpoint}));
    let sent = sync(&loaded, &guest, 0, None);
    assert_eq!(sent["sections"].as_array().unwrap().len(), 2);
    assert_eq!(call(&guest, "get", point)["material"], 0);
    assert_eq!(call(&guest, "stream", centre)["resident"], resident);
    assert_eq!(state(&guest)["grid"], checkpoint["grid"]);
}

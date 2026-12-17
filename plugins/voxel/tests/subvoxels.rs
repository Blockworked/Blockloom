//! Carving a wall and fitting a lamp into it, through the plugin's ops.
use blockloom_plugin_api::manifest::Capability;
use blockloom_plugin_host::{
    native::NativeModule,
    services::HostServices,
    storage::{BlobStore, MemoryStore},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc};

const ID: &str = "com.blockworked.voxel";

fn module(store: Arc<dyn BlobStore>) -> NativeModule {
    unsafe {
        NativeModule::from_entry(
            blockloom_voxel::blockloom_plugin_entry_v1,
            BTreeSet::from([Capability::ProjectStorage]),
            HostServices::new("0.0.1")
                .with_save_store(store)
                .for_plugin(ID),
        )
    }
    .unwrap()
}

fn settings() -> Value {
    json!({
        "preset": "empty",
        "size": [16, 16, 16],
        "persistent": true,
        "blocks": [
            r##"{"name":"lamp","id":20,"color":"#ffd27a","tags":["fixture"],
                "properties":{"lit":["false","true"]},"embed":{"into":["*"],"except":["glass"]}}"##,
            r##"{"name":"glass","id":30,"layer":"translucent"}"##,
        ],
    })
}

fn start(m: &NativeModule) -> Value {
    m.call_json(
        "world.start",
        &json!({"resources":[{"type_id":"world","payload":settings()}]}),
    )
    .unwrap()
}

fn call(m: &NativeModule, op: &str, args: Value) -> Value {
    m.call_json(op, &args)
        .unwrap_or_else(|e| panic!("{op}: {e:?}"))
}

/// The native host passes back only that an op was refused; the grid's
/// and registry's own tests check the reasons.
fn refused(m: &NativeModule, op: &str, args: Value) -> bool {
    m.call_json(op, &args).is_err()
}

/// The 2x2x2 hole in the middle of a cell's top, in eighths.
fn hole(extra: Value) -> Value {
    let mut args = json!({"x":4,"y":4,"z":4,"x0":3,"y0":6,"z0":3,"x1":5,"y1":8,"z1":5});
    for (k, v) in extra.as_object().unwrap() {
        args[k] = v.clone();
    }
    args
}

#[test]
fn a_wall_is_carved_and_a_working_lamp_is_fitted_and_kept() {
    let store: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let m = module(store.clone());
    start(&m);
    call(&m, "set", json!({"x":4,"y":4,"z":4,"material":"stone"}));
    call(&m, "set", json!({"x":5,"y":4,"z":4,"material":"glass"}));

    // Nothing sits in a block until it is carved.
    assert!(refused(
        &m,
        "embed",
        hole(json!({"material":"lamp[lit=false]"}))
    ));
    let carved = call(&m, "carve", hole(json!({})));
    assert_eq!(carved["changed"], 1);
    let picked = carved["revision"].as_u64().unwrap();
    assert!(picked > 0);
    assert_eq!(
        call(&m, "get", json!({"x":4,"y":4,"z":4}))["shape"],
        "carved"
    );

    // The lamp's rule keeps it out of glass, and blocks with no rule stay out.
    call(
        &m,
        "carve",
        json!({"x":5,"y":4,"z":4,"x0":3,"y0":6,"z0":3,"x1":5,"y1":8,"z1":5}),
    );
    assert!(refused(
        &m,
        "embed",
        json!({"x":5,"y":4,"z":4,"x0":3,"y0":6,"z0":3,"x1":5,"y1":8,"z1":5,"material":"lamp[lit=false]"})
    ));
    assert!(refused(&m, "embed", hole(json!({"material":"dirt"}))));

    let placed = call(
        &m,
        "embed",
        hole(json!({"material":"lamp[lit=false]","revision":picked})),
    );
    let lamp = placed["part"].as_u64().unwrap();
    // A pick from before the lamp went in is stale now.
    assert!(refused(
        &m,
        "carve",
        json!({"x":4,"y":4,"z":4,"x1":1,"y1":1,"z1":1,"revision":picked})
    ));

    // Switch it on in place.
    let revision = placed["revision"].as_u64().unwrap();
    let on = call(
        &m,
        "set_part",
        json!({"x":4,"y":4,"z":4,"part":lamp,"material":"lamp[lit=true]","revision":revision}),
    );
    assert_eq!(on["changed"], 1);
    let contents = call(&m, "contents", json!({"x":4,"y":4,"z":4}));
    assert_eq!(contents["carved"], true);
    assert_eq!(contents["filled"], 1.0);
    assert_eq!(contents["parts"][0]["part"], lamp);
    assert_eq!(contents["parts"][0]["block"], "lamp[lit=true]");

    // The lamp and its hole come back after a save and a fresh start.
    call(&m, "save", json!({}));
    let again = module(store);
    start(&again);
    call(&again, "load", json!({}));
    let loaded = call(&again, "contents", json!({"x":4,"y":4,"z":4}));
    assert_eq!(loaded["parts"], contents["parts"]);
    assert_eq!(loaded["host"], contents["host"]);

    // Breaking the wall drops the lamp once, as its own block.
    let broken = call(&again, "set", json!({"x":4,"y":4,"z":4,"material":"air"}));
    let drops: Vec<_> = broken["effects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["name"] == "part_dropped")
        .collect();
    assert_eq!(drops.len(), 1, "{broken}");
    assert_eq!(drops[0]["args"], json!(["lamp[lit=true]", 4, 4, 4, lamp]));
    let gone = call(&again, "contents", json!({"x":4,"y":4,"z":4}));
    assert_eq!(gone["block"], "air");
}

#[test]
fn taking_the_lamp_out_and_filling_the_hole_leaves_the_plain_block() {
    let m = module(Arc::new(MemoryStore::new()));
    start(&m);
    call(&m, "set", json!({"x":4,"y":4,"z":4,"material":"stone"}));
    call(&m, "carve", hole(json!({})));
    let lamp = call(&m, "embed", hole(json!({"material":"lamp[lit=false]"})))["part"].clone();
    let removed = call(&m, "remove_part", json!({"x":4,"y":4,"z":4,"part":lamp}));
    assert_eq!(removed["block"], "lamp[lit=false]");
    call(&m, "uncarve", hole(json!({})));
    let contents = call(&m, "contents", json!({"x":4,"y":4,"z":4}));
    assert_eq!(contents["carved"], false);
    assert_eq!(contents["block"], "stone");
    assert_eq!(call(&m, "get", json!({"x":4,"y":4,"z":4}))["shape"], "cube");
}

#[test]
fn a_ray_picks_the_lamp_and_breaking_it_leaves_the_wall() {
    let m = module(Arc::new(MemoryStore::new()));
    start(&m);
    call(&m, "set", json!({"x":4,"y":4,"z":4,"material":"stone"}));
    call(&m, "carve", hole(json!({})));
    let lamp = call(&m, "embed", hole(json!({"material":"lamp[lit=false]"})))["part"].clone();
    // Where a cell sits in the world depends on the world's origin and
    // voxel size, so aim from the top of the cell's own box.
    let probe = call(
        &m,
        "cast",
        json!({"x":-100,"y":-100,"z":-100,"dx":1,"dy":1,"dz":1,"reach":1000}),
    );
    let lo = probe["cell_box"].as_array().unwrap();
    let size = lo[3].as_f64().unwrap() - lo[0].as_f64().unwrap();
    let centre = [0, 1, 2].map(|a| lo[a].as_f64().unwrap() + size / 2.0);
    let ray = json!({"x":centre[0],"y":centre[1] + 10.0 * size,"z":centre[2],
        "dx":0,"dy":-1,"dz":0,"reach":100.0 * size});
    let hit = call(&m, "cast", ray.clone());
    assert_eq!(hit["cell"], json!([4, 4, 4]), "{hit}");
    assert_eq!(hit["part"], lamp);
    assert_eq!(hit["subcell"], json!([4, 7, 4]));
    let broken = call(&m, "break", ray.clone());
    assert_eq!(broken["part"], lamp);
    let drops = broken["effects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["name"] == "part_dropped")
        .count();
    assert_eq!(drops, 1);
    let contents = call(&m, "contents", json!({"x":4,"y":4,"z":4}));
    assert_eq!(contents["block"], "stone");
    assert_eq!(contents["parts"], json!([]));
    // With the lamp gone, the next ray goes down into the empty hole.
    let hit = call(&m, "cast", ray);
    assert_eq!(hit["part"], Value::Null);
    assert_eq!(hit["subcell"], json!([4, 5, 4]));
}

#[test]
fn undoing_to_a_checkpoint_puts_the_lamp_back_and_drops_old_picks() {
    let m = module(Arc::new(MemoryStore::new()));
    start(&m);
    call(&m, "set", json!({"x":4,"y":4,"z":4,"material":"stone"}));
    let carved = call(&m, "carve", hole(json!({})));
    let placed = call(&m, "embed", hole(json!({"material":"lamp[lit=false]"})));
    let lamp = placed["part"].clone();
    let before = call(&m, "contents", json!({"x":4,"y":4,"z":4}));
    let state = call(&m, "world.save", json!({}))["state"].clone();

    // Take the lamp out and fill the hole, then undo both at once.
    let removed = call(&m, "remove_part", json!({"x":4,"y":4,"z":4,"part":lamp}));
    call(&m, "uncarve", hole(json!({})));
    assert_eq!(
        call(&m, "contents", json!({"x":4,"y":4,"z":4}))["carved"],
        false
    );
    call(&m, "world.restore", json!({"state":state}));
    let after = call(&m, "contents", json!({"x":4,"y":4,"z":4}));
    assert_eq!(after["parts"], before["parts"]);
    assert_eq!(after["host"], before["host"]);

    // Picks made before the undo no longer land; a fresh one does.
    for old in [
        &carved["revision"],
        &placed["revision"],
        &removed["revision"],
    ] {
        assert!(refused(
            &m,
            "set_part",
            json!({"x":4,"y":4,"z":4,"part":lamp,"material":"lamp[lit=true]","revision":old})
        ));
    }
    let on = call(
        &m,
        "set_part",
        json!({"x":4,"y":4,"z":4,"part":lamp,"material":"lamp[lit=true]","revision":after["revision"]}),
    );
    assert_eq!(on["changed"], 1);

    // The lamp that came back keeps its id, and a new one gets a fresh id.
    call(&m, "remove_part", json!({"x":4,"y":4,"z":4,"part":lamp}));
    let again = call(&m, "embed", hole(json!({"material":"lamp[lit=false]"})));
    assert!(again["part"].as_u64() > lamp.as_u64());
}

#[test]
fn a_carved_block_that_breaks_off_keeps_its_hole_and_lamp() {
    let m = module(Arc::new(MemoryStore::new()));
    start(&m);
    // Floating, so a fracture lets it fall as a fragment.
    call(&m, "set", json!({"x":4,"y":4,"z":4,"material":"stone"}));
    call(&m, "carve", hole(json!({})));
    let lamp = call(&m, "embed", hole(json!({"material":"lamp[lit=true]"})))["part"].clone();
    let fractured = call(
        &m,
        "fracture",
        json!({"x1":0,"y1":0,"z1":0,"x2":15,"y2":15,"z2":15}),
    );
    assert_eq!(fractured["detached_cells"], 1);
    // The lamp went with the block rather than dropping.
    assert!(
        fractured["effects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["name"] != "part_dropped"),
        "{fractured}"
    );
    assert_eq!(
        call(&m, "contents", json!({"x":4,"y":4,"z":4}))["block"],
        "air"
    );
    let state = call(&m, "world.save", json!({}))["state"].clone();
    let fragment = &state["fragments"][0]["grid"];
    let carved = fragment["carved"].as_array().unwrap();
    assert_eq!(carved.len(), 1, "{fragment}");
    assert_eq!(carved[0]["parts"][0][0], lamp);
    assert!(fragment["next_part"].as_u64() > lamp.as_u64());

    // Breaking the fallen block drops the lamp from where it now is.
    let id = state["fragments"][0]["id"].clone();
    let broken = call(
        &m,
        "fragment_set",
        json!({"id":id,"x":0,"y":0,"z":0,"material":"air"}),
    );
    let drops: Vec<_> = broken["effects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["name"] == "fragment_part_dropped")
        .collect();
    assert_eq!(drops.len(), 1, "{broken}");
    assert_eq!(drops[0]["args"][0], "lamp[lit=true]");
    assert_eq!(drops[0]["args"][1], id);
    assert_eq!(drops[0]["args"][5], lamp);
}

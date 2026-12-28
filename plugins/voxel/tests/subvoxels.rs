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
            r##"{"name":"water","id":40,"layer":"translucent","color":"#3366cc","fluid":{}}"##,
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
fn a_half_cut_survives_reopening_and_refills_only_the_chiseled_block() {
    let store: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let m = module(store.clone());
    start(&m);
    for x in [4, 5] {
        call(&m, "set", json!({"x":x,"y":4,"z":4,"material":"stone"}));
    }
    call(&m, "shape", json!({"x":5,"y":4,"z":4,"shape":"slab"}));
    let mut cut = json!({"x":4,"y":4,"z":4,"x0":0,"y0":4,"z0":0,"x1":8,"y1":8,"z1":8});
    let carved = call(&m, "carve", cut.clone());
    assert!(carved["revision"].as_u64().unwrap() > 0);
    call(&m, "save", json!({}));
    let again = module(store);
    start(&again);
    let contents = call(&again, "contents", cut.clone());
    assert_eq!(contents["filled"], 0.5);
    cut["revision"] = contents["revision"].clone();
    assert_eq!(call(&again, "uncarve", cut.clone())["changed"], 1);
    assert_eq!(call(&again, "get", cut.clone())["shape"], "cube");
    cut["x"] = json!(5);
    cut["revision"] = json!(0);
    assert_eq!(call(&again, "uncarve", cut.clone())["changed"], 0);
    assert_eq!(call(&again, "get", cut)["shape"], "slab");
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

/// A channel cut in a block holds poured water at its floor; a dam splits
/// it in two and opening the dam joins it again, with not one subcell of
/// water lost. Edits that would spill it are turned away.
#[test]
fn water_in_a_carved_channel_splits_and_joins_without_loss() {
    let m = module(Arc::new(MemoryStore::new()));
    start(&m);
    call(&m, "set", json!({"x":4,"y":4,"z":4,"material":"stone"}));
    let at = |extra: Value| {
        let mut args = json!({"x":4,"y":4,"z":4});
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        args
    };
    let channel = json!({"x0":1,"y0":1,"z0":3,"x1":7,"y1":5,"z1":5});
    let dam = json!({"x0":3,"y0":1,"z0":3,"x1":5,"y1":5,"z1":5});
    call(&m, "carve", at(channel));
    let poured = call(
        &m,
        "pour",
        at(json!({"sx":2,"sy":3,"sz":3,"fluid":"water","amount":24})),
    );
    assert_eq!(poured["volume"], 24);

    // The water draws in the channel, its surface two eighths up.
    let mut top = f64::MIN;
    for effect in poured["effects"].as_array().unwrap() {
        if effect["effect"] != "mesh" || !effect["name"].as_str().unwrap().contains("glow40") {
            continue;
        }
        let mesh: blockloom_plugin_api::mesh::MeshData =
            serde_json::from_value(effect.clone()).unwrap();
        for v in 0..mesh.positions.len() / 3 {
            if mesh.normals[v * 3 + 1] == 1.0 {
                top = top.max(f64::from(mesh.positions[v * 3 + 1]));
            }
        }
    }
    assert!((top - 4.375).abs() < 1e-4, "{top}");

    // The water queries see the same surface: a point in the channel's
    // water, a ray down the channel, and a box standing in it.
    let (x, z) = (4.3, 4.5);
    let under = call(&m, "water_at", json!({"x":x,"y":4.3,"z":z}));
    assert_eq!(under["water"], true);
    assert!((under["surface"].as_f64().unwrap() - 4.375).abs() < 1e-4);
    assert_eq!(
        call(&m, "water_at", json!({"x":x,"y":4.45,"z":z}))["water"],
        false
    );
    let ray = json!({"x":x,"y":4.55,"z":z,"dx":0,"dy":-1,"dz":0,"reach":2});
    let wet = call(&m, "water_cast", ray.clone());
    assert_eq!(wet["cell"], json!([4, 4, 4]));
    assert!(
        (wet["point"][1].as_f64().unwrap() - 4.375).abs() < 1e-4,
        "{wet}"
    );
    let box_ = json!({"x":4.25,"y":4.125,"z":4.375,"sx":0.25,"sy":0.5,"sz":0.25});
    let wading = call(&m, "submerged", box_);
    assert!(
        (wading["fraction"].as_f64().unwrap() - 0.5).abs() < 1e-4,
        "{wading}"
    );

    let volume = |m: &NativeModule| -> Vec<(u64, u64)> {
        call(m, "contents", at(json!({})))["pockets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["room"].as_u64().unwrap(), p["water"].as_u64().unwrap()))
            .collect()
    };
    assert_eq!(volume(&m), [(48, 24)]);
    call(&m, "uncarve", at(dam.clone()));
    let split = volume(&m);
    assert_eq!(split.len(), 2);
    assert_eq!(split.iter().map(|p| p.1).sum::<u64>(), 24);
    assert!(split.iter().all(|p| p.1 > 0));
    call(&m, "carve", at(dam));
    assert_eq!(volume(&m), [(48, 24)]);

    // Writing over the cell, or filling the channel, would spill it.
    let saved = call(&m, "world.save", json!({}));
    assert!(refused(&m, "set", at(json!({"material":"air"}))));
    assert!(refused(&m, "uncarve", at(json!({}))));
    assert!(refused(
        &m,
        "fill",
        json!({"x1":3,"y1":3,"z1":3,"x2":5,"y2":5,"z2":5,"material":"stone"})
    ));
    // The sphere guard protects the entire bounding box, including corners.
    assert!(refused(
        &m,
        "sphere",
        json!({"x":3,"y":3,"z":3,"radius":1,"material":"air"})
    ));
    assert!(refused(
        &m,
        "break",
        json!({"x":4.25,"y":6,"z":4.25,"dx":0,"dy":-1,"dz":0,"reach":3})
    ));
    assert_eq!(call(&m, "world.save", json!({})), saved);
    let neighbor = call(&m, "set", json!({"x":4,"y":4,"z":5,"material":"stone"}));
    assert_eq!(neighbor["changed"], 1);
    assert_eq!(volume(&m), [(48, 24)]);
    // Draining it first lets the edit through.
    let drained = call(&m, "drain", at(json!({"sx":2,"sy":1,"sz":3})));
    assert_eq!(drained["volume"], 24);
    assert_eq!(drained["fluid"], "water");
    call(&m, "set", at(json!({"material":"air"})));
}

#[test]
fn water_flows_between_carved_cells_and_out_into_the_world() {
    let m = module(Arc::new(MemoryStore::new()));
    start(&m);
    call(&m, "set", json!({"x":4,"y":4,"z":4,"material":"stone"}));
    call(&m, "set", json!({"x":5,"y":4,"z":4,"material":"stone"}));
    let in_cell = |x: i64, extra: Value| {
        let mut args = json!({"x":x,"y":4,"z":4});
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        args
    };
    // A channel in each cell, with a wall of stone between them.
    call(
        &m,
        "carve",
        in_cell(4, json!({"x0":1,"y0":1,"z0":3,"x1":7,"y1":5,"z1":5})),
    );
    call(
        &m,
        "carve",
        in_cell(5, json!({"x0":0,"y0":1,"z0":3,"x1":7,"y1":5,"z1":5})),
    );
    call(
        &m,
        "pour",
        in_cell(4, json!({"sx":2,"sy":1,"sz":3,"fluid":"water","amount":24})),
    );
    let water = |m: &NativeModule, x: i64| -> u64 {
        call(m, "contents", in_cell(x, json!({})))["pockets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["water"].as_u64().unwrap())
            .sum()
    };
    let tick = |m: &NativeModule, n: usize| -> bool {
        let mut meshed = false;
        for _ in 0..n {
            let out = call(m, "hook.tick", json!({}));
            meshed |= out.to_string().contains("\"mesh\"");
        }
        meshed
    };
    tick(&m, 40);
    assert_eq!((water(&m, 4), water(&m, 5)), (24, 0), "the wall holds");

    // Cutting through the wall joins the channels, and they share it.
    call(
        &m,
        "carve",
        in_cell(4, json!({"x0":7,"y0":1,"z0":3,"x1":8,"y1":5,"z1":5})),
    );
    assert!(tick(&m, 40), "the moved water draws again");
    let (a, b) = (water(&m, 4), water(&m, 5));
    assert_eq!(a + b, 24, "none lost");
    assert!(a > 0 && b > 0, "{a} {b}");

    // Opening the far end lets it run out into the air as a stream.
    call(
        &m,
        "carve",
        in_cell(5, json!({"x0":7,"y0":1,"z0":3,"x1":8,"y1":5,"z1":5})),
    );
    let store = Arc::new(MemoryStore::new());
    let resumed = module(store);
    start(&resumed);
    let save = |m: &NativeModule| call(m, "world.save", json!({}))["state"].clone();
    for _ in 0..40 {
        tick(&m, 1);
        if call(&m, "get", json!({"x":6,"y":4,"z":4}))["material"] != 0 {
            break;
        }
    }
    let spill = save(&m);
    assert_eq!(spill["version"], 8);
    let outlet = spill["ticks"]["spouts"][0].clone();
    assert_eq!(outlet[0], json!([6, 4, 4]));
    assert_eq!(outlet[1][0], 40);
    let mut bad = spill.clone();
    for wrong in [
        json!([]),
        json!([outlet, outlet]),
        json!([[[6, 4, 4], [1, 1]]]),
        json!([[[6, 4, 4], [40, u64::MAX]]]),
    ] {
        bad["ticks"]["spouts"] = wrong;
        assert!(refused(&m, "world.restore", json!({"state":bad})));
        assert_eq!(save(&m), spill);
    }
    let mut wrong_fluid = spill.clone();
    wrong_fluid["grid"]["carved"][0]["water"][0] = json!(1);
    assert!(refused(&m, "world.restore", json!({"state":wrong_fluid})));
    call(&resumed, "world.restore", json!({"state":spill}));
    assert_eq!(save(&resumed), spill);
    for _ in 0..40 {
        tick(&m, 1);
        tick(&resumed, 1);
        assert_eq!(save(&m), save(&resumed));
    }
    tick(&m, 600);
    tick(&resumed, 600);
    assert_eq!(save(&m), save(&resumed));
    assert_eq!(save(&m)["version"], 3);
    assert_eq!(water(&m, 4) + water(&m, 5), 0, "the channels empty");
    assert_eq!(
        call(&m, "ticks", json!({}))["queued"],
        0,
        "and it all settles"
    );
}

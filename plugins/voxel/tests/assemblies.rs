//! Moving assemblies through the native plugin boundary: lift, sail, edit,
//! save, and dock back without losing a block, a chest or its contents.
use blockloom_plugin_api::manifest::Capability;
use blockloom_plugin_host::{
    native::NativeModule,
    services::HostServices,
    storage::{BlobStore, MemoryStore},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc};
const ID: &str = "com.blockworked.voxel";
const CHEST: &str = r#"{"name":"chest","id":40,"entity":{"kind":"chest","slots":4}}"#;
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
    json!({"size":[32,16,32],"preset":"empty","blocks":[CHEST]})
}
fn start(store: Arc<dyn BlobStore>) -> NativeModule {
    let m = module(store);
    m.call_json(
        "world.start",
        &json!({"resources":[{"type_id":"world","payload":settings()}]}),
    )
    .unwrap();
    m
}
fn call(m: &NativeModule, op: &str, args: Value) -> Value {
    m.call_json(op, &args).unwrap()
}
fn block(m: &NativeModule, cell: [i32; 3]) -> u64 {
    call(m, "get", json!({"x":cell[0],"y":cell[1],"z":cell[2]}))["material"]
        .as_u64()
        .unwrap()
}
fn solid(m: &NativeModule) -> usize {
    let mut n = 0;
    for x in 0..32 {
        for y in 1..16 {
            for z in 0..32 {
                n += usize::from(block(m, [x, y, z]) != 0);
            }
        }
    }
    n
}
/// The poses `n` fixed steps tell the host.
fn ticks(m: &NativeModule, n: usize, dt: f32) -> Vec<Value> {
    (0..n)
        .flat_map(|_| {
            call(m, "hook.tick", json!({"tick":0,"dt":dt}))["effects"]
                .as_array()
                .unwrap()
                .clone()
        })
        .filter(|e| e["effect"] == "mesh_pose")
        .collect()
}
/// An 8 by 4 wooden deck at y 3 with a chest holding five apples.
fn deck(m: &NativeModule) -> u64 {
    call(
        m,
        "fill",
        json!({"x1":0,"y1":0,"z1":0,"x2":31,"y2":0,"z2":31,"material":"stone"}),
    );
    call(
        m,
        "fill",
        json!({"x1":4,"y1":3,"z1":4,"x2":11,"y2":3,"z2":7,"material":"wood"}),
    );
    call(m, "set", json!({"x":5,"y":4,"z":5,"material":"chest"}));
    call(
        m,
        "add_items",
        json!({"x":5,"y":4,"z":5,"item":"apple","count":5}),
    );
    let made = call(
        m,
        "assemble",
        json!({"x1":4,"y1":3,"z1":4,"x2":11,"y2":4,"z2":7,"label":"ferry"}),
    );
    assert_eq!(made["cells"], 33);
    made["id"].as_u64().unwrap()
}

#[test]
fn a_ferry_sails_saves_and_docks_with_every_block_and_its_chest() {
    let store: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let a = start(store.clone());
    let id = deck(&a);
    assert_eq!(solid(&a), 0, "the blocks left the world");
    assert!(
        a.call_json("block_entity", &json!({"x":5,"y":4,"z":5}))
            .is_err()
    );
    let listed = call(&a, "assemblies", json!({}));
    assert_eq!(listed["assemblies"][0]["entities"], 1);

    // Sail one metre east: every step says where the deck went.
    call(
        &a,
        "assembly_motion",
        json!({"id":id,"vx":2.0,"vy":0.0,"vz":0.0}),
    );
    let poses = ticks(&a, 30, 1.0 / 60.0);
    assert_eq!(poses.len(), 30);
    assert!(poses.iter().all(|p| p["name"] == format!("assembly/{id}")));
    call(&a, "assembly_motion", json!({"id":id,"vx":0,"vy":0,"vz":0}));
    assert_eq!(ticks(&a, 1, 1.0 / 60.0).len(), 1, "the stop is told once");
    assert!(ticks(&a, 5, 1.0 / 60.0).is_empty(), "a still deck is quiet");

    // A ray down onto the moved deck hits it, not the floor.
    let hit = call(
        &a,
        "assembly_cast",
        json!({"id":id,"x":12.5,"y":10.0,"z":5.5,"dx":0,"dy":-1,"dz":0,"reach":20}),
    );
    assert_eq!(hit["hit"], true);
    assert_eq!(hit["assembly"], id);

    // A block set just above the deck grows its grid.
    let top = call(
        &a,
        "assembly_set",
        json!({"id":id,"x":7,"y":2,"z":0,"material":"stone"}),
    );
    assert_eq!(top["changed"], 1);
    let listed = call(&a, "assemblies", json!({}));
    assert_eq!(listed["assemblies"][0]["cells"], 34);

    // Save, then restore into a fresh player.
    let state = call(&a, "world.save", json!({}))["state"].clone();
    drop(a);
    let b = start(store);
    let restored = call(&b, "world.restore", json!({"state":state}));
    assert!(
        restored["effects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["effect"] == "mesh" && e["name"] == format!("assembly/{id}"))
    );

    let docked = call(&b, "dock", json!({"id":id}));
    assert_eq!(docked["docked"], 34);
    assert_eq!(solid(&b), 34, "no block lost or doubled");
    assert_eq!(call(&b, "assemblies", json!({}))["assemblies"], json!([]));
    assert_eq!(block(&b, [4, 3, 4]), 0);
    assert_eq!(block(&b, [12, 3, 7]), 5);
    assert_eq!(block(&b, [12, 5, 4]), 1);
    let chest = call(&b, "block_entity", json!({"x":6,"y":4,"z":5}));
    assert_eq!(chest["contents"], "apple x5");
}

#[test]
fn a_turned_deck_docks_a_quarter_turn_round_and_a_blocked_dock_changes_nothing() {
    let a = start(Arc::new(MemoryStore::new()));
    let id = deck(&a);
    // Half a second at 180 degrees a second: a quarter turn about the pivot.
    call(
        &a,
        "assembly_motion",
        json!({"id":id,"vx":0,"vy":0,"vz":0,"turn":180.0}),
    );
    ticks(&a, 30, 1.0 / 60.0);
    call(
        &a,
        "assembly_motion",
        json!({"id":id,"vx":0,"vy":0,"vz":0,"turn":0}),
    );
    let yaw = call(&a, "assemblies", json!({}))["assemblies"][0]["yaw"]
        .as_f64()
        .unwrap();
    assert!((yaw.abs() - 90.0).abs() < 1.0, "{yaw}");

    // Something stands where the deck would land: the dock refuses whole.
    let pose = call(&a, "assemblies", json!({}))["assemblies"][0]["position"].clone();
    let below = [
        pose[0].as_f64().unwrap().floor() as i32,
        3,
        pose[2].as_f64().unwrap().floor() as i32,
    ];
    call(
        &a,
        "set",
        json!({"x":below[0],"y":below[1],"z":below[2],"material":"stone"}),
    );
    assert!(a.call_json("dock", &json!({"id":id})).is_err());
    assert_eq!(solid(&a), 1);
    assert_eq!(
        call(&a, "assemblies", json!({}))["assemblies"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    call(
        &a,
        "set",
        json!({"x":below[0],"y":below[1],"z":below[2],"material":"air"}),
    );
    let docked = call(&a, "dock", json!({"id":id}));
    assert_eq!(docked["docked"], 33);
    let (lo, hi) = (docked["min"].clone(), docked["max"].clone());
    let span = |a: usize| hi[a].as_i64().unwrap() - lo[a].as_i64().unwrap() + 1;
    assert_eq!(
        [span(0), span(1), span(2)],
        [4, 2, 8],
        "the long side now runs north"
    );
    assert_eq!(solid(&a), 33);
    let mut chests = 0;
    for x in 0..32 {
        for z in 0..32 {
            if block(&a, [x, 4, z]) == 40 {
                chests += 1;
                let chest = call(&a, "block_entity", json!({"x":x,"y":4,"z":z}));
                assert_eq!(chest["contents"], "apple x5");
            }
        }
    }
    assert_eq!(chests, 1);
}

#[test]
fn world_rays_break_and_build_on_the_deck_when_it_is_nearer() {
    let a = start(Arc::new(MemoryStore::new()));
    let id = deck(&a);
    let pivot = call(&a, "assemblies", json!({}))["assemblies"][0]["position"].clone();
    let (px, pz) = (pivot[0].as_f64().unwrap(), pivot[2].as_f64().unwrap());
    // Lift the deck to y 8 and turn it a little, so its cells are off the grid.
    call(
        &a,
        "assembly_place",
        json!({"id":id,"x":px,"y":8.0,"z":pz,"yaw":20.0}),
    );
    let down = json!({"x":px,"y":14.0,"z":pz,"dx":0,"dy":-1,"dz":0,"reach":20});
    let hit = call(&a, "cast", down.clone());
    assert_eq!(hit["assembly"], id);
    assert!(
        (hit["distance"].as_f64().unwrap() - 5.0).abs() < 0.01,
        "{hit}"
    );

    // Building lands on the deck's top, breaking takes it back off.
    let mut built = down.clone();
    built["material"] = json!("stone");
    let placed = call(&a, "place", built);
    assert_eq!(placed["changed"], 1);
    assert_eq!(placed["assembly"], id);
    let cells =
        |m: &NativeModule| call(m, "assemblies", json!({}))["assemblies"][0]["cells"].clone();
    assert_eq!(cells(&a), 34);
    assert_eq!(block(&a, [8, 10, 6]), 0, "nothing was built in the world");
    let broken = call(&a, "break", down.clone());
    assert_eq!(broken["changed"], 1);
    assert_eq!(cells(&a), 33);

    // Under the deck the floor is nearer, and the world answers.
    let floor = call(
        &a,
        "cast",
        json!({"x":px,"y":4.0,"z":pz,"dx":0,"dy":-1,"dz":0,"reach":20}),
    );
    assert!(floor["assembly"].is_null());
    assert_eq!(floor["cell"][1], 0);
}

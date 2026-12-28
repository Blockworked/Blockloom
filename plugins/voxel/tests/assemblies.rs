//! Moving assemblies through the native plugin boundary: lift, sail, edit,
//! save, and dock back without losing a block, a chest or its contents.
#[path = "assemblies/lift.rs"]
mod lift;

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
fn start_with(store: Arc<dyn BlobStore>, settings: Value) -> NativeModule {
    let m = module(store);
    m.call_json(
        "world.start",
        &json!({"resources":[{"type_id":"world","payload":settings}]}),
    )
    .unwrap();
    m
}
fn start(store: Arc<dyn BlobStore>) -> NativeModule {
    start_with(store, settings())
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
fn a_distant_deck_keeps_sailing_and_preserves_collision_and_cargo_on_return() {
    let mut world = settings();
    world["streamed"] = json!(true);
    world["stream_radius"] = json!(0);
    world["vertical_radius"] = json!(0);
    world["distant_chunks"] = json!(0);
    let a = start_with(Arc::new(MemoryStore::new()), world);
    let id = deck(&a);
    let view = json!({"view":{"position":[8,5,6],"forward":[0,0,-1],"up":[0,1,0],
        "viewport_width":960,"viewport_height":720,"fov_y":70}});
    let visibility = || {
        let answer = call(&a, "hook.stream", view.clone());
        answer["effects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["name"] == format!("assembly/{id}"))
            .map(|e| {
                assert_eq!(e["effect"], "mesh_visibility");
                e["visible"].as_bool().unwrap()
            })
            .collect::<Vec<_>>()
    };
    let place = |y| {
        call(
            &a,
            "assembly_place",
            json!({"id":id,"x":8.,"y":y,"z":6.,"yaw":0.}),
        )
    };
    place(110.);
    assert_eq!(visibility(), [false]);
    assert!(visibility().is_empty());
    assert_eq!(
        call(&a, "stream_stat", json!({"stat":"hidden bodies"}))["value"],
        1
    );
    call(
        &a,
        "assembly_motion",
        json!({"id":id,"vx":2.0,"vy":0.0,"vz":0.0}),
    );
    assert_eq!(ticks(&a, 30, 1.0 / 60.0).len(), 30);
    assert!(visibility().is_empty());
    let hit = call(
        &a,
        "assembly_cast",
        json!({"id":id,"x":12.5,"y":119.0,"z":5.5,"dx":0,"dy":-1,"dz":0,"reach":20}),
    );
    assert_eq!(hit["hit"], true);
    call(&a, "assembly_motion", json!({"id":id,"vx":0,"vy":0,"vz":0}));
    place(3.);
    assert_eq!(visibility(), [true]);
    assert!(visibility().is_empty());
    call(&a, "dock", json!({"id":id}));
    assert_eq!(
        call(&a, "item_count", json!({"x":5,"y":4,"z":5,"item":"apple"}))["value"],
        5
    );
    assert!(visibility().is_empty());
    assert_eq!(call(&a, "count", json!({}))["ranges"]["hidden_bodies"], 0);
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

#[test]
fn a_powered_hinge_keeps_identity_through_edits_and_saves() {
    let store: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let a = start(store.clone());
    let block = |m: &NativeModule, x: i32, y: i32, z: i32, material: &str| {
        call(m, "set", json!({"x":x,"y":y,"z":z,"material":material}));
    };
    for x in 0..4 {
        for z in 0..4 {
            block(&a, x, 1, z, "stone");
            block(&a, 8 + x, 1, z, "wood");
        }
    }
    let chassis = call(
        &a,
        "assemble",
        json!({"x1":0,"y1":1,"z1":0,"x2":3,"y2":1,"z2":3,"label":"chassis"}),
    );
    let chassis = chassis["id"].as_u64().unwrap();
    let deck = call(
        &a,
        "assemble",
        json!({"x1":8,"y1":1,"z1":0,"x2":11,"y2":1,"z2":3,"label":"deck"}),
    );
    let deck_id = deck["id"].as_u64().unwrap();
    // Place them so the socket anchors meet while both are kinematic, then
    // make the deck dynamic. Authority replacement increments incarnation.
    call(
        &a,
        "assembly_place",
        json!({"id":chassis,"x":10.0,"y":5.0,"z":10.0,"yaw":0.0}),
    );
    call(
        &a,
        "assembly_place",
        json!({"id":deck_id,"x":14.0,"y":5.0,"z":10.0,"yaw":0.0}),
    );
    let switched = call(
        &a,
        "assembly_authority",
        json!({"id":deck_id,"authority":"dynamic"}),
    );
    assert_eq!(switched["authority"], "dynamic");
    assert_eq!(switched["incarnation"], 2);
    let mesh = &switched["effects"][0];
    assert_eq!(mesh["collider_kind"], "compound");
    assert!(!mesh["collider_boxes"].as_array().unwrap().is_empty());
    assert!(!mesh["body"]["kinematic"].as_bool().unwrap_or(false));
    assert_eq!(mesh["member"]["incarnation"], 2);
    assert_eq!(mesh["member"]["shape_revision"], 1);
    assert!(
        a.call_json("assembly_motion", &json!({"id":deck_id,"vx":1.0}))
            .is_err()
    );
    assert!(
        a.call_json(
            "assembly_place",
            &json!({"id":deck_id,"x":0.0,"y":0.0,"z":0.0})
        )
        .is_err()
    );

    let base = call(
        &a,
        "assembly_socket",
        json!({"id":chassis,"name":"base","x":3,"y":0,"z":2,"px":4.0,"py":0.5,"pz":2.5,"ax":0.0,"ay":0.0,"az":1.0}),
    );
    assert!(
        base["effects"][0]["member"]["sockets"]
            .get("base")
            .is_some()
    );
    call(
        &a,
        "assembly_socket",
        json!({"id":deck_id,"name":"bearing","x":0,"y":0,"z":2,"px":0.0,"py":0.5,"pz":2.5,"ax":0.0,"ay":0.0,"az":1.0}),
    );
    let joined = call(
        &a,
        "assembly_join",
        json!({"a":deck_id,"socket_a":"bearing","b":chassis,"socket_b":"base","name":"lift","kind":"hinge","min":-45.0,"max":90.0}),
    );
    let joint = joined["id"].as_u64().unwrap();
    let effect = joined["effects"][0].clone();
    assert_eq!(effect["effect"], "mesh_joint");
    assert_eq!(effect["kind"], "hinge");
    assert_eq!(effect["a"]["body"], format!("assembly/{deck_id}"));
    assert_eq!(effect["a"]["incarnation"], 2);
    assert_eq!(effect["b"]["socket"], "base");
    assert_eq!(
        effect["limit"],
        json!({"enabled":true,"min":-45.0,"max":90.0})
    );

    let configured = call(
        &a,
        "assembly_joint_motor",
        json!({"id":joint,"mode":"velocity","target":30.0,"max_force":500.0,"damping":500.0}),
    );
    assert_eq!(configured["effects"][0]["motor"]["mode"], "velocity");
    assert_eq!(configured["effects"][0]["motor"]["max_force"], 500.0);

    // A shape edit keeps the member incarnation, bumps revision, and leaves
    // the joint attached. The bearing cell refuses removal.
    let edited = call(
        &a,
        "assembly_set",
        json!({"id":deck_id,"x":2,"y":0,"z":3,"material":"air"}),
    );
    assert_eq!(edited["changed"], 1);
    let mesh = edited["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["effect"] == "mesh")
        .unwrap();
    assert_eq!(mesh["member"]["incarnation"], 2);
    assert_eq!(mesh["member"]["shape_revision"], 3);
    let bearing = a.call_json(
        "assembly_set",
        &json!({"id":deck_id,"x":0,"y":0,"z":2,"material":"air"}),
    );
    assert!(bearing.is_err());
    assert_eq!(
        call(&a, "assembly_joints", json!({}))["joints"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(a.call_json("dock", &json!({"id":deck_id})).is_err());

    // Save and restore keep the logical joint graph and its edited payload.
    let state = call(&a, "world.save", json!({}))["state"].clone();
    assert_eq!(state["joints"].as_array().unwrap().len(), 1);
    drop(a);
    let b = start(store);
    let restored = call(&b, "world.restore", json!({"state":state}));
    let effects = restored["effects"].as_array().unwrap();
    assert!(
        effects
            .iter()
            .any(|e| e["effect"] == "mesh_joint" && e["name"] == "lift")
    );
    let listed = call(&b, "assemblies", json!({}));
    let deck = listed["assemblies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == deck_id)
        .unwrap();
    assert_eq!(deck["incarnation"], 2);
    assert_eq!(deck["shape_revision"], 3);
    let joints = call(&b, "assembly_joints", json!({}));
    assert_eq!(joints["joints"][0]["name"], "lift");
    assert_eq!(joints["joints"][0]["motor"]["target"], 30.0);

    // Removing the joint allows removing the socket and docking.
    call(
        &b,
        "assembly_joint_remove",
        json!({"id":joints["joints"][0]["id"]}),
    );
    let unjoined = call(&b, "world.save", json!({}))["state"].clone();
    assert_eq!(unjoined["next_ids"]["joint"], joint + 1);
    call(&b, "world.restore", json!({"state":unjoined}));
    let rejoined = call(
        &b,
        "assembly_join",
        json!({"a":deck_id,"socket_a":"bearing","b":chassis,"socket_b":"base","name":"lift","kind":"hinge","min":-45.0,"max":90.0}),
    );
    assert_eq!(rejoined["id"], joint + 1);
    assert!(
        b.call_json("assembly_joint_remove", &json!({"id":joint}))
            .is_err()
    );
    call(&b, "assembly_joint_remove", json!({"id":rejoined["id"]}));
    call(
        &b,
        "assembly_socket_remove",
        json!({"id":deck_id,"name":"bearing"}),
    );
    let docked = call(&b, "dock", json!({"id":deck_id}));
    assert_eq!(docked["docked"], 15);
}

fn mask_words(value: &Value) -> [u64; 8] {
    let words: Vec<u64> = value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| u64::from_str_radix(v.as_str().unwrap(), 16).unwrap())
        .collect();
    words.try_into().unwrap()
}

fn turned_mask(words: [u64; 8], quarters: usize) -> Value {
    let mut out = [0u64; 8];
    for x in 0..8 {
        for y in 0..8 {
            for z in 0..8 {
                let i = (z * 8 + y) * 8 + x;
                if words[i / 64] >> (i % 64) & 1 == 0 {
                    continue;
                }
                let (mut px, mut pz) = (x, z);
                for _ in 0..quarters {
                    (px, pz) = (pz, 7 - px);
                }
                let j = (pz * 8 + y) * 8 + px;
                out[j / 64] |= 1 << (j % 64);
            }
        }
    }
    json!(out.iter().map(|w| format!("{w:016x}")).collect::<Vec<_>>())
}

#[test]
fn rich_cells_entities_and_ticks_survive_signed_bounds_move_dock_and_undo() {
    let settings = json!({
        "preset": "empty",
        "size": [16, 16, 16],
        "min_cell": [-32, 0, -32],
        "random_tick_speed": 0,
        "blocks": [
            CHEST,
            r#"{"name":"lamp","id":20,"properties":{"lit":["false","true"]},"embed":{"into":["*"]}}"#,
            r#"{"name":"water","id":30,"layer":"translucent","fluid":{"rate":50}}"#,
            r#"{"name":"gravel","id":50,"falls":true}"#,
        ],
    });
    let a = start_with(Arc::new(MemoryStore::new()), settings);
    let rich = [-28, 2, -28];
    let chest_cell = [-26, 2, -28];
    let water_cell = [-27, 2, -28];
    let sand_cell = [-24, 2, -28];
    call(
        &a,
        "set",
        json!({"x":rich[0],"y":rich[1],"z":rich[2],"material":"stone"}),
    );
    let carved = call(
        &a,
        "carve",
        json!({"x":rich[0],"y":rich[1],"z":rich[2],
            "x0":1,"y0":1,"z0":1,"x1":4,"y1":4,"z1":4}),
    );
    let revision = carved["revision"].clone();
    let lamp = call(
        &a,
        "embed",
        json!({"x":rich[0],"y":rich[1],"z":rich[2],"material":"lamp[lit=true]",
            "x0":1,"y0":1,"z0":1,"x1":2,"y1":2,"z1":2,"revision":revision}),
    )["part"]
        .as_u64()
        .unwrap();
    let revision =
        call(&a, "contents", json!({"x":rich[0],"y":rich[1],"z":rich[2]}))["revision"].clone();
    call(
        &a,
        "pour",
        json!({"x":rich[0],"y":rich[1],"z":rich[2],"sx":3,"sy":1,"sz":3,
            "fluid":"water","amount":7,"revision":revision}),
    );
    let rich_before = call(&a, "contents", json!({"x":rich[0],"y":rich[1],"z":rich[2]}));
    call(
        &a,
        "set",
        json!({"x":chest_cell[0],"y":chest_cell[1],"z":chest_cell[2],"material":"chest"}),
    );
    call(
        &a,
        "add_items",
        json!({"x":chest_cell[0],"y":chest_cell[1],"z":chest_cell[2],"item":"apple","count":3}),
    );
    call(
        &a,
        "set",
        json!({"x":sand_cell[0],"y":sand_cell[1],"z":sand_cell[2],"material":"gravel"}),
    );
    call(
        &a,
        "set",
        json!({"x":water_cell[0],"y":water_cell[1],"z":water_cell[2],"material":"water"}),
    );

    // Capture the exact rich payload and the ticks queued in the world. Add
    // a tick sitting on an empty cell inside the hollow box, as a loaded or
    // generated stream can leave one behind.
    let mut before = call(&a, "world.save", json!({}))["state"].clone();
    let air_tick_cell = [-25, 2, -28];
    before["ticks"]["queue"]
        .as_array_mut()
        .unwrap()
        .push(json!([3, air_tick_cell]));
    call(&a, "world.restore", json!({"state": before}));
    let saved_carved = before["grid"]["carved"][0].clone();
    assert_eq!(saved_carved["cell"], json!(rich));
    let before_words = mask_words(&rich_before["host"]);
    let part_words = mask_words(&rich_before["parts"][0]["subcells"]);
    let water_words = mask_words(&rich_before["water"]["subcells"]);
    let has_tick = |state: &Value, cell: Value| {
        state["ticks"]["queue"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry[1] == cell)
    };
    assert!(has_tick(&before, json!(sand_cell)));
    assert!(has_tick(&before, json!(water_cell)));
    assert!(has_tick(&before, json!(air_tick_cell)));

    // Assemble across signed bounds: mixed cell, chest and sand leave the
    // world; the fluid cell and its tick stay behind.
    let made = call(
        &a,
        "assemble",
        json!({"x1":-28,"y1":2,"z1":-28,"x2":-24,"y2":2,"z2":-28,"label":"cart"}),
    );
    assert_eq!(made["cells"], 3);
    let id = made["id"].as_u64().unwrap();
    let listed = call(&a, "assemblies", json!({}));
    assert_eq!(listed["assemblies"][0]["cells"], 3);
    assert_eq!(listed["assemblies"][0]["entities"], 1);
    assert_eq!(
        call(&a, "contents", json!({"x":rich[0],"y":rich[1],"z":rich[2]}))["block"],
        "air"
    );
    let after_assemble = call(&a, "world.save", json!({}))["state"].clone();
    let moved = after_assemble["assemblies"][0]["grid"]["carved"][0].clone();
    assert_eq!(moved["cell"], json!([0, 0, 0]));
    assert_eq!(moved["host"], saved_carved["host"]);
    assert_eq!(moved["parts"], saved_carved["parts"]);
    assert_eq!(moved["water"], saved_carved["water"]);
    let assembly_ticks = after_assemble["assemblies"][0]["ticks"].as_array().unwrap();
    assert!(
        assembly_ticks
            .iter()
            .any(|entry| entry[0] == json!([0, 0, 0])),
        "{assembly_ticks:?}"
    );
    assert!(
        assembly_ticks
            .iter()
            .any(|entry| entry[0] == json!([4, 0, 0])),
        "{assembly_ticks:?}"
    );
    assert!(has_tick(&after_assemble, json!(water_cell)));
    assert!(has_tick(&after_assemble, json!(air_tick_cell)));
    assert!(!has_tick(&after_assemble, json!(rich)));
    assert!(!has_tick(&after_assemble, json!(sand_cell)));
    assert!(
        !assembly_ticks
            .iter()
            .any(|entry| entry[0] == json!([3, 0, 0])),
        "{assembly_ticks:?}"
    );

    // Move, then edit and grow the assembly while it is in motion.
    call(
        &a,
        "assembly_motion",
        json!({"id":id,"vx":3.0,"vy":0.0,"vz":0.0}),
    );
    call(&a, "hook.tick", json!({"tick":1,"dt":1.0 / 60.0}));
    let grown = call(
        &a,
        "assembly_set",
        json!({"id":id,"x":0,"y":1,"z":0,"material":"stone"}),
    );
    assert_eq!(grown["changed"], 1);
    assert_eq!(
        call(&a, "assemblies", json!({}))["assemblies"][0]["cells"],
        4
    );
    let paused = call(&a, "world.save", json!({}))["state"].clone();
    assert_eq!(
        paused["assemblies"][0]["grid"]["carved"][0]["host"],
        saved_carved["host"]
    );
    assert_eq!(
        paused["assemblies"][0]["entities"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let smooth = paused["assemblies"][0]["grid"]["carved"][0].clone();
    let pose = call(&a, "assemblies", json!({}))["assemblies"][0]["position"].clone();
    call(
        &a,
        "assembly_place",
        json!({"id":id,"x":pose[0],"y":pose[1],"z":pose[2],"yaw":90.0}),
    );
    let docked = call(&a, "dock", json!({"id":id}));
    assert_eq!(docked["docked"], 4);
    assert_eq!(docked["yaw"], 90);

    // One quarter turn: the rich cell lands turned, with its host and part
    // masks turned, its part id kept, and all seven water subcells still
    // held in a valid settled pocket.
    let rich_at = [-26, 2, -26];
    let chest_at = [-26, 2, -28];
    let sand_at = [-26, 2, -30];
    let turned = call(
        &a,
        "contents",
        json!({"x":rich_at[0],"y":rich_at[1],"z":rich_at[2]}),
    );
    assert_eq!(turned["block"], "stone");
    assert_eq!(turned["carved"], true);
    assert_eq!(turned["host"], turned_mask(before_words, 1));
    assert_eq!(turned["parts"][0]["part"], lamp);
    assert_eq!(turned["parts"][0]["block"], "lamp[lit=true]");
    assert_eq!(turned["parts"][0]["subcells"], turned_mask(part_words, 1));
    assert!(
        turned["water"]["fluid"]
            .as_str()
            .unwrap()
            .starts_with("water")
    );
    assert_eq!(turned["water"]["volume"], 7);
    assert_ne!(turned["water"]["subcells"], turned_mask(water_words, 1));
    assert_eq!(
        call(
            &a,
            "contents",
            json!({"x":chest_at[0],"y":chest_at[1],"z":chest_at[2]})
        )["block"],
        "chest"
    );
    assert_eq!(
        call(
            &a,
            "block_entity",
            json!({"x":chest_at[0],"y":chest_at[1],"z":chest_at[2]})
        )["contents"],
        "apple x3"
    );
    assert_eq!(
        call(
            &a,
            "get",
            json!({"x":sand_at[0],"y":sand_at[1],"z":sand_at[2]})
        )["material"],
        50
    );
    assert_eq!(
        call(&a, "get", json!({"x":rich_at[0],"y":3,"z":rich_at[2]}))["material"],
        1
    );
    let after_dock = call(&a, "world.save", json!({}))["state"].clone();
    assert!(has_tick(&after_dock, json!(sand_at)));
    assert!(has_tick(&after_dock, json!(rich_at)));
    assert!(has_tick(&after_dock, json!(water_cell)));
    assert!(
        after_dock["grid"]["carved"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["parts"][0][0] == json!(lamp) && entry["cell"] == json!(rich_at))
    );
    call(&a, "world.restore", json!({"state": after_dock}));
    assert_eq!(
        call(
            &a,
            "contents",
            json!({"x":rich_at[0],"y":rich_at[1],"z":rich_at[2]})
        )["water"]["volume"],
        7,
        "the turned water is a valid checkpoint"
    );

    // Undo the dock by restoring the paused snapshot: the assembly and its
    // rich payload come back, and the world cell is empty again.
    call(&a, "world.restore", json!({"state": paused}));
    assert_eq!(
        call(
            &a,
            "contents",
            json!({"x":rich_at[0],"y":rich_at[1],"z":rich_at[2]})
        )["block"],
        "air"
    );
    assert_eq!(
        call(&a, "assemblies", json!({}))["assemblies"][0]["cells"],
        4
    );
    assert_eq!(
        call(
            &a,
            "get",
            json!({"x":chest_cell[0],"y":chest_cell[1],"z":chest_cell[2]})
        )["material"],
        0
    );
    let restored = call(&a, "world.save", json!({}))["state"].clone();
    let restored_carved = restored["assemblies"][0]["grid"]["carved"][0].clone();
    assert_eq!(restored_carved["host"], smooth["host"]);
    assert_eq!(restored_carved["parts"], smooth["parts"]);
    assert_eq!(restored_carved["water"], smooth["water"]);
}

#[test]
fn docking_remaps_a_colliding_part_id_once_and_atomically() {
    let settings = json!({
        "preset": "empty",
        "size": [16, 16, 16],
        "blocks": [
            r#"{"name":"lamp","id":20,"properties":{"lit":["false","true"]},"embed":{"into":["*"]}}"#,
        ],
    });
    let a = start_with(Arc::new(MemoryStore::new()), settings);
    let hole = |x: i32, z: i32, extra: Value| {
        let mut args = json!({"x":x,"y":2,"z":z,"x0":3,"y0":6,"z0":3,"x1":5,"y1":8,"z1":5});
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        args
    };
    for (x, z) in [(4, 4), (6, 4)] {
        call(&a, "set", json!({"x":x,"y":2,"z":z,"material":"stone"}));
        call(&a, "carve", hole(x, z, json!({})));
        call(
            &a,
            "embed",
            hole(x, z, json!({"material":"lamp[lit=false]"})),
        );
    }
    let rich = call(&a, "contents", json!({"x":4,"y":2,"z":4}));
    let made = call(
        &a,
        "assemble",
        json!({"x1":4,"y1":2,"z1":4,"x2":4,"y2":2,"z2":4,"label":"lamp block"}),
    );
    let id = made["id"].as_u64().unwrap();

    // Make the two grids alias the same part id, as a merge from two
    // restored or copied grids can.
    let mut state = call(&a, "world.save", json!({}))["state"].clone();
    let carved = state["grid"]["carved"].as_array_mut().unwrap();
    let world_cell = carved
        .iter_mut()
        .find(|entry| entry["cell"] == json!([6, 2, 4]))
        .unwrap();
    assert_eq!(world_cell["parts"][0][0], 2);
    world_cell["parts"][0][0] = json!(1);
    call(&a, "world.restore", json!({"state": state}));

    let docked = call(&a, "dock", json!({"id":id}));
    assert_eq!(docked["docked"], 1);
    let docked_cell = call(&a, "contents", json!({"x":4,"y":2,"z":4}));
    let world_cell = call(&a, "contents", json!({"x":6,"y":2,"z":4}));
    assert_eq!(world_cell["parts"][0]["part"], 1);
    assert_eq!(docked_cell["parts"][0]["part"], 3);
    assert_eq!(docked_cell["parts"][0]["block"], "lamp[lit=false]");
    assert_eq!(docked_cell["host"], rich["host"]);
    assert_eq!(
        docked_cell["parts"][0]["subcells"],
        rich["parts"][0]["subcells"]
    );

    // The merged grid has unique ids, so it checkpoints and restores cleanly.
    let merged = call(&a, "world.save", json!({}))["state"].clone();
    call(&a, "world.restore", json!({"state": merged}));
    assert_eq!(
        call(&a, "contents", json!({"x":4,"y":2,"z":4}))["parts"][0]["part"],
        3
    );
    assert_eq!(
        call(&a, "contents", json!({"x":6,"y":2,"z":4}))["parts"][0]["part"],
        1
    );
}

#[test]
fn dock_refuses_a_carved_target_without_losing_either_side() {
    let settings = json!({
        "preset": "empty",
        "size": [16, 16, 16],
        "blocks": [
            r#"{"name":"lamp","id":20,"embed":{"into":["*"]}}"#,
        ],
    });
    let a = start_with(Arc::new(MemoryStore::new()), settings);
    let hole = |extra: Value| {
        let mut args = json!({"x":4,"y":2,"z":4,"x0":3,"y0":6,"z0":3,"x1":5,"y1":8,"z1":5});
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        args
    };
    call(&a, "set", json!({"x":4,"y":2,"z":4,"material":"stone"}));
    call(&a, "carve", hole(json!({})));
    call(&a, "embed", hole(json!({"material":"lamp"})));
    let made = call(
        &a,
        "assemble",
        json!({"x1":4,"y1":2,"z1":4,"x2":4,"y2":2,"z2":4,"label":"lamp block"}),
    );
    let id = made["id"].as_u64().unwrap();
    let assembly_before = call(&a, "world.save", json!({}))["state"]["assemblies"][0].clone();

    // Put a carved cell where the assembly would land.
    call(&a, "set", json!({"x":4,"y":2,"z":4,"material":"stone"}));
    call(&a, "carve", hole(json!({})));
    call(&a, "embed", hole(json!({"material":"lamp"})));
    let target_before = call(&a, "contents", json!({"x":4,"y":2,"z":4}));

    assert!(a.call_json("dock", &json!({"id":id})).is_err());
    let target_after = call(&a, "contents", json!({"x":4,"y":2,"z":4}));
    assert_eq!(target_after, target_before);
    let state = call(&a, "world.save", json!({}))["state"].clone();
    assert_eq!(
        state["assemblies"][0]["grid"]["carved"],
        assembly_before["grid"]["carved"]
    );
    assert_eq!(
        call(&a, "assemblies", json!({}))["assemblies"][0]["cells"],
        1
    );
}

#[test]
fn split_carries_rich_payload_sockets_and_invalidates_joints() {
    let settings = json!({
        "preset": "empty",
        "size": [16, 16, 16],
        "random_tick_speed": 0,
        "blocks": [
            CHEST,
            r#"{"name":"lamp","id":20,"properties":{"lit":["false","true"]},"embed":{"into":["*"]}}"#,
            r#"{"name":"water","id":30,"layer":"translucent","fluid":{"rate":1}}"#,
            r#"{"name":"gravel","id":50,"falls":true}"#,
        ],
    });
    let store: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let a = start_with(store.clone(), settings.clone());
    let chest_cell = [2, 2, 4];
    let gravel_cell = [3, 2, 4];
    let rich_cell = [4, 2, 4];
    let stone_cell = [5, 2, 4];
    call(
        &a,
        "set",
        json!({"x":chest_cell[0],"y":chest_cell[1],"z":chest_cell[2],"material":"chest"}),
    );
    call(
        &a,
        "add_items",
        json!({"x":chest_cell[0],"y":chest_cell[1],"z":chest_cell[2],"item":"apple","count":4}),
    );
    call(
        &a,
        "set",
        json!({"x":gravel_cell[0],"y":gravel_cell[1],"z":gravel_cell[2],"material":"gravel"}),
    );
    for (cell, material) in [(rich_cell, "stone"), (stone_cell, "stone")] {
        call(
            &a,
            "set",
            json!({"x":cell[0],"y":cell[1],"z":cell[2],"material":material}),
        );
    }
    let carved = call(
        &a,
        "carve",
        json!({"x":rich_cell[0],"y":rich_cell[1],"z":rich_cell[2],
            "x0":1,"y0":1,"z0":1,"x1":4,"y1":4,"z1":4}),
    );
    let revision = carved["revision"].clone();
    let lamp = call(
        &a,
        "embed",
        json!({"x":rich_cell[0],"y":rich_cell[1],"z":rich_cell[2],"material":"lamp[lit=true]",
            "x0":1,"y0":1,"z0":1,"x1":2,"y1":2,"z1":2,"revision":revision}),
    )["part"]
        .as_u64()
        .unwrap();
    let revision = call(
        &a,
        "contents",
        json!({"x":rich_cell[0],"y":rich_cell[1],"z":rich_cell[2]}),
    )["revision"]
        .clone();
    call(
        &a,
        "pour",
        json!({"x":rich_cell[0],"y":rich_cell[1],"z":rich_cell[2],"sx":3,"sy":1,"sz":3,
            "fluid":"water","amount":5,"revision":revision}),
    );
    let rich_before = call(
        &a,
        "contents",
        json!({"x":rich_cell[0],"y":rich_cell[1],"z":rich_cell[2]}),
    );
    let rich_water =
        call(&a, "world.save", json!({}))["state"]["grid"]["carved"][0]["water"].clone();

    // Ticks on both sides of the split plane travel with their cells.
    let mut before = call(&a, "world.save", json!({}))["state"].clone();
    let original = before.clone();
    let mut duplicate = original.clone();
    duplicate["ticks"]["queue"]
        .as_array_mut()
        .unwrap()
        .push(json!([9, rich_cell]));
    assert!(
        a.call_json("world.restore", &json!({"state":duplicate}))
            .is_err()
    );
    assert_eq!(call(&a, "world.save", json!({}))["state"], original);
    let queue = before["ticks"]["queue"].as_array_mut().unwrap();
    queue.push(json!([7, chest_cell]));
    let pocket = queue.iter_mut().find(|t| t[1] == json!(rich_cell)).unwrap();
    assert_eq!(pocket[0], 1);
    pocket[0] = json!(9);
    call(&a, "world.restore", json!({"state": before}));

    let made = call(
        &a,
        "assemble",
        json!({"x1":2,"y1":2,"z1":4,"x2":5,"y2":2,"z2":4,"label":"row"}),
    );
    assert_eq!(made["cells"], 4);
    let id = made["id"].as_u64().unwrap();
    call(
        &a,
        "assembly_socket",
        json!({"id":id,"name":"hinge","x":0,"y":0,"z":0,"px":0.5,"py":0.5,"pz":0.5}),
    );
    call(
        &a,
        "assembly_socket",
        json!({"id":id,"name":"tip","x":2,"y":0,"z":0,"px":2.5,"py":0.5,"pz":0.5}),
    );
    let sockets_before =
        call(&a, "world.save", json!({}))["state"]["assemblies"][0]["sockets"].clone();
    assert_eq!(sockets_before.as_array().unwrap().len(), 2);

    // A second assembly joins the high socket so the split has a live joint
    // to invalidate.
    call(&a, "set", json!({"x":10,"y":2,"z":10,"material":"stone"}));
    let other = call(
        &a,
        "assemble",
        json!({"x1":10,"y1":2,"z1":10,"x2":10,"y2":2,"z2":10,"label":"other"}),
    )["id"]
        .as_u64()
        .unwrap();
    call(
        &a,
        "assembly_socket",
        json!({"id":other,"name":"dock","x":0,"y":0,"z":0}),
    );
    call(
        &a,
        "assembly_join",
        json!({"a":id,"socket_a":"tip","b":other,"socket_b":"dock","name":"arm","kind":"fixed"}),
    );
    assert_eq!(
        call(&a, "assembly_joints", json!({}))["joints"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let before_split = call(&a, "world.save", json!({}))["state"].clone();

    // A plane outside the solid cells fails without changing either side.
    assert!(
        a.call_json("assembly_split", &json!({"id":id,"axis":"x","at":99}))
            .is_err()
    );
    let after_failed = call(&a, "world.save", json!({}))["state"].clone();
    assert_eq!(after_failed["assemblies"], before_split["assemblies"]);
    assert_eq!(after_failed["joints"], before_split["joints"]);

    let split = call(
        &a,
        "assembly_split",
        json!({"id":id,"axis":"x","at":2,"label":"half"}),
    );
    let new_id = split["new_id"].as_u64().unwrap();
    assert_ne!(new_id, id);
    assert_eq!(split["cells"], json!([2, 2]));
    assert_eq!(split["sockets"], json!([1, 1]));
    assert_eq!(split["removed_joints"][0]["name"], "arm");
    let effects = split["effects"].as_array().unwrap();
    assert!(
        effects
            .iter()
            .any(|e| e["effect"] == "remove_mesh_joint" && e["name"] == "arm")
    );
    let low_mesh = effects
        .iter()
        .find(|e| e["effect"] == "mesh" && e["name"] == format!("assembly/{id}"))
        .unwrap();
    let high_mesh = effects
        .iter()
        .find(|e| e["effect"] == "mesh" && e["name"] == format!("assembly/{new_id}"))
        .unwrap();
    assert_eq!(low_mesh["member"]["incarnation"], 2);
    assert_eq!(low_mesh["member"]["shape_revision"], 4);
    assert!(low_mesh["member"]["sockets"].get("hinge").is_some());
    assert!(low_mesh["member"]["sockets"].get("tip").is_none());
    assert_eq!(high_mesh["member"]["incarnation"], 1);
    assert!(high_mesh["member"]["sockets"].get("tip").is_some());
    assert!(high_mesh["member"]["sockets"].get("hinge").is_none());
    assert_eq!(
        high_mesh["member"]["sockets"]["tip"]["anchor"],
        sockets_before[1]["anchor"]
    );
    assert_eq!(call(&a, "assembly_joints", json!({}))["joints"], json!([]));

    let state = call(&a, "world.save", json!({}))["state"].clone();
    let pieces = state["assemblies"].as_array().unwrap();
    assert_eq!(pieces.len(), 3);
    let low = pieces.iter().find(|p| p["id"] == id).unwrap();
    let high = pieces.iter().find(|p| p["id"] == new_id).unwrap();
    assert_eq!(low["label"], "row");
    assert_eq!(high["label"], "half");
    // Rich carved cell is local [0,0,0] of the new high piece and keeps its
    // part, host, water volume and id.
    assert_eq!(high["grid"]["carved"][0]["cell"], json!([0, 0, 0]));
    assert_eq!(high["grid"]["carved"][0]["parts"][0][0], json!(lamp));
    assert_eq!(
        high["grid"]["carved"][0]["host"],
        json!(mask_words(&rich_before["host"]))
    );
    assert_eq!(high["grid"]["carved"][0]["water"], rich_water);
    // The moved bearing cell is local [0,0,0] while its body-frame anchor
    // stays exactly where it was.
    let tip = high["sockets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "tip")
        .unwrap();
    assert_eq!(tip["cell"], json!([0, 0, 0]));
    assert_eq!(tip["anchor"], sockets_before[1]["anchor"]);
    assert_eq!(low["entities"].as_array().unwrap().len(), 1);
    assert_eq!(low["entities"][0][0], json!([0, 0, 0]));
    assert!(
        low["ticks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t[0] == json!([0, 0, 0]) && t[1] == 7)
    );
    assert!(
        high["ticks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t[0] == json!([0, 0, 0]) && t[1] == 9)
    );

    // Restore in a fresh module and reconnect the moved socket explicitly;
    // the old joint name is free and the new endpoint names the new member.
    drop(a);
    let b = start_with(store, settings);
    call(&b, "world.restore", json!({"state": state}));
    assert_eq!(
        call(&b, "assemblies", json!({}))["assemblies"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let rejoined = call(
        &b,
        "assembly_join",
        json!({"a":new_id,"socket_a":"tip","b":other,"socket_b":"dock","name":"arm2","kind":"fixed"}),
    );
    assert_eq!(
        rejoined["effects"][0]["a"]["body"],
        format!("assembly/{new_id}")
    );
    assert_eq!(rejoined["effects"][0]["a"]["socket"], "tip");
    call(&b, "assembly_joint_remove", json!({"id":rejoined["id"]}));

    // Both pieces dock losslessly into the original four cells.
    let low_docked = call(&b, "dock", json!({"id":id}));
    let high_docked = call(&b, "dock", json!({"id":new_id}));
    assert_eq!(low_docked["docked"], 2);
    assert_eq!(high_docked["docked"], 2);
    assert_eq!(
        call(
            &b,
            "block_entity",
            json!({"x":chest_cell[0],"y":chest_cell[1],"z":chest_cell[2]})
        )["contents"],
        "apple x4"
    );
    assert_eq!(block(&b, gravel_cell), 50, "gravel stays in its world cell");
    let rich_after = call(
        &b,
        "contents",
        json!({"x":rich_cell[0],"y":rich_cell[1],"z":rich_cell[2]}),
    );
    assert_eq!(rich_after["parts"][0]["part"], lamp);
    assert_eq!(rich_after["host"], rich_before["host"]);
    assert_eq!(rich_after["water"]["volume"], 5);
    assert_eq!(block(&b, stone_cell), 1);
    let after = call(&b, "world.save", json!({}))["state"].clone();
    assert!(
        after["ticks"]["queue"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t[1] == json!(chest_cell))
    );
    assert!(
        after["ticks"]["queue"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t[1] == json!(rich_cell))
    );
    call(&b, "world.restore", json!({"state": after}));
}

#[test]
fn splitting_a_dynamic_assembly_inherits_the_rigid_velocity_field_at_each_piece() {
    let a = start(Arc::new(MemoryStore::new()));
    for x in 0..3 {
        call(&a, "set", json!({"x":x,"y":1,"z":0,"material":"stone"}));
    }
    let made = call(
        &a,
        "assemble",
        json!({"x1":0,"y1":1,"z1":0,"x2":2,"y2":1,"z2":0,"label":"bar","authority":"dynamic"}),
    );
    let id = made["id"].as_u64().unwrap();
    let mut state = call(&a, "world.save", json!({}))["state"].clone();
    let bar = state["assemblies"][0].as_object_mut().unwrap();
    bar["velocity"] = json!([1.0, 2.0, 3.0]);
    bar["angular_velocity"] = json!([0.0, 0.0, 2.0]);
    call(&a, "world.restore", json!({"state": state}));

    let split = call(&a, "assembly_split", json!({"id":id,"axis":"x","at":2}));
    let new_id = split["new_id"].as_u64().unwrap();
    let state = call(&a, "world.save", json!({}))["state"].clone();
    let low = state["assemblies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .unwrap();
    let high = state["assemblies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == new_id)
        .unwrap();
    let low_velocity = low["velocity"].as_array().unwrap();
    let high_velocity = high["velocity"].as_array().unwrap();
    // Low piece centre is x -0.5 from the old centre, high is x +1.
    // omega (0,0,2) x (-0.5,0,0) = (0,-1,0); x (1,0,0) = (0,2,0).
    for (got, want) in low_velocity.iter().zip([1.0, 1.0, 3.0]) {
        assert!(
            (got.as_f64().unwrap() - want).abs() < 1e-5,
            "{low_velocity:?}"
        );
    }
    for (got, want) in high_velocity.iter().zip([1.0, 4.0, 3.0]) {
        assert!(
            (got.as_f64().unwrap() - want).abs() < 1e-5,
            "{high_velocity:?}"
        );
    }
    // Both pieces carry the same angular velocity and keep mass in the same
    // proportions: linear momentum equals the old whole bar.
    assert_eq!(low["angular_velocity"], json!([0.0, 0.0, 2.0]));
    assert_eq!(high["angular_velocity"], json!([0.0, 0.0, 2.0]));
    let low_mesh = split["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["effect"] == "mesh" && e["name"] == format!("assembly/{id}"))
        .unwrap();
    let high_mesh = split["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["effect"] == "mesh" && e["name"] == format!("assembly/{new_id}"))
        .unwrap();
    let lm = low_mesh["body"]["mass"].as_f64().unwrap();
    let hm = high_mesh["body"]["mass"].as_f64().unwrap();
    assert!((lm / hm - 2.0).abs() < 1e-3, "{lm} {hm}");
    let old_momentum = [lm + hm, 0.0, 0.0];
    let new_momentum = [
        lm * low_velocity[0].as_f64().unwrap() + hm * high_velocity[0].as_f64().unwrap(),
        lm * low_velocity[1].as_f64().unwrap() + hm * high_velocity[1].as_f64().unwrap(),
        lm * low_velocity[2].as_f64().unwrap() + hm * high_velocity[2].as_f64().unwrap(),
    ];
    assert!((new_momentum[0] - old_momentum[0]).abs() < 1e-2);
    assert!((new_momentum[1] - 2.0 * (lm + hm)).abs() < 1e-2);
    assert!((new_momentum[2] - 3.0 * (lm + hm)).abs() < 1e-2);
    // The pieces report body-frame centres relative to their own pivots.
    assert_eq!(
        low_mesh["member"]["center_of_mass"],
        json!([-0.5, 0.5, 0.0])
    );
    assert_eq!(
        high_mesh["member"]["center_of_mass"],
        json!([1.0, 0.5, 0.0])
    );
}
#[test]
fn seats_keep_their_bearing_cell_through_growth_saves_and_checkpoint_checks() {
    let store: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let a = start(store.clone());
    for x in 0..4 {
        for z in 0..4 {
            call(&a, "set", json!({"x":x,"y":1,"z":z,"material":"stone"}));
            call(&a, "set", json!({"x":8 + x,"y":1,"z":z,"material":"wood"}));
        }
    }
    let chassis = call(
        &a,
        "assemble",
        json!({"x1":0,"y1":1,"z1":0,"x2":3,"y2":1,"z2":3,"label":"chassis"}),
    )["id"]
        .as_u64()
        .unwrap();
    let deck = call(
        &a,
        "assemble",
        json!({"x1":8,"y1":1,"z1":0,"x2":11,"y2":1,"z2":3,"label":"deck"}),
    )["id"]
        .as_u64()
        .unwrap();
    call(
        &a,
        "assembly_place",
        json!({"id":chassis,"x":10.0,"y":5.0,"z":10.0,"yaw":0.0}),
    );
    call(
        &a,
        "assembly_place",
        json!({"id":deck,"x":14.0,"y":5.0,"z":10.0,"yaw":0.0}),
    );
    call(
        &a,
        "assembly_authority",
        json!({"id":deck,"authority":"dynamic"}),
    );
    call(
        &a,
        "assembly_socket",
        json!({"id":chassis,"name":"base","x":3,"y":0,"z":2,"px":4.0,"py":0.5,"pz":2.5,"ax":0.0,"ay":0.0,"az":1.0}),
    );
    call(
        &a,
        "assembly_socket",
        json!({"id":deck,"name":"bearing","x":0,"y":0,"z":2,"px":0.0,"py":0.5,"pz":2.5,"ax":0.0,"ay":0.0,"az":1.0}),
    );
    let joint = call(
        &a,
        "assembly_join",
        json!({"a":deck,"socket_a":"bearing","b":chassis,"socket_b":"base","name":"lift","kind":"hinge"}),
    )["id"]
        .as_u64()
        .unwrap();

    // A seat needs a solid bearing cell and a hinge on the assembly.
    assert!(
        a.call_json(
            "assembly_seat",
            &json!({"id":chassis,"name":"floating","x":0,"y":1,"z":0,"joint":joint})
        )
        .is_err()
    );
    let seat = call(
        &a,
        "assembly_seat",
        json!({"id":chassis,"name":"driver","x":1,"y":0,"z":1,"joint":joint,
            "speed":45.0,"px":0.5,"py":2.0,"pz":0.5,"ex":0.0,"ey":0.0,"ez":-2.5}),
    );
    assert_eq!(seat["seat"], "driver");
    assert_eq!(seat["cell"], json!([1, 0, 1]));
    assert_eq!(seat["joint"], joint);
    assert_eq!(seat["speed"], 45.0);
    let anchor = seat["anchor"].clone();
    assert!(
        a.call_json(
            "assembly_set",
            &json!({"id":chassis,"x":1,"y":0,"z":1,"material":"air"})
        )
        .is_err(),
        "the seat's bearing cell cannot be edited"
    );

    // Growing toward negative local coordinates shifts the bearing cell and
    // keeps the seat anchor in the same body frame.
    let grown = call(
        &a,
        "assembly_set",
        json!({"id":chassis,"x":-1,"y":0,"z":0,"material":"stone"}),
    );
    assert_eq!(grown["changed"], 1);
    let state = call(&a, "world.save", json!({}))["state"].clone();
    let saved_chassis = |state: &Value| {
        state["assemblies"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == chassis)
            .unwrap()
            .clone()
    };
    let stored = saved_chassis(&state);
    assert_eq!(stored["seats"][0]["name"], "driver");
    assert_eq!(stored["seats"][0]["cell"], json!([2, 0, 1]));
    assert_eq!(stored["seats"][0]["anchor"], anchor);
    assert_eq!(stored["seats"][0]["joint"], joint);
    assert_eq!(stored["seats"][0]["speed"], 45.0);
    assert!(
        a.call_json(
            "assembly_set",
            &json!({"id":chassis,"x":2,"y":0,"z":1,"material":"air"})
        )
        .is_err(),
        "the shifted seat cell stays protected"
    );

    // Checkpoints reject a seat without a solid bearing cell.
    let mut bad = state.clone();
    let entry = bad["assemblies"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| entry["id"] == chassis)
        .unwrap();
    entry["seats"][0]["cell"] = json!([99, 0, 0]);
    assert!(
        a.call_json("world.restore", &json!({"state": bad}))
            .is_err()
    );
    assert_eq!(
        saved_chassis(&call(&a, "world.save", json!({}))["state"])["seats"][0]["cell"],
        json!([2, 0, 1])
    );

    // A good checkpoint restores the seat and still protects its cell.
    drop(a);
    let b = start(store);
    call(&b, "world.restore", json!({"state": state}));
    let stored = saved_chassis(&call(&b, "world.save", json!({}))["state"]);
    assert_eq!(stored["seats"][0]["cell"], json!([2, 0, 1]));
    assert_eq!(stored["seats"][0]["anchor"], anchor);
    assert!(
        b.call_json(
            "assembly_set",
            &json!({"id":chassis,"x":2,"y":0,"z":1,"material":"air"})
        )
        .is_err()
    );
    call(
        &b,
        "assembly_seat_remove",
        json!({"id":chassis,"name":"driver"}),
    );
    assert_eq!(
        call(
            &b,
            "assembly_set",
            json!({"id":chassis,"x":2,"y":0,"z":1,"material":"air"})
        )["changed"],
        1
    );
}

#[test]
fn stock_shapes_turn_with_a_saved_assembly() {
    let store: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let a = start(store.clone());
    let shapes = [
        ("full", "cube"),
        ("slab", "slab"),
        ("top_slab", "top slab"),
        ("post", "post"),
        ("stairs", "stair east"),
        ("stair west", "stair south"),
        ("stair north", "stair west"),
        ("stair east", "stair north"),
        ("ramp", "ramp east"),
        ("ramp west", "ramp south"),
        ("ramp north", "ramp west"),
        ("ramp east", "ramp north"),
    ];
    for (i, (name, _)) in shapes.iter().enumerate() {
        let x = 8 + i;
        call(&a, "set", json!({"x":x,"y":3,"z":16,"material":"stone"}));
        call(&a, "shape", json!({"x":x,"y":3,"z":16,"shape":name}));
    }
    let made = call(
        &a,
        "assemble",
        json!({"x1":8,"y1":3,"z1":16,"x2":19,"y2":3,"z2":16}),
    );
    let id = &made["id"];
    call(
        &a,
        "assembly_motion",
        json!({"id":id,"vx":0,"vy":0,"vz":0,"turn":180.0}),
    );
    ticks(&a, 30, 1.0 / 60.0);
    let state = call(&a, "world.save", json!({}))["state"].clone();
    drop(a);
    let b = start(store);
    call(&b, "world.restore", json!({"state":state}));
    let docked = call(&b, "dock", json!({"id":id}));
    assert_eq!(docked["docked"], shapes.len());
    let x = &docked["min"][0];
    let z = docked["max"][2].as_i64().unwrap();
    for (i, (_, expected)) in shapes.iter().enumerate() {
        let cell = call(&b, "get", json!({"x":x,"y":3,"z":z-i as i64}));
        assert_eq!(cell["shape"], *expected, "cell {i} in {docked}");
    }
}

#[test]
fn bounded_trip_resumes_on_both_legs_and_parks_at_exact_origin() {
    for hz in [30, 60, 120] {
        let mut player = start(Arc::new(MemoryStore::default()));
        let id = deck(&player);
        let snapshot = |p: &NativeModule| call(p, "world.save", json!({}))["state"].clone();
        let home = snapshot(&player);
        let trip = json!({"id":id,"dx":0,"dy":0,"dz":2,"turn":36,"seconds":2,"return_home":true});
        let begun = call(&player, "assembly_trip", trip.clone());
        assert_eq!(begun["duration"], 4.0);
        let dt = 1. / hz as f32;
        for second in 1..=4 {
            let poses = ticks(&player, hz, dt);
            assert_eq!(poses.len(), hz);
            let saved = snapshot(&player);
            let deck = &saved["assemblies"][0];
            let dz = if second <= 2 { second } else { 4 - second };
            let z = home["assemblies"][0]["position"][2].as_f64().unwrap() + dz as f64;
            assert!(
                (deck["position"][2].as_f64().unwrap() - z).abs() < 1e-5,
                "{deck}"
            );
            if second == 4 {
                assert_eq!(saved, home);
                break;
            }
            assert_eq!(saved["version"], 7);
            assert!(player.call_json("assembly_trip", &trip).is_err());
            assert!(player.call_json("dock", &json!({"id":id})).is_err());
            assert_eq!(snapshot(&player), saved);
            drop(player);
            player = start(Arc::new(MemoryStore::default()));
            call(&player, "world.restore", json!({"state":saved}));
        }
        assert!(ticks(&player, 60, dt).is_empty());
        call(&player, "dock", json!({"id":id}));
        assert_eq!(block(&player, [5, 4, 5]), 40);
    }
}

#[test]
fn bounded_trip_rejects_bad_clocks_and_stops_when_another_action_takes_over() {
    let player = start(Arc::new(MemoryStore::default()));
    let id = deck(&player);
    let snapshot = || call(&player, "world.save", json!({}))["state"].clone();
    let home = snapshot();
    let trip = json!({"id":id,"dx":1,"dy":2,"dz":3,"turn":90,"seconds":1,"return_home":false});
    for (key, value) in [
        ("seconds", json!(0)),
        ("seconds", json!(3601)),
        ("turn", json!(1500)),
        ("dx", json!(300)),
        ("return_home", json!(1)),
    ] {
        let mut bad = trip.clone();
        bad[key] = value;
        assert!(player.call_json("assembly_trip", &bad).is_err());
        assert_eq!(snapshot(), home);
    }
    call(&player, "assembly_trip", trip.clone());
    ticks(&player, 2, 0.15);
    let active = snapshot();
    for (path, value) in [
        ("/assemblies/0/trip/elapsed", json!(-1)),
        ("/assemblies/0/trip/elapsed", json!(0.51)),
        ("/assemblies/0/trip/return_home", json!("sure")),
        ("/assemblies/0/trip/seconds", json!(0.1)),
        ("/assemblies/0/velocity/1", json!(-1)),
        ("/assemblies/0/position/2", json!(-1)),
        ("/assemblies/0/trip", Value::Null),
        ("/grid/next_source", Value::Null),
        ("/version", json!(5)),
    ] {
        let mut bad = active.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(
            player
                .call_json("world.restore", &json!({"state":bad}))
                .is_err(),
            "{path}"
        );
        assert_eq!(snapshot(), active);
    }
    let mut missing = active.clone();
    missing["grid"]
        .as_object_mut()
        .unwrap()
        .remove("next_source");
    assert!(
        player
            .call_json("world.restore", &json!({"state":missing}))
            .is_err()
    );
    assert_eq!(snapshot(), active);
    call(
        &player,
        "assembly_motion",
        json!({"id":id,"vx":0,"vy":0,"vz":0}),
    );
    let parked = snapshot();
    assert!(parked["assemblies"][0].get("trip").is_none());
    ticks(&player, 50, 0.1);
    assert_eq!(snapshot(), parked);
    call(&player, "assembly_trip", trip.clone());
    call(
        &player,
        "assembly_place",
        json!({"id":id,"x":1,"y":3,"z":5,"yaw":0}),
    );
    ticks(&player, 20, 0.1);
    assert_eq!(snapshot()["assemblies"][0]["position"], json!([1., 3., 5.]));
    call(&player, "assembly_trip", trip);
    ticks(&player, 7, 0.17);
    let state = snapshot();
    assert_eq!(state["assemblies"][0]["position"], json!([2., 5., 8.]));
    assert_eq!(state["assemblies"][0]["velocity"], json!([0., 0., 0.]));
    assert!(ticks(&player, 4, 0.17).is_empty());
}

#[test]
fn malformed_inventory_and_member_payloads_never_replace_live_cells() {
    let m = start(Arc::new(MemoryStore::new()));
    deck(&m);
    call(&m, "set", json!({"x":20,"y":3,"z":4,"material":"chest"}));
    call(
        &m,
        "add_items",
        json!({"x":20,"y":3,"z":4,"item":"oar","count":3}),
    );
    let save = || call(&m, "world.save", json!({}))["state"].clone();
    let before = save();
    let mut seed = before.clone();
    let on_board = seed["assemblies"][0]["entities"][0].clone();
    let ashore = seed["entities"]["by_cell"][0].clone();
    let at = on_board[0].clone();
    seed["entities"]["by_cell"][0][1]["items"][0]["count"] = json!(2);
    seed["grid"]["paint_versions"] = json!([]);
    for (path, wrong) in [
        ("/grid/paint_versions", json!([[[20, 3, 4], u64::MAX]])),
        ("/entities/by_cell", json!([ashore, ashore])),
        ("/entities/by_cell/0/0", json!([-1, 3, 4])),
        ("/entities/by_cell/0/1/kind", json!("boat")),
        ("/entities/by_cell/0/1/items", json!([])),
        ("/entities/by_cell/0/1/items/0/count", json!(0)),
        ("/entities/by_cell/0/1/items/0/item", json!("")),
        ("/entities/by_cell/0/1/data", json!({"":"bad"})),
        ("/assemblies/0/entities", json!([on_board, on_board])),
        ("/assemblies/0/entities/0/0", json!([0, 0, 0])),
        ("/assemblies/0/entities/0/1/items/0/count", json!(65)),
        (
            "/assemblies/0/entities/0/1/data",
            json!({"text":"a".repeat(4096)}),
        ),
        ("/assemblies/0/ticks", json!([[at, 2], [at, 3]])),
        ("/assemblies/0/ticks", json!([[[1, 100, 0], 2]])),
        ("/assemblies/0/ticks", json!([[at, 1u64 << 32]])),
        ("/assemblies/0/id", json!(u64::MAX)),
        ("/assemblies/0/shape_revision", json!(u64::MAX)),
        ("/assemblies/0/rotation", json!([0, 0, 0, 0])),
        ("/assemblies/0/grid/min", json!([-32, 0, 0])),
        ("/grid/next_part", json!(u64::MAX)),
        ("/settings/blocks/0", json!(CHEST.replace("chest", "trunk"))),
        ("/active_seed", json!("7")),
    ] {
        let mut broken = seed.clone();
        *broken
            .pointer_mut(path)
            .unwrap_or_else(|| panic!("fixture lacks {path}")) = wrong;
        assert!(
            m.call_json("world.restore", &json!({"state":broken}))
                .is_err(),
            "{path}"
        );
        assert_eq!(save(), before, "{path}");
    }
    seed["settings"]["blocks"][0] =
        json!(CHEST.replace(r#""id":40"#, r##""id":40,"color":"#778899""##));
    call(&m, "world.restore", json!({"state":seed}));
    assert_eq!(save()["entities"]["by_cell"][0][1]["items"][0]["count"], 2);
}

#[test]
fn guarded_dock_rejects_old_member_shape_pose_and_world_versions() {
    let m = start(Arc::new(MemoryStore::new()));
    let id = deck(&m);
    let member = || call(&m, "assemblies", json!({}))["assemblies"][0].clone();
    let initial = member();
    let edit = |expected: &Value| json!({"id":id,"expected":expected,"x":2,"y":2,"z":2,"material":"stone"});
    let placed = call(&m, "assembly_set", edit(&initial["version"]));
    assert_eq!(placed["version"]["revision"], 2);
    let now = member();
    call(
        &m,
        "assembly_place",
        json!({"id":id,"x":8,"y":4,"z":8,"yaw":0}),
    );
    let snapshot = || call(&m, "world.save", json!({}))["state"].clone();
    let before = snapshot();
    for (op, args) in [
        ("assembly_set", edit(&initial["version"])),
        (
            "assembly_split",
            json!({"id":id,"expected":initial["version"],"axis":"x","plane":2}),
        ),
        ("dock", json!({"id":id,"expected":initial["version"]})),
        (
            "dock",
            json!({"id":id,"expected":now["version"],"expected_pose":now["pose"]}),
        ),
        ("dock", json!({"id":id,"expected_pose":member()["pose"]})),
    ] {
        assert!(m.call_json(op, &args).is_err(), "{op}");
        assert_eq!(snapshot(), before);
    }
    let last = member();
    call(&m, "world.restore", json!({"state":before}));
    assert!(
        m.call_json("dock", &json!({"id":id,"expected":last["version"]}))
            .is_err()
    );
    let live = member();
    let docked = call(
        &m,
        "dock",
        json!({"id":id,"expected":live["version"],"expected_pose":live["pose"]}),
    );
    assert_eq!(docked["docked"], 34);
}

#[test]
fn retired_deck_identity_survives_all_three_restore_paths() {
    let store: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let mut cfg = settings();
    cfg["persistent"] = json!(true);
    let a = start_with(store.clone(), cfg.clone());
    let old = deck(&a);
    let old_version = call(&a, "assemblies", json!({}))["assemblies"][0]["version"].clone();
    call(&a, "dock", json!({"id":old}));
    let save = |m: &NativeModule| call(m, "world.save", json!({}))["state"].clone();
    let snapshot = save(&a);
    assert_eq!(snapshot["version"], 9);
    assert_eq!(snapshot["payload_version"], 3);
    assert_eq!(
        snapshot["next_ids"],
        json!({"assembly":old+1,"joint":1,"fragment":1})
    );
    call(&a, "save", json!({}));
    drop(a);
    for route in ["world.restore", "load", "auto"] {
        let m = if route == "auto" {
            start_with(store.clone(), cfg.clone())
        } else {
            let m = start(store.clone());
            if route == "load" {
                call(&m, "load", json!({}));
            } else {
                call(&m, "world.restore", json!({"state":snapshot}));
            }
            m
        };
        let mut expected = snapshot.clone();
        expected["settings"]["persistent"] = json!(route == "auto");
        assert_eq!(save(&m), expected, "{route}");
        let new = call(
            &m,
            "assemble",
            json!({"x1":4,"y1":3,"z1":4,"x2":11,"y2":4,"z2":7,"label":"ferry"}),
        );
        assert_eq!(new["id"], old + 1);
        let live = save(&m);
        assert!(live.get("next_ids").is_none());
        assert_eq!(live["version"], 3);
        assert!(m.call_json("dock", &json!({"id":old})).is_err());
        assert!(
            m.call_json("dock", &json!({"id":new["id"],"expected":old_version}))
                .is_err()
        );
        assert_eq!(save(&m), live);
        for field in ["payload_version", "next_ids"] {
            let mut broken = snapshot.clone();
            broken.as_object_mut().unwrap().remove(field);
            assert!(
                m.call_json("world.restore", &json!({"state":broken}))
                    .is_err()
            );
            assert_eq!(save(&m), live);
        }
        for (field, bad) in [
            ("assembly", json!(null)),
            ("assembly", json!(old)),
            ("joint", json!(0)),
            ("assembly", json!(1u64 << 53)),
            ("joint", json!(-1)),
            ("fragment", json!(1_000_000_001)),
            ("future", json!(1)),
        ] {
            let mut broken = snapshot.clone();
            broken["next_ids"][field] = bad;
            assert!(
                m.call_json("world.restore", &json!({"state":broken}))
                    .is_err(),
                "{field}"
            );
            assert_eq!(save(&m), live);
        }
    }
}

#[test]
fn broken_fragments_leave_their_ids_reserved_after_reload() {
    let a = start(Arc::new(MemoryStore::new()));
    let float = |m: &NativeModule| {
        call(m, "set", json!({"x":4,"y":4,"z":4,"material":"stone"}));
        call(
            m,
            "fracture",
            json!({"x1":0,"y1":0,"z1":0,"x2":15,"y2":15,"z2":15}),
        )
    };
    assert_eq!(float(&a)["detached_cells"], 1);
    call(
        &a,
        "fragment_set",
        json!({"id":1,"x":0,"y":0,"z":0,"material":"air"}),
    );
    let save = call(&a, "world.save", json!({}));
    assert_eq!(save["state"]["next_ids"]["fragment"], 2);
    let b = start(Arc::new(MemoryStore::new()));
    call(&b, "world.restore", save.clone());
    assert_eq!(float(&b)["detached_cells"], 1);
    assert_eq!(
        call(&b, "world.save", json!({}))["state"]["fragments"][0]["id"],
        2
    );
    let mut exhausted = save;
    exhausted["state"]["next_ids"]["fragment"] = json!(1_000_000_000);
    call(&b, "world.restore", exhausted);
    call(&b, "set", json!({"x":4,"y":4,"z":4,"material":"stone"}));
    let before = call(&b, "world.save", json!({}));
    assert!(
        b.call_json(
            "fracture",
            &json!({"x1":0,"y1":0,"z1":0,"x2":15,"y2":15,"z2":15})
        )
        .is_err()
    );
    assert_eq!(call(&b, "world.save", json!({})), before);
}

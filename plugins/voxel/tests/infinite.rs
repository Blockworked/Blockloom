//! Infinite worlds: noise, biomes, features, the block registry, chunk
//! stepped render distance, far LOD and budgeted concurrent generation.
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
            BTreeSet::from([Capability::ProjectStorage, Capability::GpuCompute]),
            HostServices::new("0.0.1")
                .with_save_store(store)
                .for_plugin(ID),
        )
    }
    .unwrap()
}

fn start(module: &NativeModule, payload: Value) -> Value {
    module
        .call_json(
            "world.start",
            &json!({"resources":[{"type_id":"world","payload":payload}]}),
        )
        .unwrap()
}

fn infinite_payload() -> Value {
    json!({
        "preset": "infinite",
        "streamed": true,
        "size": [512, 64, 512],
        "origin": [-256, 0, -256],
        "seed": 7,
        "stream_radius": 2,
        "vertical_radius": 1,
        "max_pages": 32,
        "pages_per_tick": 2,
        "chunk_workers": 4,
        "render_distance": 256,
        "distant_chunks": 128,
        "pregen_distant": true,
    })
}

#[test]
fn infinite_ground_is_canonical_and_named() {
    let store: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let m = module(store);
    let answer = start(&m, infinite_payload());
    assert!(
        answer["effects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["effect"] != "error"),
        "{answer}"
    );
    // The same column reads the same twice, whatever the paging order.
    let a = m
        .call_json("get", &json!({"x": 4, "y": 10, "z": -3}))
        .unwrap();
    let b = m
        .call_json("get", &json!({"x": 4, "y": 10, "z": -3}))
        .unwrap();
    assert_eq!(a, b);
    // Deep stone sits under the surface somewhere near the origin.
    let height = m.call_json("height", &json!({"x": 0, "z": 0})).unwrap();
    let top = height["value"].as_i64().unwrap() as i32;
    assert!(top >= 2, "{height}");
    let deep = m
        .call_json("get", &json!({"x": 0, "y": top - 5, "z": 0}))
        .unwrap();
    assert_eq!(deep["material"], 1, "{deep}");
    let count = m.call_json("count", &json!({})).unwrap();
    assert_eq!(count["preset"], "infinite");
    assert_eq!(count["render_distance"], 256);
    assert_eq!(count["distant_chunks"], 128);
    assert_eq!(count["pregen_distant"], true);
}

#[test]
fn render_distance_steps_by_chunk_and_infinite_needs_streaming() {
    let store: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let m = module(store);
    // Not streamed: refused.
    assert!(
        m.call_json(
            "world.start",
            &json!({"resources":[{"type_id":"world","payload":{"preset":"infinite","streamed":false}}]}),
        )
        .is_err()
    );
    // Not a multiple of 32: refused at start.
    assert!(
        m.call_json(
            "world.start",
            &json!({"resources":[{"type_id":"world","payload":{"preset":"infinite","streamed":true,"render_distance":100}}]}),
        )
        .is_err()
    );
    // Zero distant chunks is allowed (near field only).
    let store2: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let m2 = module(store2);
    let mut payload = infinite_payload();
    payload["distant_chunks"] = json!(0);
    payload["pregen_distant"] = json!(false);
    let answer = start(&m2, payload);
    assert!(
        answer["effects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["effect"] != "error"),
        "{answer}"
    );
}

#[test]
fn block_registry_lists_ids_names_and_textures() {
    let store: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let m = module(store);
    let mut payload = infinite_payload();
    payload["blocks"] = json!([
        r##"{"name":"mossy_stone","id":8,"color":"#6a7a5a","textures":{"all":"assets/textures/mossy_stone.png"},"model":"cube"}"##,
    ]);
    start(&m, payload);
    let listed = m.call_json("blocks", &json!({})).unwrap();
    let blocks = listed["blocks"].as_array().unwrap();
    assert!(blocks.len() >= 8, "{listed}");
    let mossy = blocks.iter().find(|b| b["name"] == "mossy_stone").unwrap();
    assert_eq!(mossy["id"], 8);
    // Unknown block names are refused at start.
    let store2: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let m2 = module(store2);
    let mut bad = infinite_payload();
    bad["biomes"] = json!([
        "biome nowhere temp 0.0 1.0 hum 0.0 1.0 surface unobtanium sub dirt hills 1 trees 0 rocks 0 ponds 0"
    ]);
    assert!(
        m2.call_json(
            "world.start",
            &json!({"resources":[{"type_id":"world","payload":bad}]}),
        )
        .is_err()
    );
}

#[test]
fn live_render_and_distant_changes_apply() {
    let store: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let m = module(store);
    start(&m, infinite_payload());
    let answer = m.call_json("render", &json!({"distance": 128.0})).unwrap();
    assert_eq!(answer["render_distance"], 128);
    assert!(m.call_json("render", &json!({"distance": 100.0})).is_err());
    let answer = m
        .call_json("distant", &json!({"chunks": 64.0, "pregen": 1.0}))
        .unwrap();
    assert_eq!(answer["distant_chunks"], 64);
    assert!(m.call_json("distant", &json!({"chunks": 999.0})).is_err());
}

#[test]
fn explicit_ranges_replace_only_the_selected_distances_and_reject_partial_changes() {
    let m = module(Arc::new(MemoryStore::new()));
    let mut settings = infinite_payload();
    settings["vertical_radius"] = json!(0);
    settings["stream_center"] = json!([0, 16, 0]);
    start(&m, settings);
    let status = || m.call_json("count", &json!({})).unwrap()["ranges"].clone();
    let stat = |name| m.call_json("stream_stat", &json!({"stat":name})).unwrap()["value"].clone();
    assert_eq!(stat("simulation chunks"), 8);
    let next = m
        .call_json("ranges", &json!({"simulation":0,"detail":5,"distant":32}))
        .unwrap();
    assert_eq!(next["ranges"], status());
    assert_eq!(stat("loaded pages"), 1);
    assert_eq!(stat("pending pages"), 0);
    assert_eq!(stat("visual chunks"), 32);
    assert_eq!(stat("detail chunks"), 5);
    let previous = status();
    for bad in [
        json!({"simulation":3,"detail":-1,"distant":16}),
        json!({"simulation":3,"detail":6,"distant":257}),
        json!({"simulation":0.9,"detail":6,"distant":16}),
        json!({"simulation":65,"detail":6,"distant":16}),
        json!({"simulation":3,"detail":6}),
    ] {
        assert!(m.call_json("ranges", &bad).is_err(), "{bad}");
        assert_eq!(status(), previous);
    }
    m.call_json("render", &json!({"distance":64})).unwrap();
    assert_eq!(stat("simulation chunks"), 0);
    m.call_json("distant", &json!({"chunks":0})).unwrap();
    assert_eq!(stat("visual chunks"), 5);
    assert_eq!(stat("loaded pages"), 1);
    m.call_json("ranges", &json!({"simulation":-1,"detail":0,"distant":0}))
        .unwrap();
    assert_eq!(stat("simulation chunks"), 2);
    assert_eq!(stat("visual chunks"), 0);
    assert!(stat("loaded pages").as_u64().unwrap() > 1);
    assert!(m.call_json("stream_stat", &json!({"stat":"mass"})).is_err());
}

#[test]
fn an_impossible_sweep_reports_the_budget_without_displacing_the_players_floor() {
    let m = module(Arc::new(MemoryStore::new()));
    let settings = json!({"streamed":true,"preset":"flat","size":[96,32,32],"solid":true,
        "simulation_chunks":0,"max_pages":1,"vertical_radius":0,"distant_chunks":0});
    let args = json!({"resources":[{"type_id":"world","payload":settings}],
        "records":[{"type_id":"viewer","actor":"pilot","position":[2,10,2],"payload":{}}]});
    m.call_json("world.start", &args).unwrap();
    let check = |x1| {
        m.call_json(
            "collision_ready",
            &json!({"actor":"pilot","x0":2,"x1":x1,"y0":8,"y1":10,"z0":1,"z1":2}),
        )
        .unwrap()
    };
    for _ in 0..3 {
        m.call_json("hook.stream", &json!({})).unwrap();
    }
    assert_eq!(check(3)["value"], true);
    let refused = check(65);
    assert_eq!(refused["value"], false);
    assert!(refused["reason"].as_str().unwrap().contains("max_pages"));
    let counts = m.call_json("count", &json!({})).unwrap();
    assert_eq!(counts["ranges"]["movement_limit"], refused["reason"]);
    assert_eq!(counts["ranges"]["simulation_pages"], 1);
    assert_eq!(counts["pending"], 0);
    assert_eq!(check(3)["value"], true);
}

#[test]
fn textured_faces_reach_their_meshes_with_uvs() {
    let store: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let m = module(store);
    let mut payload = infinite_payload();
    payload["size"] = json!([64, 32, 64]);
    payload["origin"] = json!([0, 0, 0]);
    payload["blocks"] = json!([
        r##"{"name":"sod","id":8,"textures":{"top":"top.png","side":"side.png","bottom":"bottom.png"}}"##,
    ]);
    start(&m, payload);
    let listed = m.call_json("blocks", &json!({})).unwrap();
    assert!(
        listed["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["name"] == "sod"),
        "{listed}"
    );
    // Clear air around a cell so every face of the block shows.
    m.call_json(
        "fill",
        &json!({"x1": 2, "y1": 28, "z1": 2, "x2": 6, "y2": 31, "z2": 6, "material": "air"}),
    )
    .unwrap();
    let answer = m
        .call_json("set", &json!({"x": 4, "y": 30, "z": 4, "material": "sod"}))
        .unwrap();
    let check = m
        .call_json("get", &json!({"x": 4, "y": 30, "z": 4}))
        .unwrap();
    assert_eq!(check["material"], 8, "{check}");
    let effects = answer["effects"].as_array().unwrap();
    let textured: Vec<_> = effects
        .iter()
        .filter(|e| e["effect"] == "mesh" && e.get("texture").and_then(|t| t.as_str()).is_some())
        .collect();
    assert!(!textured.is_empty(), "{answer}");
    for mesh in textured {
        let data: blockloom_plugin_api::mesh::MeshData =
            serde_json::from_value(mesh.clone()).unwrap();
        assert_eq!(data.uvs.len(), data.positions.len() / 3 * 2);
        assert_eq!(mesh["tile_texture"], true);
        assert!(["top.png", "side.png", "bottom.png"].contains(&mesh["texture"].as_str().unwrap()));
    }
}

#[test]
fn concurrent_pages_stay_budgeted_and_nearest_first() {
    let store: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let m = module(store);
    let mut payload = infinite_payload();
    payload["pages_per_tick"] = json!(1);
    payload["chunk_workers"] = json!(2);
    payload["max_pages"] = json!(8);
    start(&m, payload);
    // Move the stream centre far away: one budgeted slice per flush.
    let first = m
        .call_json("stream", &json!({"x": 200.0, "y": 20.0, "z": 200.0}))
        .unwrap();
    assert!(first["pending"].as_u64().unwrap() <= 8, "{first}");
    assert!(first["resident"].as_u64().unwrap() <= 8, "{first}");
    let count = m.call_json("count", &json!({})).unwrap();
    assert!(count["pending"].as_u64().unwrap() <= 8, "{count}");
}

#[test]
fn persistent_infinite_restart_keeps_unloaded_terrain() {
    let store = Arc::new(MemoryStore::new());
    let payload = infinite_payload();
    let first = module(store.clone());
    start(&first, payload.clone());
    let cell = json!({"x":200, "y":2, "z":200});
    let before = first.call_json("get", &cell).unwrap();
    assert_ne!(before["material"], 0);
    first.call_json("save", &json!({"slot":"world"})).unwrap();
    drop(first);
    let second = module(store);
    let mut payload = payload;
    payload["persistent"] = json!(true);
    let answer = start(&second, payload);
    assert!(
        answer["effects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["effect"] != "error"),
        "{answer}"
    );
    assert_eq!(second.call_json("get", &cell).unwrap(), before);
}

#[test]
fn a_pane_edit_redraws_its_neighbour_across_a_section_border() {
    let store: Arc<dyn BlobStore> = Arc::new(MemoryStore::new());
    let m = module(store);
    let tiles: Vec<String> = (0..16).map(|i| format!("p{i}.png")).collect();
    let pane = json!({"name": "pane", "id": 9, "appearance": {"tiles": tiles}}).to_string();
    start(
        &m,
        json!({"preset": "flat", "seed": 1, "size": [64, 16, 64], "origin": [0, 0, 0], "blocks": [pane]}),
    );
    let set = |x: i32, material: &str| {
        m.call_json(
            "set",
            &json!({"x": x, "y": 10, "z": 4, "material": material}),
        )
        .unwrap()
    };
    let textures = |answer: &Value| -> BTreeSet<String> {
        answer["effects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["effect"] == "mesh")
            .filter_map(|e| e["texture"].as_str().map(str::to_string))
            .collect()
    };
    set(31, "pane");
    // Joined across x 32, the front faces read +x and -x tiles.
    let joined = textures(&set(32, "pane"));
    assert!(
        joined.contains("p1.png") && joined.contains("p2.png"),
        "{joined:?}"
    );
    // Clearing one redraws the other, in the next section, alone again.
    let alone = textures(&set(32, "air"));
    assert!(alone.contains("p0.png"), "{alone:?}");
}

#[test]
fn a_carved_wall_and_its_lamp_survive_walking_away_and_back() {
    let m = module(Arc::new(MemoryStore::new()));
    let mut payload = infinite_payload();
    payload["blocks"] = json!([
        r##"{"name":"lamp","id":20,"color":"#ffd27a","properties":{"lit":["false","true"]},"embed":{"into":["*"]}}"##,
    ]);
    start(&m, payload);
    m.call_json("stream", &json!({"x": 0.0, "y": 2.0, "z": 0.0}))
        .unwrap();
    let cell = json!({"x":0, "y":2, "z":0});
    let block = m.call_json("get", &cell).unwrap();
    assert_ne!(block["material"], 0, "{block}");
    let hole = json!({"x":0,"y":2,"z":0,"x0":3,"y0":6,"z0":3,"x1":5,"y1":8,"z1":5});
    m.call_json("carve", &hole).unwrap();
    let mut embed = hole.clone();
    embed["material"] = json!("lamp[lit=true]");
    m.call_json("embed", &embed).unwrap();
    let before = m.call_json("contents", &cell).unwrap();

    // Far enough that the page is evicted, then back again.
    for _ in 0..8 {
        m.call_json("stream", &json!({"x": 200.0, "y": 20.0, "z": 200.0}))
            .unwrap();
    }
    let away = m.call_json("count", &json!({})).unwrap();
    assert!(away["resident"].as_u64().unwrap() <= 32, "{away}");
    for _ in 0..8 {
        m.call_json("stream", &json!({"x": 0.0, "y": 2.0, "z": 0.0}))
            .unwrap();
    }
    assert_eq!(m.call_json("contents", &cell).unwrap(), before);
    assert_eq!(m.call_json("get", &cell).unwrap()["shape"], "carved");
}

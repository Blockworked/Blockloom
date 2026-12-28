//! Checkpoints and streamed edits through the actual native plugin boundary.
#[path = "live_world/session.rs"]
mod session;

use blockloom_plugin_api::manifest::Capability;
use blockloom_plugin_host::{
    native::NativeModule,
    services::HostServices,
    storage::{BlobOp, BlobStore, DiskStore, MemoryStore, StoreLimits},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc};
const ID: &str = "com.blockworked.voxel";
fn module(store: Arc<dyn BlobStore>) -> NativeModule {
    limited_module(store, StoreLimits::default())
}
fn limited_module(store: Arc<dyn BlobStore>, limits: StoreLimits) -> NativeModule {
    unsafe {
        NativeModule::from_entry(
            blockloom_voxel::blockloom_plugin_entry_v1,
            BTreeSet::from([Capability::ProjectStorage, Capability::GpuCompute]),
            HostServices::new("0.0.1")
                .with_save_store(store)
                .with_limits(limits)
                .for_plugin(ID),
        )
    }
    .unwrap()
}
fn resources(payload: Value) -> Value {
    json!({"resources":[{"type_id":"world","payload":payload}]})
}
fn start(module: &NativeModule, payload: Value) -> Value {
    module
        .call_json("world.start", &resources(payload))
        .unwrap()
}
fn material(module: &NativeModule, cell: [i32; 3]) -> Value {
    module
        .call_json("get", &json!({"x":cell[0],"y":cell[1],"z":cell[2]}))
        .unwrap()
}
#[test]
fn streamed_save_at_the_blob_limit_keeps_the_last_valid_slot() {
    let settings = json!({"preset":"empty","min_cell":[-32,0,0],"size":[64,32,32],"streamed":true,
        "blocks":[r#"{"name":"marker","id":52}"#],"stream_center":[-1,0,0],"persistent":true,"lighting":false,"ticks":false});
    let slot = format!("{ID}/voxel/world.json");
    let edit = |m: &NativeModule, id: u16| {
        m.call_json("set", &json!({"x":-1,"y":0,"z":0,"material":id}))
            .unwrap_or_else(|err| panic!("Material {id}: {err}"))
    };
    let control = Arc::new(MemoryStore::new());
    let reference = module(control.clone());
    let init = start(&reference, settings.clone());
    assert!(
        !init["effects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["effect"] == "error"),
        "startup: {}",
        init["effects"][0]
    );
    edit(&reference, 1);
    let bytes = control.read(&slot).unwrap().unwrap();
    edit(&reference, 52);
    let larger = control.read(&slot).unwrap().unwrap();
    assert_eq!(larger.len(), bytes.len() + 1);

    let store = Arc::new(MemoryStore::new());
    let max_blob_bytes = bytes.len();
    let live = limited_module(
        store.clone(),
        StoreLimits {
            max_blob_bytes,
            ..StoreLimits::default()
        },
    );
    start(&live, settings.clone());
    edit(&live, 1);
    assert_eq!(live.call_json("save", &json!({})).unwrap()["saved"], true);
    assert_eq!(store.read(&slot).unwrap().unwrap(), bytes);
    let result = edit(&live, 52);
    let error = result["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["effect"] == "error")
        .unwrap();
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains(&format!("{max_blob_bytes} byte limit")),
        "{message}"
    );
    assert_eq!(material(&live, [-1, 0, 0])["material"], 52);
    assert!(live.call_json("save", &json!({})).is_err());
    assert_eq!(store.read(&slot).unwrap().unwrap(), bytes);
    live.call_json("load", &json!({})).unwrap();
    assert_eq!(material(&live, [-1, 0, 0])["material"], 1);
    let reopened = module(store);
    start(&reopened, settings);
    assert_eq!(material(&reopened, [-1, 0, 0])["material"], 1);
}

#[test]
fn runtime_saves_survive_a_new_player_and_preview_cannot_touch_them() {
    let store = Arc::new(MemoryStore::new());
    let a = module(store.clone());
    let settings = json!({"size":[32,16,16],"preset":"empty","surface":"smooth","persistent":true});
    start(&a, settings.clone());
    a.call_json(
        "sphere",
        &json!({"x":15,"y":6,"z":6,"radius":2.2,"material":"glow"}),
    )
    .unwrap();
    a.call_json("shape", &json!({"x":15,"y":6,"z":6,"shape":"ramp west"}))
        .unwrap();
    let sample = material(&a, [17, 6, 6]);
    assert!(sample["density"].as_f64().unwrap() > -1.0);
    drop(a);
    let b = module(store.clone());
    let restored = start(&b, settings.clone());
    assert!(
        restored["effects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["effect"] != "error")
    );
    assert_eq!(material(&b, [17, 6, 6]), sample);
    assert_eq!(material(&b, [15, 6, 6])["shape"], "ramp west");
    let before = store.read(&format!("{ID}/voxel/world.json")).unwrap();
    b.call_json(
        "world.start",
        &json!({"preview":true,"resources":[{"type_id":"world","payload":settings}]}),
    )
    .unwrap();
    assert_eq!(material(&b, [15, 6, 6])["material"], 0);
    assert!(b.call_json("save", &json!({})).is_err());
    assert!(b.call_json("load", &json!({})).is_err());
    b.call_json("set", &json!({"x":0,"y":0,"z":0,"material":"stone"}))
        .unwrap();
    assert_eq!(
        store.read(&format!("{ID}/voxel/world.json")).unwrap(),
        before
    );
}
#[test]
fn damaged_or_incompatible_checkpoints_leave_live_terrain_unchanged() {
    let store = Arc::new(MemoryStore::new());
    let a = module(store.clone());
    start(&a, json!({"size":[16,16,16],"preset":"empty"}));
    a.call_json("set", &json!({"x":1,"y":2,"z":3,"material":"wood"}))
        .unwrap();
    a.call_json("save", &json!({"slot":"mine"})).unwrap();
    let mut checkpoint: Value = serde_json::from_slice(
        &store
            .read(&format!("{ID}/voxel/mine.json"))
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    // A page that stops short of its section.
    checkpoint["grid"]["pages"][0]["runs"] = json!([[1, 0], [1, 5]]);
    store
        .commit(&[BlobOp::Write {
            key: format!("{ID}/voxel/mine.json"),
            data: checkpoint.to_string().into_bytes(),
        }])
        .unwrap();
    assert!(a.call_json("load", &json!({"slot":"mine"})).is_err());
    assert_eq!(material(&a, [1, 2, 3])["material"], 5);
    assert!(a.call_json("save", &json!({"slot":"../unsafe"})).is_err());
    a.call_json("save", &json!({"slot":"mine"})).unwrap();
    start(&a, json!({"size":[16,16,16],"preset":"flat"}));
    assert!(a.call_json("load", &json!({"slot":"mine"})).is_err());
}
#[test]
fn a_rejected_disk_save_survives_start_reload_edits_and_stop() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(DiskStore::new(dir.path(), false));
    let key = format!("{ID}/voxel/world.json");
    let settings = json!({"size":[16,16,16],"preset":"empty","persistent":true});
    let args = resources(settings.clone());
    let write = |data: &[u8]| {
        store
            .commit(&[BlobOp::Write {
                key: key.clone(),
                data: data.to_vec(),
            }])
            .unwrap()
    };
    let read = || store.read(&key).unwrap().unwrap();
    let world = module(store.clone());
    start(&world, settings.clone());
    world
        .call_json("set", &json!({"x":1,"y":1,"z":1,"material":"wood"}))
        .unwrap();
    world.call_json("world.stop", &json!({})).unwrap();
    let valid = read();
    let mut foreign: Value = serde_json::from_slice(&valid).unwrap();
    foreign["settings"]["seed"] = json!(123456);
    for bytes in [
        b"{".to_vec(),
        br#"{"version":999}"#.to_vec(),
        foreign.to_string().into_bytes(),
    ] {
        write(&bytes);
        let fresh = module(store.clone());
        fresh.call_json("world.start", &args).unwrap_err();
        let reason = fresh.take_logs();
        assert!(
            format!("{reason:?}").contains("select another save slot"),
            "{reason:?}"
        );
        assert!(fresh.call_json("get", &json!({"x":1,"y":1,"z":1})).is_err());
        fresh.call_json("world.stop", &json!({})).unwrap();
        assert_eq!(read(), bytes);
        write(&valid);
        let running = module(store.clone());
        start(&running, settings.clone());
        write(&bytes);
        assert!(running.call_json("load", &json!({})).is_err());
        assert_eq!(material(&running, [1; 3])["material"], 5);
        running
            .call_json("set", &json!({"x":1,"y":1,"z":1,"material":"air"}))
            .unwrap();
        running.call_json("save", &json!({"slot":"copy"})).unwrap();
        assert!(
            store
                .read(&format!("{ID}/voxel/copy.json"))
                .unwrap()
                .is_some()
        );
        running.call_json("world.stop", &json!({})).unwrap();
        assert_eq!(read(), bytes);
    }
    write(&valid);
    let recovered = module(store);
    start(&recovered, settings);
    assert_eq!(material(&recovered, [1; 3])["material"], 5);
}

#[test]
fn persistent_projects_never_save_a_partial_edit_list() {
    let store = Arc::new(MemoryStore::new());
    let world = module(store.clone());
    let input = resources(json!({"size":[16,16,16],"preset":"empty","persistent":true,
        "edits":["set 1 1 1 wood","set 1 2 3 missing"]}));
    world.call_json("world.start", &input).unwrap_err();
    let reason = world.take_logs();
    assert!(format!("{reason:?}").contains("edit 2"));
    world.call_json("world.stop", &json!({})).unwrap();
    assert!(
        store
            .read(&format!("{ID}/voxel/world.json"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn streamed_pages_stay_bounded_and_unloaded_edits_survive_teleports_and_saves() {
    let store = Arc::new(MemoryStore::new());
    let a = module(store.clone());
    let settings = json!({"streamed":true,"size":[4096,32,4096],"preset":"flat","stream_radius":1,"max_pages":4,"pages_per_tick":1});
    let first = start(&a, settings.clone());
    assert!(
        first["effects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["effect"] == "mesh")
            .count()
            <= 8
    );
    a.call_json("set", &json!({"x":2048,"y":2,"z":2048,"material":"glow"}))
        .unwrap();
    for centre in [
        [2048.0, 0.0, 2048.0],
        [0.0, 0.0, 0.0],
        [2048.0, 0.0, 2048.0],
    ] {
        for _ in 0..5 {
            let result = a
                .call_json(
                    "stream",
                    &json!({"x":centre[0],"y":centre[1],"z":centre[2]}),
                )
                .unwrap();
            assert!(result["resident"].as_u64().unwrap() <= 4);
        }
        assert_eq!(material(&a, [2048, 2, 2048])["material"], 7);
    }
    a.call_json("save", &json!({})).unwrap();
    let b = module(store);
    start(&b, settings);
    b.call_json("load", &json!({})).unwrap();
    assert_eq!(material(&b, [2048, 2, 2048])["material"], 7);
    // Unloaded canonical queries can still see generated terrain.
    assert_eq!(material(&b, [4000, 8, 4000])["material"], 3);
}
#[test]
fn fracture_preserves_supported_and_budgeted_material_and_reloads_fragments() {
    let store = Arc::new(MemoryStore::new());
    let a = module(store.clone());
    let settings = json!({"streamed":true,"size":[64,16,32],"preset":"empty","max_fragments":1,"palette_density":[2500.0]});
    start(&a, settings.clone());
    // A cross-page bridge anchored to the floor, plus two floating islands.
    a.call_json(
        "fill",
        &json!({"x1":14,"y1":0,"z1":4,"x2":14,"y2":4,"z2":4,"material":"stone"}),
    )
    .unwrap();
    a.call_json(
        "fill",
        &json!({"x1":14,"y1":4,"z1":4,"x2":18,"y2":4,"z2":4,"material":"stone"}),
    )
    .unwrap();
    a.call_json("set", &json!({"x":25,"y":6,"z":4,"material":"wood"}))
        .unwrap();
    a.call_json("set", &json!({"x":30,"y":6,"z":4,"material":"wood"}))
        .unwrap();
    let args = json!({"x1":0,"y1":0,"z1":0,"x2":47,"y2":15,"z2":15});
    let result = a.call_json("fracture", &args).unwrap();
    assert_eq!(result["detached_cells"], 1);
    assert_eq!(result["pending"], 1);
    assert_eq!(material(&a, [16, 4, 4])["material"], 1);
    assert_eq!(material(&a, [25, 6, 4])["material"], 0);
    assert_eq!(material(&a, [30, 6, 4])["material"], 5);
    let mesh = result["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "fragment/1")
        .unwrap();
    assert_eq!(mesh["body"]["mass"], 1000.0);
    assert_eq!(mesh["collider_kind"], "convex_hull");
    a.call_json("save", &json!({})).unwrap();
    let b = module(store);
    start(&b, settings);
    let loaded = b.call_json("load", &json!({})).unwrap();
    assert!(
        loaded["effects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"] == "fragment/1")
    );
    let deleted = b
        .call_json(
            "fragment_set",
            &json!({"id":1,"x":0,"y":0,"z":0,"material":"air"}),
        )
        .unwrap();
    assert_eq!(deleted["effects"][0]["effect"], "remove_mesh");
    // The pending island may now become physical; no material disappeared.
    assert_eq!(b.call_json("fracture", &args).unwrap()["detached_cells"], 1);
}
#[test]
fn sparse_gpu_meshes_allocate_only_faces_and_retire_output_on_edits() {
    let a = module(Arc::new(MemoryStore::new()));
    start(
        &a,
        json!({"preset":"empty","size":[16,16,16],"gpu_meshing":true}),
    );
    for (op, args, vertices) in [
        ("set", json!({"x":4,"y":4,"z":4,"material":"stone"}), 36),
        ("set", json!({"x":5,"y":4,"z":4,"material":"glow"}), 60),
        ("set", json!({"x":4,"y":4,"z":4,"material":"air"}), 36),
    ] {
        let result = a.call_json(op, &args).unwrap();
        let meshes: Vec<blockloom_plugin_api::mesh::MeshData> = result["effects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["effect"] == "mesh")
            .map(|e| serde_json::from_value(e.clone()).unwrap())
            .collect();
        assert_eq!(
            meshes
                .iter()
                .map(|m| m.gpu.as_ref().unwrap().vertices)
                .sum::<u32>(),
            vertices
        );
        for mesh in meshes {
            mesh.check().unwrap();
        }
        let count = a.call_json("count", &json!({})).unwrap();
        assert_eq!(
            count["gpu_allocated_bytes"],
            u64::from(vertices) / 6 * 48 + if vertices == 60 { 32 } else { 16 }
        );
    }
    a.call_json("set", &json!({"x":5,"y":4,"z":4,"material":"air"}))
        .unwrap();
    assert_eq!(
        a.call_json("count", &json!({})).unwrap()["gpu_allocated_bytes"],
        0
    );
}

#[test]
fn gpu_cube_quads_merge_boxes_and_keep_material_boundaries() {
    let a = module(Arc::new(MemoryStore::new()));
    start(
        &a,
        json!({"preset":"empty","size":[16,16,16],"gpu_meshing":true}),
    );
    let box_args = json!({"x1":0,"y1":0,"z1":0,"x2":15,"y2":15,"z2":15,"material":"stone"});
    let answer = a.call_json("fill", &box_args).unwrap();
    let mesh = answer["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["effect"] == "mesh")
        .unwrap();
    assert_eq!(mesh["gpu"]["vertices"], 36);
    assert_eq!(
        a.call_json("count", &json!({})).unwrap()["gpu_allocated_bytes"],
        304
    );
    // A different material splits the merged rectangles while the interior stays hidden.
    let answer = a
        .call_json(
            "fill",
            &json!({"x1":8,"y1":0,"z1":0,"x2":15,"y2":15,"z2":15,"material":"dirt"}),
        )
        .unwrap();
    let mesh: blockloom_plugin_api::mesh::MeshData = serde_json::from_value(
        answer["effects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["effect"] == "mesh")
            .unwrap()
            .clone(),
    )
    .unwrap();
    assert_eq!(mesh.gpu.as_ref().unwrap().vertices, 60);
    assert_eq!(mesh.indices.len(), 60);
}

#[test]
fn gpu_mesh_effects_are_bounded_and_ship_checked_kernels() {
    let a = module(Arc::new(MemoryStore::new()));
    let result = start(
        &a,
        json!({"preset":"flat","size":[16,16,16],"gpu_meshing":true}),
    );
    assert!(
        result["effects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["effect"] == "mesh" && e["gpu"]["quads"].is_object())
    );
    assert!(
        result["effects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["effect"] != "gpu_read")
    );
    let mesh = result["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["effect"] == "mesh")
        .unwrap();
    let data: blockloom_plugin_api::mesh::MeshData = serde_json::from_value(mesh.clone()).unwrap();
    data.check().unwrap();
    let vertices = data.gpu.unwrap().vertices;
    assert_eq!(vertices, data.indices.len() as u32);
    assert!(
        vertices < 147456 / 4,
        "flat terrain should pack its active faces"
    );
    let contributions: blockloom_plugin_api::schema::Contributions =
        serde_json::from_str(include_str!("../package/schemas/voxel.json")).unwrap();
    blockloom_plugin_gpu::check::check_kernel(
        &contributions.kernels[0],
        include_str!("../package/kernels/mesh.wgsl"),
    )
    .unwrap();
}

#[test]
fn huge_streamed_bounds_and_rejected_brushes_do_not_allocate_or_mutate_the_world() {
    let a = module(Arc::new(MemoryStore::new()));
    start(
        &a,
        json!({"streamed":true,"size":[1048576,1048576,1048576],"preset":"empty","max_pages":1,"pages_per_tick":1,"stream_radius":0}),
    );
    let at = json!({"x":1048575,"y":1048575,"z":1048575,"material":"stone"});
    a.call_json("set", &at).unwrap();
    assert_eq!(material(&a, [1048575; 3])["material"], 1);
    assert!(
        a.call_json(
            "fill",
            &json!({"x1":0,"y1":0,"z1":0,"x2":1000,"y2":1000,"z2":1000,"material":"glow"})
        )
        .is_err()
    );
    assert_eq!(material(&a, [0; 3])["material"], 0);
    a.call_json("stream", &json!({"x":1048575,"y":1048575,"z":1048575}))
        .unwrap();
    assert_eq!(a.call_json("count", &json!({})).unwrap()["resident"], 1);
    let state = a.call_json("world.save", &json!({})).unwrap();
    a.call_json(
        "set",
        &json!({"x":1048575,"y":1048575,"z":1048575,"material":"air"}),
    )
    .unwrap();
    a.call_json("world.restore", &state).unwrap();
    assert_eq!(material(&a, [1048575; 3])["material"], 1);
}

#[test]
fn preview_pages_finish_in_slices_without_touching_player_storage() {
    let a = module(Arc::new(MemoryStore::new()));
    a.call_json("world.start",&json!({"preview":true,"resources":[{"type_id":"world","payload":{"streamed":true,"persistent":true,"size":[64,16,64],"preset":"flat","max_pages":4,"pages_per_tick":1}}]})).unwrap();
    assert!(
        a.call_json("count", &json!({})).unwrap()["pending"]
            .as_u64()
            .unwrap()
            > 0
    );
    for _ in 0..4 {
        a.call_json("world.preview", &json!({})).unwrap();
    }
    assert_eq!(a.call_json("count", &json!({})).unwrap()["pending"], 0);
    assert_eq!(a.call_json("count", &json!({})).unwrap()["resident"], 4);
}

#[test]
fn dense_checkpoint_pages_compress_and_runtime_options_can_change_between_runs() {
    let store = Arc::new(MemoryStore::new());
    let a = module(store.clone());
    start(&a, json!({"size":[64,64,64],"preset":"empty"}));
    a.call_json(
        "fill",
        &json!({"x1":0,"y1":0,"z1":0,"x2":63,"y2":63,"z2":63,"material":"stone"}),
    )
    .unwrap();
    a.call_json("save", &json!({})).unwrap();
    let bytes = store
        .read(&format!("{ID}/voxel/world.json"))
        .unwrap()
        .unwrap();
    assert!(
        bytes.len() < 10000,
        "{} bytes for 262144 cells",
        bytes.len()
    );
    let b = module(store);
    start(
        &b,
        json!({"size":[64,64,64],"preset":"empty","persistent":true,"gpu_meshing":true}),
    );
    assert_eq!(material(&b, [63; 3])["material"], 1);
}

#[test]
fn moving_fragment_edits_and_checkpoints_keep_pose_and_momentum() {
    struct Pose;
    impl blockloom_plugin_host::services::ServiceProvider for Pose {
        fn call(
            &self,
            _plugin: &str,
            service: &str,
            _input: &Value,
        ) -> Option<Result<Value, String>> {
            (service=="world.mesh_pose").then(||Ok(json!({"position":[20,10,30],"rotation":[0,std::f64::consts::FRAC_1_SQRT_2,0,std::f64::consts::FRAC_1_SQRT_2],"velocity":[2,0,1],"angular_velocity":[0,1,0]})))
        }
    }
    let store = Arc::new(MemoryStore::new());
    let services = HostServices::new("0.0.1")
        .with_save_store(store.clone())
        .with_provider(Arc::new(Pose));
    let a = unsafe {
        NativeModule::from_entry(
            blockloom_voxel::blockloom_plugin_entry_v1,
            BTreeSet::from([Capability::ProjectStorage]),
            services.for_plugin(ID),
        )
    }
    .unwrap();
    let settings = json!({"preset":"empty","size":[16,16,16]});
    start(&a, settings.clone());
    a.call_json("set", &json!({"x":4,"y":4,"z":4,"material":"stone"}))
        .unwrap();
    a.call_json(
        "fracture",
        &json!({"x1":0,"y1":0,"z1":0,"x2":15,"y2":15,"z2":15}),
    )
    .unwrap();
    let shaped = a
        .call_json(
            "fragment_shape",
            &json!({"id":1.0,"x":0,"y":0,"z":0,"shape":"slab"}),
        )
        .unwrap();
    assert_eq!(shaped["effects"][0]["origin"], json!([20.0, 10.0, 30.0]));
    assert_eq!(
        shaped["effects"][0]["body"]["angular_velocity"],
        json!([0.0, 1.0, 0.0])
    );
    a.call_json("save", &json!({})).unwrap();
    let b = module(store);
    start(&b, settings);
    let loaded = b.call_json("load", &json!({})).unwrap();
    let body = loaded["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "fragment/1")
        .unwrap();
    assert_eq!(body["origin"], json!([20.0, 10.0, 30.0]));
    assert_eq!(body["body"]["velocity"], json!([2.0, 0.0, 1.0]));
    assert_eq!(body["body"]["mass"], 500.0);
    // A cube-world ray uses occupied samples even for a shaped fragment.
    let hit = b
        .call_json(
            "fragment_cast",
            &json!({"id":1,"x":20.5,"y":20,"z":29.5,"dx":0,"dy":-1,"dz":0,"reach":30}),
        )
        .unwrap();
    assert_eq!(hit["hit"], true);
    assert_eq!(hit["cell"], json!([0, 0, 0]));
    assert!((hit["distance"].as_f64().unwrap() - 9.0).abs() < 1e-4);
}

#[test]
fn player_save_write_failures_are_reported_and_stop_still_retires_meshes() {
    struct Unwritable;
    impl BlobStore for Unwritable {
        fn read(&self, _: &str) -> Result<Option<Vec<u8>>, String> {
            Ok(None)
        }
        fn list(&self, _: &str) -> Result<Vec<(String, u64)>, String> {
            Ok(Vec::new())
        }
        fn commit(&self, _: &[BlobOp]) -> Result<(), String> {
            Err("save volume unavailable".into())
        }
    }
    let a = module(Arc::new(Unwritable));
    start(
        &a,
        json!({"preset":"empty","size":[16,16,16],"persistent":true}),
    );
    let edited = a
        .call_json("set", &json!({"x":1,"y":2,"z":3,"material":"stone"}))
        .unwrap();
    assert!(
        edited["effects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["effect"] == "error")
    );
    assert_eq!(material(&a, [1, 2, 3])["material"], 1);
    assert!(a.call_json("save", &json!({})).is_err());
    let stopped = a.call_json("world.stop", &json!({})).unwrap();
    assert!(
        stopped["effects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["effect"] == "remove_mesh")
    );
    assert!(a.call_json("get", &json!({"x":1,"y":2,"z":3})).is_err());
}

mod common;

#[test]
fn streamed_gpu_fracture_checkpoints_match_in_the_portable_player() {
    use blockloom_plugin_api::manifest::PortableEntry;
    use blockloom_plugin_host::portable::PortableModule;
    let Some(wasm) = common::build_wasm() else {
        return;
    };
    // The package ships as an engine plugin; the crate's wasm form is held to it.
    let entry = PortableEntry {
        module: "portable/voxel.wasm".into(),
        memory_limit_mib: 256,
        call_limit_ms: 10000,
    };
    let store = Arc::new(MemoryStore::new());
    let mut portable = PortableModule::load(
        &std::fs::read(wasm).unwrap(),
        &entry,
        BTreeSet::from([Capability::ProjectStorage, Capability::GpuCompute]),
        HostServices::new("0.0.1")
            .with_save_store(store)
            .for_plugin(ID),
    )
    .unwrap();
    let native = module(Arc::new(MemoryStore::new()));
    let settings = json!({"preset":"empty","size":[4096,32,32],"streamed":true,"gpu_meshing":true,"stream_radius":0,"max_pages":1,"persistent":true});
    let mut calls = vec![(
        "world.start",
        json!({"resources":[{"type_id":"world","payload":settings}]}),
    )];
    calls.extend([
        ("set", json!({"x":20,"y":5,"z":6,"material":"glow"})),
        ("stream", json!({"x":20,"y":5,"z":6})),
        (
            "fracture",
            json!({"x1":16,"y1":1,"z1":0,"x2":31,"y2":15,"z2":15}),
        ),
        ("save", json!({})),
        ("load", json!({})),
        ("world.save", json!({})),
    ]);
    for (op, args) in calls {
        let expected = native.call_json(op, &args).unwrap();
        let actual = portable.call_json(op, &args).unwrap();
        assert_eq!(actual, expected, "portable {op}");
    }
    for surface in ["cubes", "smooth"] {
        let args = json!({"resources":[{"type_id":"world","payload":{
            "preset":"empty","size":[33,33,33],"surface":surface,"gpu_meshing":true}}]});
        assert_eq!(
            portable.call_json("world.start", &args).unwrap(),
            native.call_json("world.start", &args).unwrap()
        );
        let args = json!({"x":31,"y":31,"z":31,"radius":3.2,"material":"glow"});
        assert_eq!(
            portable.call_json("sphere", &args).unwrap(),
            native.call_json("sphere", &args).unwrap()
        );
        let state = native.call_json("world.save", &json!({})).unwrap();
        assert_eq!(
            portable.call_json("world.restore", &state).unwrap(),
            native.call_json("world.restore", &state).unwrap()
        );
        // A save from before signed cells is refused the same way.
        let mut old = native.call_json("world.save", &json!({})).unwrap();
        old["state"]["version"] = json!(2);
        assert_eq!(
            portable.call_json("world.restore", &old).is_err(),
            native.call_json("world.restore", &old).is_err()
        );
        assert_eq!(
            portable.call_json("world.save", &json!({})).unwrap(),
            native.call_json("world.save", &json!({})).unwrap()
        );
    }
}

#[test]
fn disk_player_save_survives_reopening_the_store() {
    use blockloom_plugin_host::storage::DiskStore;
    let dir = tempfile::tempdir().unwrap();
    let settings = json!({"preset":"empty","size":[16,16,16],"persistent":true});
    let a = module(Arc::new(DiskStore::new(dir.path(), false)));
    start(&a, settings.clone());
    a.call_json("set", &json!({"x":3,"y":4,"z":5,"material":"wood"}))
        .unwrap();
    drop(a);
    let b = module(Arc::new(DiskStore::new(dir.path(), false)));
    start(&b, settings);
    assert_eq!(material(&b, [3, 4, 5])["material"], 5);
}

#[test]
fn streamed_fracture_waits_for_source_collider_replacements() {
    let a = module(Arc::new(MemoryStore::new()));
    start(
        &a,
        json!({"preset":"empty","size":[64,16,16],"streamed":true,"stream_radius":1,"max_pages":2,"pages_per_tick":1}),
    );
    a.call_json(
        "fill",
        &json!({"x1":31,"y1":5,"z1":5,"x2":32,"y2":5,"z2":5,"material":"stone"}),
    )
    .unwrap();
    a.call_json("hook.stream", &json!({"tick":1,"dt":0.016}))
        .unwrap();
    let broken = a
        .call_json(
            "fracture",
            &json!({"x1":30,"y1":4,"z1":4,"x2":33,"y2":6,"z2":6}),
        )
        .unwrap();
    assert_eq!(broken["detached_cells"], 2);
    assert!(
        broken["effects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["body"].is_null())
    );
    let frame = a
        .call_json("hook.stream", &json!({"tick":2,"dt":0.016}))
        .unwrap();
    let effects = frame["effects"].as_array().unwrap();
    let body = effects
        .iter()
        .position(|e| e["name"] == "fragment/1")
        .unwrap();
    assert!(effects[..body].iter().any(|e| e["effect"] == "remove_mesh"));
}

#[test]
fn cells_below_zero_keep_shapes_and_density_through_a_save() {
    let a = module(Arc::new(MemoryStore::new()));
    start(
        &a,
        json!({"preset":"empty","size":[64,96,32],"min_cell":[-32,-64,0],"surface":"smooth"}),
    );
    a.call_json("set", &json!({"x":-20,"y":-50,"z":3,"material":"stone"}))
        .unwrap();
    a.call_json("shape", &json!({"x":-20,"y":-50,"z":3,"shape":"slab"}))
        .unwrap();
    a.call_json("set", &json!({"x":-30,"y":-64,"z":0,"material":"wood"}))
        .unwrap();
    let outside = a
        .call_json("set", &json!({"x":-33,"y":0,"z":0,"material":"wood"}))
        .unwrap();
    assert_eq!(outside["changed"], 0, "west of the box");
    assert_eq!(material(&a, [-20, -50, 3])["shape"], "slab");
    let saved = a.call_json("world.save", &json!({})).unwrap();
    assert_eq!(saved["state"]["version"], 3);
    assert_eq!(saved["state"]["grid"]["min"], json!([-32, -64, 0]));
    a.call_json("set", &json!({"x":-20,"y":-50,"z":3,"material":"air"}))
        .unwrap();
    a.call_json("world.restore", &saved).unwrap();
    assert_eq!(material(&a, [-20, -50, 3])["material"], 1);
    assert_eq!(material(&a, [-20, -50, 3])["shape"], "slab");
    assert_eq!(material(&a, [-30, -64, 0])["material"], 5);
    assert_eq!(material(&a, [-33, 0, 0])["material"], 0);
    // A save made for other bounds is refused and the world stays.
    let mut moved = saved.clone();
    moved["state"]["grid"]["min"] = json!([0, -64, 0]);
    assert!(a.call_json("world.restore", &moved).is_err());
    assert_eq!(material(&a, [-30, -64, 0])["material"], 5);
}

#[test]
fn column_streaming_has_independent_vertical_and_byte_budgets() {
    let a = module(Arc::new(MemoryStore::new()));
    start(
        &a,
        json!({"streamed":true,"preset":"empty","size":[96,100,96],
        "stream_radius":1,"vertical_radius":1,"max_pages":10,"pages_per_tick":16,
        "max_resident_bytes":65536}),
    );
    let count = a.call_json("count", &json!({})).unwrap();
    assert_eq!(count["column_counts"], json!([3, 3]));
    assert_eq!(count["resident_sections"], 2);
    assert_eq!(count["resident_columns"], 1);
    assert_eq!(count["allocated_bytes"], 0);
    a.call_json("set", &json!({"x":1,"y":33,"z":1,"material":"stone"}))
        .unwrap();
    // Two blocks in a section pack to one bit a cell plus the palette.
    assert_eq!(
        a.call_json("count", &json!({})).unwrap()["allocated_bytes"],
        4100
    );
    a.call_json("stream", &json!({"x":80,"y":99,"z":80}))
        .unwrap();
    assert_eq!(material(&a, [1, 33, 1])["material"], 1);
    let count = a.call_json("count", &json!({})).unwrap();
    assert!(count["allocated_bytes"].as_u64().unwrap() <= 65536);
    assert!(count["resident_sections"].as_u64().unwrap() <= 2);
}

#[test]
fn partial_sections_submit_bounded_cpu_and_gpu_mesh_tiles() {
    for surface in ["cubes", "smooth"] {
        for height in [1, 31, 33, 100] {
            let a = module(Arc::new(MemoryStore::new()));
            start(
                &a,
                json!({"preset":"empty","size":[33,height,33],"surface":surface,"gpu_meshing":true}),
            );
            let answer = a
                .call_json(
                    "fill",
                    &json!({"x1":0,"y1":0,"z1":0,
                "x2":32,"y2":height-1,"z2":32,"material":"stone"}),
                )
                .unwrap();
            let meshes: Vec<blockloom_plugin_api::mesh::MeshData> = answer["effects"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["effect"] == "mesh")
                .map(|e| serde_json::from_value(e.clone()).unwrap())
                .collect();
            assert!(!meshes.is_empty());
            assert!(meshes.iter().any(|m| m.gpu.is_some()));
            for mesh in meshes {
                mesh.check().unwrap();
            }
            assert_eq!(material(&a, [32, height - 1, 32])["material"], 1);
            assert_eq!(material(&a, [32, height, 32])["material"], 0);
            let state = a.call_json("world.save", &json!({})).unwrap();
            a.call_json("world.restore", &state).unwrap();
            assert_eq!(material(&a, [32, height - 1, 32])["material"], 1);
        }
    }
}

#[test]
fn mip_queries_survive_residency_eviction_and_fracture_removals() {
    let a = module(Arc::new(MemoryStore::new()));
    start(
        &a,
        json!({"size":[128,32,32],"preset":"empty","streamed":true,
        "stream_radius":0,"vertical_radius":0,"max_pages":1,"pages_per_tick":1}),
    );
    for x in [63, 64] {
        a.call_json("set", &json!({"x":x,"y":5,"z":5,"material":"wood"}))
            .unwrap();
    }
    let query = json!({"level":4,"x":4,"y":0,"z":0});
    let before = a.call_json("lod_sample", &query).unwrap();
    assert_eq!(before["material"], 5);
    assert!(
        a.call_json("count", &json!({})).unwrap()["lod_nodes"]
            .as_u64()
            .unwrap()
            > 0
    );
    a.call_json("stream", &json!({"x":0,"y":0,"z":0})).unwrap();
    assert_eq!(a.call_json("lod_sample", &query).unwrap(), before);
    assert!(
        !coarse_mesh(&a, 1, [4, 0, 0])["meshes"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    a.call_json(
        "fracture",
        &json!({"x1":63,"y1":5,"z1":5,"x2":64,"y2":5,"z2":5}),
    )
    .unwrap();
    assert_eq!(coarse_mesh(&a, 1, [4, 0, 0])["meshes"], json!([]));
    let after = a.call_json("lod_sample", &query).unwrap();
    assert_eq!(after["material"], 0);
    assert!(after["revision"].as_u64().unwrap() > before["revision"].as_u64().unwrap());
    assert!(
        a.call_json("lod_sample", &json!({"level":-1,"x":0,"y":0,"z":0}))
            .is_err()
    );
}

fn coarse_mesh(module: &NativeModule, level: i32, tile: [i32; 3]) -> Value {
    for _ in 0..150 {
        let value = module
            .call_json(
                "lod_mesh",
                &json!({"level":level,"x":tile[0],"y":tile[1],"z":tile[2]}),
            )
            .unwrap();
        assert!(
            value["base_visit_bound"].as_u64().unwrap()
                <= value["base_visit_budget"].as_u64().unwrap()
        );
        if value["ready"] == true {
            return value;
        }
        assert_eq!(value["meshes"], json!([]));
    }
    panic!("coarse mesh job did not finish");
}

#[test]
fn coarse_mesh_previews_preserve_gameplay_and_reset_after_restore() {
    let a = module(Arc::new(MemoryStore::new()));
    start(
        &a,
        json!({"size":[256,32,32],"preset":"empty","streamed":true,
        "stream_radius":0,"vertical_radius":0,"max_pages":1,"pages_per_tick":1,
        "origin":[10,20,30],"voxel_size":2}),
    );
    a.call_json("set", &json!({"x":17,"y":4,"z":4,"material":"glow"}))
        .unwrap();
    let before = material(&a, [17, 4, 4]);
    let resident = a.call_json("count", &json!({})).unwrap()["resident"].clone();
    let saved = a.call_json("world.save", &json!({})).unwrap();
    let ready = coarse_mesh(&a, 4, [0; 3]);
    let mesh = &ready["meshes"][0];
    assert_eq!(mesh["name"], "lod/4/0/0/0/glow7");
    assert_eq!(mesh["origin"], json!([10.0, 20.0, 30.0]));
    assert_eq!(mesh["collider"], false);
    assert!(mesh["gpu"].is_null());
    assert!(ready["effects"].is_null());
    assert_eq!(material(&a, [17, 4, 4]), before);
    assert_eq!(
        a.call_json("count", &json!({})).unwrap()["resident"],
        resident
    );
    a.call_json("set", &json!({"x":240,"y":4,"z":4,"material":"stone"}))
        .unwrap();
    let unchanged = coarse_mesh(&a, 4, [0; 3]);
    assert_eq!(unchanged["meshes"], ready["meshes"]);
    assert_eq!(unchanged["built_revision"], ready["built_revision"]);
    a.call_json("set", &json!({"x":17,"y":4,"z":4,"material":"air"}))
        .unwrap();
    assert_eq!(coarse_mesh(&a, 4, [0; 3])["meshes"], json!([]));
    a.call_json("world.restore", &saved).unwrap();
    let restored = coarse_mesh(&a, 4, [0; 3]);
    assert_eq!(restored["meshes"], ready["meshes"]);
    assert!(restored["generation"].as_u64().unwrap() > ready["generation"].as_u64().unwrap());
    assert!(
        a.call_json("lod_mesh", &json!({"level":4,"x":100,"y":0,"z":0}))
            .is_err()
    );
    a.call_json("world.stop", &json!({})).unwrap();
    start(&a, json!({"size":[16,16,16],"preset":"empty"}));
    assert!(
        coarse_mesh(&a, 1, [0; 3])["generation"].as_u64().unwrap()
            > restored["generation"].as_u64().unwrap()
    );
}

#[test]
fn camera_selection_preserves_gameplay_and_restarts_after_generation() {
    let module = module(Arc::new(MemoryStore::new()));
    start(
        &module,
        json!({"size":[128,128,128],"streamed":true,"preset":"empty","max_pages":1}),
    );
    module
        .call_json("set", &json!({"x":63,"y":64,"z":65,"material":"glow"}))
        .unwrap();
    let before = module.call_json("count", &json!({})).unwrap();
    let camera = |z| {
        json!({"position":[64,64,z],"forward":[0,0,1],"up":[0,1,0],
        "viewport_width":800,"viewport_height":800,"fov_y":90,"render_distance":10000,
        "split_pixels":160,"merge_pixels":120})
    };
    let first = module.call_json("lod_select", &camera(-540)).unwrap();
    assert!(
        first["selection"]["leaves"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["level"] != 4)
    );
    assert!(first.get("effects").is_none());
    let split = module.call_json("lod_select", &camera(-640)).unwrap();
    assert!(
        split["selection"]["leaves"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["level"] != 4)
    );
    let mut invalid = camera(-640);
    invalid["up"] = json!([0, 0, 1]);
    assert!(module.call_json("lod_select", &invalid).is_err());
    assert_eq!(
        module.call_json("lod_select", &camera(-640)).unwrap(),
        split
    );
    assert_eq!(module.call_json("count", &json!({})).unwrap(), before);
    assert_eq!(material(&module, [63, 64, 65])["material"], 7);
    module
        .call_json("generate", &json!({"preset":"empty","seed":2}))
        .unwrap();
    let reset = module.call_json("lod_select", &camera(-640)).unwrap();
    assert_eq!(reset["selection"]["leaves"][0]["level"], 4);
    assert!(reset["generation"].as_u64().unwrap() > first["generation"].as_u64().unwrap());
}

#[test]
fn visual_lod_swaps_complete_cuts_and_falls_back_without_removing_collision() {
    let module = module(Arc::new(MemoryStore::new()));
    start(
        &module,
        json!({"size":[32,16,16],"preset":"empty","visual_lod":true}),
    );
    module
        .call_json("set", &json!({"x":4,"y":4,"z":4,"material":"glow"}))
        .unwrap();
    let frame = |z| json!({"view":{"position":[16,8,z],"forward":[0,0,1],"up":[0,1,0],"viewport_width":800,"viewport_height":800,"fov_y":90}});
    let first = module.call_json("hook.stream", &frame(-200)).unwrap();
    let effects = first["effects"].as_array().unwrap();
    assert!(effects.iter().any(|e| e["effect"] == "mesh"
        && e["name"].as_str().unwrap().starts_with("visual/")
        && e["collider"] == false));
    assert!(
        effects
            .iter()
            .any(|e| e["effect"] == "mesh_visibility" && e["visible"] == false)
    );
    assert!(!effects.iter().any(|e| e["effect"] == "remove_mesh"));
    let old = effects.iter().find(|e| e["effect"] == "mesh").unwrap()["name"].clone();
    let mut bad = frame(-200);
    bad["view"]["up"] = json!([0, 0, 1]);
    let rejected = module.call_json("hook.stream", &bad).unwrap();
    assert!(
        rejected["effects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["effect"] == "error")
    );
    assert_eq!(
        module.call_json("count", &json!({})).unwrap()["visual_lod_active"],
        true
    );
    assert!(
        module.call_json("hook.stream", &bad).unwrap()["effects"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let pending = module.call_json("hook.stream", &frame(-5)).unwrap();
    let pending = pending["effects"].as_array().unwrap();
    assert!(!pending.is_empty());
    assert!(pending.iter().all(|e| e["effect"] == "lod_tiles"));
    let requests: blockloom_plugin_api::lod::TileSet =
        serde_json::from_value(pending[0].clone()).unwrap();
    requests.check().unwrap();
    assert!(!requests.tiles.is_empty());
    module
        .call_json("set", &json!({"x":4,"y":4,"z":4,"material":"stone"}))
        .unwrap();
    let mut committed = false;
    for _ in 0..100 {
        let response = module.call_json("hook.stream", &frame(-5)).unwrap();
        let effects = response["effects"].as_array().unwrap();
        if effects
            .iter()
            .any(|e| e["effect"] == "remove_mesh" && e["name"] == old)
        {
            assert!(
                effects.iter().any(|e| e["effect"] == "mesh"
                    && e["name"].as_str().unwrap().starts_with("visual/0/"))
            );
            assert!(
                !effects
                    .iter()
                    .any(|e| e["name"].as_str().is_some_and(|n| n.ends_with("glow7"))
                        && e["effect"] == "mesh")
            );
            committed = true;
            break;
        }
        assert!(
            !effects.iter().any(
                |e| e["effect"] == "mesh" && e["name"].as_str().unwrap().starts_with("visual/")
            )
        );
    }
    assert!(committed);
    assert_eq!(material(&module, [4, 4, 4])["material"], 1);
    let fallback = module.call_json("hook.stream", &json!({})).unwrap();
    assert!(
        fallback["effects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["effect"] == "mesh_visibility" && e["visible"] == true)
    );
    assert_eq!(
        module.call_json("count", &json!({})).unwrap()["visual_lod_active"],
        false
    );
    module.call_json("hook.stream", &frame(-5)).unwrap();
    let stopped = module.call_json("world.stop", &json!({})).unwrap();
    let effects = stopped["effects"].as_array().unwrap();
    assert!(
        effects
            .iter()
            .any(|e| e["effect"] == "lod_tiles" && e["tiles"] == json!([]))
    );
    assert!(effects.iter().any(|e| e["effect"] == "remove_mesh"));
}

#[test]
fn converted_edit_lines_load_from_a_blockworld_as_they_applied() {
    let edits = json!([
        "fill 0 0 0 5 5 5 wood",
        "set 1 1 1 air",
        "sphere 20 8 20 3 stone",
        "shape 2 6 2 stair west",
        "bounce 1 2 3"
    ]);
    let mut lines = json!({"preset":"flat","seed":3,"size":[64,16,40]});
    lines["edits"] = edits;
    let (bytes, sections, skipped) = blockloom_voxel::convert_edits(&lines).unwrap();
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert!((1..=4).contains(&sections), "{sections}");
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("assets/worlds")).unwrap();
    std::fs::write(dir.path().join("assets/worlds/w.blockworld"), &bytes).unwrap();
    let load = |payload: Value| {
        let m = unsafe {
            NativeModule::from_entry(
                blockloom_voxel::blockloom_plugin_entry_v1,
                BTreeSet::from([Capability::ProjectStorage]),
                HostServices::new("0.0.1")
                    .with_assets(dir.path().to_path_buf())
                    .for_plugin(ID),
            )
        }
        .unwrap();
        let answer = m.call_json("world.start", &resources(payload));
        (m, answer)
    };
    let (a, result) = load(lines.clone());
    result.unwrap();
    let file = json!({"preset":"flat","seed":3,"size":[64,16,40],"world_file":"assets/worlds/w.blockworld"});
    let (b, answer) = load(file.clone());
    let answer = answer.unwrap();
    assert!(!answer.to_string().contains("\"error\""), "{answer}");
    for x in 0..64 {
        for y in 0..16 {
            for z in (0..40).step_by(3) {
                assert_eq!(
                    material(&a, [x, y, z]),
                    material(&b, [x, y, z]),
                    "{x} {y} {z}"
                );
            }
        }
    }
    // Another seed is refused rather than laid over the wrong terrain.
    for (field, value, reason) in [
        ("seed", json!(4), "not this world's"),
        ("size", json!([32, 16, 40]), "bounds"),
        ("min_cell", json!([-32, 0, 0]), "min_cell"),
    ] {
        let mut changed = file.clone();
        changed[field] = value;
        let (m, result) = load(changed);
        result.unwrap_err();
        let error = m.take_logs();
        assert!(format!("{error:?}").contains(reason), "{error:?}");
        assert!(m.call_json("get", &json!({"x":0,"y":0,"z":0})).is_err());
    }
}

#[test]
fn a_block_set_brings_typed_blocks_whose_states_draw_their_shapes() {
    let dir = tempfile::tempdir().unwrap();
    let blocks = dir.path().join("assets/blocks");
    std::fs::create_dir_all(&blocks).unwrap();
    std::fs::write(
        blocks.join("oak_stairs.blockdef"),
        r##"{"name":"oak_stairs","id":400,"tags":["stairs"],"color":"#8a6a3a",
            "properties":{"facing":["north","east","south","west"]},
            "variants":[{"when":{"facing":"north"},"model":"stair north"},
                        {"when":{"facing":"east"},"model":"stair east"},
                        {"when":{"facing":"south"},"model":"stair south"},
                        {"when":{"facing":"west"},"model":"stair west"}]}"##,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("assets/blocks/overworld.blockset"),
        r#"{"blocks":["assets/blocks/oak_stairs.blockdef",{"name":"marble","id":900}]}"#,
    )
    .unwrap();
    let m = unsafe {
        NativeModule::from_entry(
            blockloom_voxel::blockloom_plugin_entry_v1,
            BTreeSet::from([Capability::ProjectStorage]),
            HostServices::new("0.0.1")
                .with_assets(dir.path().to_path_buf())
                .for_plugin(ID),
        )
    }
    .unwrap();
    let answer = start(
        &m,
        json!({"preset":"empty","size":[16,16,16],"block_set":"assets/blocks/overworld.blockset"}),
    );
    assert!(!answer.to_string().contains("\"error\""), "{answer}");
    m.call_json(
        "set",
        &json!({"x":2,"y":2,"z":2,"material":"oak_stairs[facing=west]"}),
    )
    .unwrap();
    m.call_json("set", &json!({"x":5,"y":2,"z":2,"material":"marble"}))
        .unwrap();
    assert_eq!(material(&m, [2, 2, 2])["material"], 403);
    assert_eq!(material(&m, [5, 2, 2])["material"], 900);
    let listed = m.call_json("blocks", &json!({})).unwrap();
    let ty = &listed["types"][0];
    assert_eq!(ty["name"], "oak_stairs");
    assert_eq!(ty["states"], 4);
    let west = listed["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["id"] == 403)
        .unwrap();
    assert_eq!(west["state"]["facing"], "west");
    assert_eq!(west["tags"], json!(["stairs"]));
    // The stair state is a shaped cell everywhere the grid answers.
    assert_eq!(material(&m, [2, 2, 2])["shape"], "stair west");
    assert_eq!(material(&m, [5, 2, 2])["shape"], "cube");
    // A missing set stops the world.
    assert!(
        m.call_json(
            "world.start",
            &json!({"resources":[{"type_id":"world","payload":{"preset":"empty","block_set":"assets/blocks/none.blockset"}}]}),
        )
        .is_err()
    );
}

#[test]
fn distant_build_on_negative_page_survives_a_new_player_and_turning_around() {
    let store = Arc::new(MemoryStore::new());
    let settings = json!({"streamed":true,"size":[8192,128,8192],"min_cell":[-4096,0,-4096],
        "preset":"empty","origin":[100,0,200],"voxel_size":0.5,"persistent":true,
        "stream_radius":0,"vertical_radius":0,"max_pages":1,"distant_chunks":128});
    let draw = |m: &NativeModule, forward: f64| {
        m.call_json(
            "hook.stream",
            &json!({"view":{"position":[100,8,200],"forward":[0,0,forward],
        "up":[0,1,0],"viewport_width":1280,"viewport_height":720,"fov_y":60}}),
        )
        .unwrap()["effects"]
            .clone()
    };
    let first = module(store.clone());
    start(&first, settings.clone());
    first
        .call_json("set", &json!({"x":-3,"y":16,"z":-3010,"material":"glow"}))
        .unwrap();
    let far = draw(&first, -1.);
    let mesh = far
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["effect"] == "mesh")
        .unwrap();
    assert_eq!(mesh["origin"], json!([84., 0., -1320.]));
    assert_eq!(mesh["collider"], false);
    assert_eq!(draw(&first, 1.)[0]["effect"], "remove_mesh");
    assert_eq!(draw(&first, -1.), far);
    drop(first);
    let second = module(store);
    start(&second, settings);
    assert_eq!(draw(&second, -1.), far);
    second
        .call_json("set", &json!({"x":-3,"y":16,"z":-3010,"material":"air"}))
        .unwrap();
    assert_eq!(draw(&second, -1.)[0]["effect"], "remove_mesh");
}

#[test]
fn a_streamed_checkpoint_binds_the_active_generator_to_the_saved_seed() {
    let a = module(Arc::new(MemoryStore::new()));
    let b = module(Arc::new(MemoryStore::new()));
    for m in [&a, &b] {
        start(
            m,
            json!({"size":[64,32,64],"preset":"empty","streamed":true,"seed":4}),
        );
    }
    a.call_json("generate", &json!({"preset":"flat","seed":17}))
        .unwrap();
    let save = |m: &NativeModule| m.call_json("world.save", &json!({})).unwrap()["state"].clone();
    let live = save(&b);
    let saved = save(&a);
    assert_eq!(saved["grid"]["generator"], json!(["flat", 17]));
    let mut bad = saved.clone();
    bad["grid"]["generator"][1] = json!(4);
    assert!(b.call_json("world.restore", &json!({"state":bad})).is_err());
    assert_eq!(save(&b), live);
    b.call_json("world.restore", &json!({"state":saved}))
        .unwrap();
    let host = b.call_json("sync.sections", &json!({})).unwrap();
    assert_eq!(host["identity"]["preset"], "flat");
    assert_eq!(host["identity"]["seed"], 17);
    assert_eq!(save(&b), saved);
}

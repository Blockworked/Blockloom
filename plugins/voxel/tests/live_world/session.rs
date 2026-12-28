//! Compare incremental edits to a fresh player rebuilding from the same save.
use super::*;
use std::{collections::BTreeMap, path::Path};

struct Player {
    host: NativeModule,
    meshes: BTreeMap<String, Value>,
}

impl Player {
    fn open(dir: &Path) -> Self {
        let mut player = Self {
            host: module(Arc::new(DiskStore::new(dir, false))),
            meshes: BTreeMap::new(),
        };
        let payload = json!({"preset":"empty","size":[64,16,16],"min_cell":[-32,0,0],
        "streamed":true,"stream_center":[0.5,2.,4.5],"stream_radius":1,
        "pages_per_tick":1,"max_pages":2,"lighting":true,"daylight":0.,
        "persistent":true,"ticks":true,"tick_budget":2,
        "edits":["fill -8 0 4 6 0 4 wood"],"blocks":[
            include_str!("../../samples/signed-dock/assets/blocks/corner.blockdef"),
            r#"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":1}}"#,
            r#"{"name":"lamp","id":30,"emission":6,"light":15,"embed":{"into":["*"]}}"#
        ]});
        player.apply("world.start", resources(payload));
        player.settle();
        player
    }

    fn read(&self, op: &str, args: Value) -> Value {
        self.host
            .call_json(op, &args)
            .unwrap_or_else(|e| panic!("{op}: {e:?}"))
    }

    fn apply(&mut self, op: &str, input: Value) -> Value {
        let mut result = self.read(op, input);
        for mut effect in result["effects"]
            .take()
            .as_array()
            .into_iter()
            .flatten()
            .cloned()
        {
            let name = effect["name"].as_str().unwrap_or_default().to_owned();
            match effect["effect"].as_str() {
                Some("mesh") => {
                    // Shape publication numbers are local to one run.
                    assert!(effect["member"]["shape_revision"].is_u64());
                    effect["member"]["shape_revision"] = json!(1);
                    self.meshes.insert(name, effect);
                }
                Some("remove_mesh") => {
                    self.meshes.remove(&name);
                }
                Some("error") => panic!("{op}: {effect}"),
                _ => {}
            }
        }
        result
    }

    fn settle(&mut self) {
        for _ in 0..8 {
            self.apply("hook.stream", json!({}));
        }
        for x in [-1, 0] {
            let tile = self.read("tile_status", json!({"x":x,"y":1,"z":10}));
            assert_eq!(tile["pending"], false, "{tile}");
            assert_eq!(tile["relight"], false, "{tile}");
        }
        let regions = self.read("regions", json!({"after":0}));
        assert_eq!(regions["pending"], 0);
        assert!(self.meshes.contains_key("chunk/0/0/0"));
        assert!(self.meshes.contains_key("chunk/-1/0/0"));
    }

    fn stroke(&mut self, ops: Value) -> Value {
        let result = self.apply("edit_batch", json!({"ops":ops}));
        assert_eq!(result["status"], "accepted", "{result}");
        result
    }

    fn step(&self, blocked: bool) {
        let result = self.read(
            "walk_step",
            json!({"actor":"walker","x":-0.5,"y":1.5,"z":4.5,
            "tx":5.5,"ty":1.5,"tz":4.5}),
        );
        assert_eq!(result["blocked"], blocked, "{result}");
        assert_eq!(result["route"], !blocked);
    }

    fn checkpoint(&self) -> Value {
        self.read("world.save", json!({}))["state"].take()
    }

    fn reopen(&mut self, dir: &Path, blocked: bool) -> Self {
        assert_eq!(self.read("save", json!({}))["saved"], true);
        let saved = self.checkpoint();
        let fresh = Self::open(dir);
        assert_eq!(fresh.checkpoint(), saved);
        self.settle();
        self.step(blocked);
        fresh.step(blocked);
        assert!(self.meshes.keys().eq(fresh.meshes.keys()));
        for (name, mesh) in &self.meshes {
            for key in mesh.as_object().unwrap().keys() {
                assert!(mesh[key] == fresh.meshes[name][key], "{name} field {key}");
            }
            assert!(mesh == &fresh.meshes[name], "{name} fields differ");
        }
        let contents = |p: &Self| {
            let mut data = p.read("contents", json!({"x":-2,"y":1,"z":10}));
            // Each instance assigns its own query revision.
            assert!(data["revision"].take().is_u64());
            data
        };
        let pocket = contents(self);
        assert_eq!(contents(&fresh), pocket);
        assert_eq!(pocket["water"]["volume"], 96);
        assert_eq!(pocket["parts"][0]["block"], "lamp");
        fresh
    }
}

// Greedy merges can split when the light changes. Integrate over the floor.
fn floor_light(effect: &Value) -> (f32, f32) {
    let mesh: blockloom_plugin_api::mesh::MeshData =
        serde_json::from_value(effect.clone()).unwrap();
    let mut area = 0.;
    let mut light = 0.;
    let (faces, extra) = mesh.indices.as_chunks::<3>();
    assert!(extra.is_empty());
    for face in faces {
        let i = face[0] as usize;
        if mesh.normals[i * 3 + 1] != 1. || mesh.positions[i * 3 + 1] != 1. {
            continue;
        }
        let edge =
            |j: u32| [0, 2].map(|k| mesh.positions[j as usize * 3 + k] - mesh.positions[i * 3 + k]);
        let [x, z] = edge(face[1]);
        let [u, v] = edge(face[2]);
        let size = (x * v - z * u).abs() / 2.;
        area += size;
        light += size * mesh.colors[4 * i];
    }
    (area, light)
}

#[test]
fn brush_cut_source_lamp_navigation_and_reload_share_one_world() {
    let disk = tempfile::tempdir().unwrap();
    let mut live = Player::open(disk.path());
    live.step(false);
    live.stroke(json!([
        {"op":"box","cell":[-5,0,8],"end":[6,0,15],"material":"stone"},
        {"op":"box","cell":[1,1,12],"end":[5,1,14],"material":"stone"},
        {"op":"box","cell":[2,1,13],"end":[4,1,13],"material":"air"},
        {"op":"place","cell":[-4,1,11],"material":"corner[facing=west]"}
    ]));
    live.settle();
    let (area, dark) = floor_light(&live.meshes["chunk/0/0/0"]);
    let lamp = live.stroke(json!([
        {"op":"place","cell":[-2,1,10],"material":"stone"},
        {"op":"chip","cell":[-2,1,10],"region":[[1,2,1],[7,8,7]]},
        {"op":"embed","cell":[-2,1,10],"region":[[3,2,3],[5,8,5]],"material":"lamp"},
        {"op":"pour","cell":[-2,1,10],"sub":[1,2,1],"material":"water","amount":96}
    ]));
    assert_eq!(lamp["changed"], 1);
    live.settle();
    let (lit_area, lit) = floor_light(&live.meshes["chunk/0/0/0"]);
    // Seven bridge cells and a 7 by 8 shelf less twelve wall cells.
    assert_eq!(area, 51.);
    assert_eq!(area, lit_area);
    assert!(lit > dark, "no light crossed the signed seam");
    let old = live.read("regions", json!({"after":0}))["sequence"].take();
    let edit = live.stroke(json!([
        {"op":"remove","cell":[0,0,4]},
        {"op":"source","cell":[3,1,13],"material":"water"}
    ]));
    assert_eq!(edit["changed"], 2);
    // Save before either the remesh or the first water tick.
    let mut resumed = live.reopen(disk.path(), true);
    let delta = live.read("regions", json!({"after":old}));
    let batches = delta["batches"].as_array().unwrap();
    assert_eq!(batches.len(), 1, "{delta}");
    let changed = &batches[0]["regions"];
    assert_eq!(changed.as_array().unwrap().len(), 1);
    assert_eq!(changed[0]["bounds"], json!([[0, 0, 4], [3, 1, 13]]));
    assert_eq!(changed[0]["revision"], edit["revision"]);
    for tick in 1..=24 {
        for p in [&mut live, &mut resumed] {
            p.apply("hook.tick", json!({"tick":tick,"dt":1./60.}));
            p.apply("hook.stream", json!({}));
        }
        assert_eq!(live.checkpoint(), resumed.checkpoint(), "tick {tick}");
    }
    assert_eq!(material(&live.host, [4, 1, 13])["material"], 21);
    live.reopen(disk.path(), true);
    let pick = live.read(
        "surface_pick",
        json!({"x":3.5,"y":3.5,"z":13.5,"dx":0,"dy":-1,"dz":0,"fluids":true}),
    );
    let source = pick["fluid"]["source_id"].as_u64().unwrap();
    let before = live.checkpoint();
    let stale = live.apply(
        "edit_batch",
        json!({"ops":[
            {"op":"place","cell":[0,0,4],"material":"wood"},
            {"op":"drain","cell":[3,1,13],"source":source+1}
        ]}),
    );
    assert_eq!(stale["status"], "stale");
    assert_eq!(stale["changed"], 0);
    assert_eq!(live.checkpoint(), before);
    live.step(true);
    live.stroke(json!([
        {"op":"drain","cell":[3,1,13],"source":source},
        {"op":"place","cell":[0,0,4],"material":"wood"}
    ]));
    for tick in 25..=60 {
        live.apply("hook.tick", json!({"tick":tick,"dt":1./60.}));
        live.apply("hook.stream", json!({}));
    }
    for x in 2..=4 {
        assert_eq!(material(&live.host, [x, 1, 13])["material"], 0);
    }
    live.reopen(disk.path(), false);
}

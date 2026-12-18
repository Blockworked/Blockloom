//! VOXEL's solid sections collide as `terrain` (research study 087): a trimesh
//! with smoothed seams, which Parry treats as one-sided. A face wound the wrong
//! way would let things through, so every face must turn its front outward.
use blockloom_plugin_api::manifest::Capability;
use blockloom_plugin_host::{native::NativeModule, services::HostServices};
use serde_json::{Value, json};
use std::collections::BTreeSet;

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

fn solid_sections(payload: Value) -> Vec<Value> {
    let started = module()
        .call_json(
            "world.start",
            &json!({"resources":[{"type_id":"world","payload":payload}]}),
        )
        .unwrap();
    started["effects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["effect"] == "mesh" && e["collider"] == true)
        .cloned()
        .collect()
}

fn unpack(mesh: &Value) -> blockloom_plugin_api::mesh::MeshData {
    serde_json::from_value(mesh.clone()).unwrap()
}

fn floats(mesh: &Value, key: &str) -> Vec<f64> {
    let data = unpack(mesh);
    let list = match key {
        "positions" => data.positions,
        "normals" => data.normals,
        _ => data.colors,
    };
    list.into_iter().map(f64::from).collect()
}

#[test]
fn solid_sections_collide_as_terrain_with_faces_turned_outward() {
    for preset in ["island", "caves", "flat"] {
        let sections = solid_sections(json!({"preset": preset, "size": [96, 48, 96]}));
        assert!(!sections.is_empty(), "{preset} drew no solid sections");
        for mesh in &sections {
            assert_eq!(mesh["collider_kind"], "terrain");
            let p = floats(mesh, "positions");
            let n = floats(mesh, "normals");
            let at = |i: usize| [p[i * 3], p[i * 3 + 1], p[i * 3 + 2]];
            for t in unpack(mesh).indices.chunks(3) {
                let [a, b, c] = [0, 1, 2].map(|k| t[k] as usize);
                let (pa, pb, pc) = (at(a), at(b), at(c));
                let e1 = [0, 1, 2].map(|k| pb[k] - pa[k]);
                let e2 = [0, 1, 2].map(|k| pc[k] - pa[k]);
                let cross = [
                    e1[1] * e2[2] - e1[2] * e2[1],
                    e1[2] * e2[0] - e1[0] * e2[2],
                    e1[0] * e2[1] - e1[1] * e2[0],
                ];
                let facing: f64 = (0..3).map(|k| cross[k] * n[a * 3 + k]).sum();
                assert!(
                    facing > 0.0,
                    "{preset} {}: triangle {t:?} faces inward",
                    mesh["name"]
                );
            }
        }
    }
}

/// A dug hole stops holding things only once its section's collider changes,
/// so the edit's own answer carries the remesh: no wait for a later tick, even
/// with streamed pages still queued behind it.
#[test]
fn a_dig_remeshes_its_section_in_the_same_answer() {
    // Streamed meshes are named per 16-cell tile (`MESH_TILE`).
    const TILE: i32 = 16;
    let module = module();
    let world = json!({"streamed": true, "size": [4096, 64, 4096], "preset": "flat",
        "stream_radius": 3, "max_pages": 400, "pages_per_tick": 1});
    module
        .call_json(
            "world.start",
            &json!({"resources":[{"type_id":"world","payload":world}]}),
        )
        .unwrap();
    for _ in 0..5 {
        module
            .call_json("stream", &json!({"x": 2048.0, "y": 0.0, "z": 2048.0}))
            .unwrap();
    }
    let ground = (0..64)
        .rev()
        .find(|&y| {
            module
                .call_json("get", &json!({"x": 2050, "y": y, "z": 2050}))
                .unwrap()["material"]
                != 0
        })
        .unwrap();
    for (x, backlog) in [(2050, false), (2146, true)] {
        if backlog {
            // Move on so new pages queue up, one per tick.
            module
                .call_json("stream", &json!({"x": 2144.0, "y": 0.0, "z": 2048.0}))
                .unwrap();
        }
        let answer = module
            .call_json(
                "set",
                &json!({"x": x, "y": ground, "z": 2050, "material": 0}),
            )
            .unwrap();
        assert_eq!(answer["changed"], 1);
        let tile = format!("chunk/{}/{}/{}", x / TILE, ground / TILE, 2050 / TILE);
        assert!(
            answer["effects"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["effect"] == "mesh" && e["name"] == tile.as_str()),
            "the dig at x {x} remeshed {tile} in its answer"
        );
    }
}

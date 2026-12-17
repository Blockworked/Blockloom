//! VOXEL's solid sections collide as `terrain` (research study 087): a trimesh
//! with smoothed seams, which Parry treats as one-sided. A face wound the wrong
//! way would let things through, so every face must turn its front outward.
use blockloom_plugin_api::manifest::Capability;
use blockloom_plugin_host::{native::NativeModule, services::HostServices};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn solid_sections(payload: Value) -> Vec<Value> {
    let module = unsafe {
        NativeModule::from_entry(
            blockloom_voxel::blockloom_plugin_entry_v1,
            BTreeSet::from([Capability::ProjectStorage]),
            HostServices::new("0.0.1").for_plugin("com.blockworked.voxel"),
        )
    }
    .unwrap();
    let started = module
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

fn floats(mesh: &Value, key: &str) -> Vec<f64> {
    mesh[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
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
            for t in mesh["indices"].as_array().unwrap().chunks(3) {
                let [a, b, c] = [0, 1, 2].map(|k| t[k].as_u64().unwrap() as usize);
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

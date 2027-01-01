//! Time the public scene command and real packed mesh payload, without a GPU.
use blockloom_four_space::{Domain, space::*};
use blockloom_plugin_api::mesh::{MeshSubmission, MeshUvs};
use glam::{DMat4, DVec4 as V};
use serde_json::{Value, json};
use std::hint::black_box;
use std::time::Instant;

fn space(kind: &str, n: usize) -> Space {
    let mut scene = Space {
        hints: kind == "hints",
        ..Default::default()
    };
    for i in 0..n {
        let shape = if matches!(kind, "ball" | "textured" | "distinct") {
            Shape::Ball { radius: 25. }
        } else {
            Shape::Box {
                half: V::splat(25.),
            }
        };
        let basis = if matches!(kind, "oblique" | "hints") {
            Turn::new("XW", 35., "YZ", 20.).unwrap().at(1.)
                * Turn::new("YW", 30., "XZ", 10.).unwrap().at(1.)
        } else {
            DMat4::IDENTITY
        };
        let at = V::new(
            100. * (i % 16) as f64,
            100. * (i / 16) as f64,
            0.,
            if kind == "sparse" || kind == "hints" {
                i as f64 * 80.
            } else {
                0.
            },
        );
        scene.nodes.push(Node {
            id: format!("Part{i}"),
            shape,
            parent: String::new(),
            role: Role::Fixed,
            local: Pose { at, basis },
            color: "#00BBFF".into(),
            surface: Surface::default(),
        });
        if matches!(kind, "textured" | "distinct") {
            if kind == "distinct" {
                scene.nodes[i].surface.period += i as f64;
            }
            scene
                .textures
                .insert(format!("Part{i}"), "assets/weave.png".into());
        }
    }
    scene
}
fn stats(times: &mut [f64]) -> (f64, f64) {
    times.sort_by(f64::total_cmp);
    (times[times.len() / 2], times[times.len() * 95 / 100])
}

fn geometry(value: &Value, prototype: (usize, usize)) -> (usize, usize, usize) {
    let (mut vertices, mut triangles, mut material_count) = (0, 0, 0);
    for effect in value["effects"].as_array().unwrap() {
        if effect["effect"] == "mesh" {
            let mesh: MeshSubmission = serde_json::from_value(effect.clone()).unwrap();
            mesh.check().unwrap();
            if prototype.0 != 0 {
                continue;
            }
            vertices += mesh.vertex_count();
            triangles += mesh.indices.len() / 3;
            material_count += 1;
        } else if effect["effect"] == "mesh_uvs" {
            let change: MeshUvs = serde_json::from_value(effect.clone()).unwrap();
            change.check().unwrap();
        } else if effect["effect"] == "instances" {
            let set: blockloom_plugin_api::rendering::InstanceData =
                serde_json::from_value(effect.clone()).unwrap();
            set.check().unwrap();
            vertices += prototype.0 * set.count();
            triangles += prototype.1 * set.count();
            material_count += 1;
        }
    }
    (vertices, triangles, material_count)
}

fn main() {
    let frames: usize = std::env::args()
        .nth(1)
        .map_or(100, |s| s.parse().expect("number of frames"));
    assert!(frames >= 20);
    println!(
        "kind,n,initial_vertices,initial_triangles,initial_batches,initial_bytes,max_update_bytes,edit_and_encode_p50_ms,edit_and_encode_p95_ms,with_decode_check_p50_ms,with_decode_check_p95_ms"
    );
    for kind in [
        "box", "oblique", "ball", "sparse", "hints", "textured", "distinct",
    ] {
        for n in [1, 8, 32, 128] {
            let mut domain = Domain::default();
            let s = space(kind, n);
            let first = domain
                .call(
                    "world.start",
                    &json!({"mode":"ThreeD","records":[
                {"schema_version":1,"actor":"Bench","payload":{"scene":s,"textures":s.textures}}]}),
                )
                .unwrap();
            let prototype = if matches!(kind, "ball" | "textured" | "distinct") {
                let base: MeshSubmission =
                    serde_json::from_value(first["effects"][0].clone()).unwrap();
                base.check().unwrap();
                (base.vertex_count(), base.indices.len() / 3)
            } else {
                (0, 0)
            };
            let (mut compose, mut all) = (vec![], vec![]);
            let mut peak = 0;
            let (v, t, m) = geometry(&first, prototype);
            let cold = serde_json::to_vec(&first).unwrap().len();
            for i in 0..frames + 8 {
                let args = json!({"slice":(i%31) as f64-15., "hints":kind=="hints"});
                let start = Instant::now();
                let output = domain.call("run.view", black_box(&args)).unwrap();
                let serialized = serde_json::to_vec(&output).unwrap();
                let encode_ms = start.elapsed().as_secs_f64() * 1000.;
                let decoded: Value = serde_json::from_slice(&serialized).unwrap();
                black_box(geometry(&decoded, prototype));
                let overall_ms = start.elapsed().as_secs_f64() * 1000.;
                if i >= 8 {
                    compose.push(encode_ms);
                    all.push(overall_ms);
                    peak = peak.max(serialized.len());
                }
            }
            let (c, p) = stats(&mut compose);
            let (a, q) = stats(&mut all);
            println!("{kind},{n},{v},{t},{m},{cold},{peak},{c:.4},{p:.4},{a:.4},{q:.4}");
        }
    }
}

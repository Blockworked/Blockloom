//! Research study 034, gate 0 (plugin half): what one block edit in a cave
//! costs VOXEL today, from the call to the answer that carries the remeshed
//! tiles. Run in release:
//! `cargo test --release -p blockloom-voxel --test edit_latency -- --ignored --nocapture`
use blockloom_plugin_api::manifest::Capability;
use blockloom_plugin_host::{native::NativeModule, services::HostServices};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::time::Instant;

#[path = "edit_latency/checkpoint.rs"]
mod checkpoint;

const SECTION: i32 = 32;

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

fn start(module: &NativeModule, payload: Value) {
    module
        .call_json(
            "world.start",
            &json!({"resources":[{"type_id":"world","payload":payload}]}),
        )
        .unwrap();
}

fn solid(module: &NativeModule, c: [i32; 3]) -> bool {
    module
        .call_json("get", &json!({"x": c[0], "y": c[1], "z": c[2]}))
        .unwrap()["material"]
        != 0
}

/// A solid cell with air beside it on the x axis, underground: a cave wall.
/// `boundary` puts it on the last x of a section, so the edit reaches the
/// next section's faces too; otherwise it sits mid-tile.
fn wall(module: &NativeModule, boundary: bool) -> [i32; 3] {
    for y in 6..20 {
        for sx in 1..3 {
            for z in 4..124 {
                let x = if boundary {
                    sx * SECTION - 1
                } else {
                    sx * SECTION + 8
                };
                let c = [x, y, z];
                let open = [x - 1, y, z];
                let above = (y + 1..60).any(|t| !solid(module, [x, t, z]));
                if solid(module, c) && !solid(module, open) && above && solid(module, [x, 30, z]) {
                    return c;
                }
            }
        }
    }
    panic!("no cave wall found");
}

struct Sample {
    ms: f64,
    bytes: usize,
    meshes: usize,
}

fn call(module: &NativeModule, name: &str, args: Value) -> Sample {
    let t = Instant::now();
    let answer = module.call_json(name, &args).unwrap();
    let ms = t.elapsed().as_secs_f64() * 1e3;
    let meshes = answer["effects"]
        .as_array()
        .map_or(0, |e| e.iter().filter(|e| e["effect"] == "mesh").count());
    Sample {
        ms,
        bytes: answer.to_string().len(),
        meshes,
    }
}

fn row(label: &str, mut s: Vec<Sample>) {
    s.sort_by(|a, b| a.ms.total_cmp(&b.ms));
    let at = |q: f64| s[((s.len() - 1) as f64 * q).round() as usize].ms;
    let bytes = s.iter().map(|s| s.bytes).sum::<usize>() / s.len();
    let meshes = s.iter().map(|s| s.meshes).max().unwrap();
    println!(
        "| {label} | {:.2} | {:.2} | {:.2} | {} | {:.0} KB |",
        at(0.5),
        at(0.95),
        at(1.0),
        meshes,
        bytes as f64 / 1024.0
    );
}

#[test]
#[ignore = "timing; run in release"]
fn cave_edit_cost() {
    const REPS: usize = 40;
    println!("| World, edit | median ms | p95 ms | max ms | tiles | answer |");
    println!("| --- | --- | --- | --- | --- | --- |");
    for (label, extra) in [
        ("cubes", json!({})),
        ("cubes, lit", json!({"lighting": true})),
        ("smooth", json!({"surface": "smooth"})),
        ("cubes, GPU meshing", json!({"gpu_meshing": true})),
    ] {
        let module = module();
        let mut payload = json!({"preset": "caves", "size": [128, 64, 128], "seed": 7});
        for (k, v) in extra.as_object().unwrap() {
            payload[k] = v.clone();
        }
        start(&module, payload);
        for boundary in [false, true] {
            let c = wall(&module, boundary);
            let at = |extra: Value| {
                let mut a = json!({"x": c[0], "y": c[1], "z": c[2]});
                for (k, v) in extra.as_object().unwrap() {
                    a[k] = v.clone();
                }
                a
            };
            let place = if boundary { "section edge" } else { "mid-tile" };
            let (mut carve, mut fill, mut slab, mut ramp) = (vec![], vec![], vec![], vec![]);
            for _ in 0..REPS {
                carve.push(call(&module, "set", at(json!({"material": 0}))));
                fill.push(call(&module, "set", at(json!({"material": "stone"}))));
                slab.push(call(&module, "shape", at(json!({"shape": "slab"}))));
                ramp.push(call(&module, "shape", at(json!({"shape": "ramp north"}))));
            }
            call(&module, "shape", at(json!({"shape": "cube"})));
            row(&format!("{label}, carve {place}"), carve);
            row(&format!("{label}, place {place}"), fill);
            if label != "smooth" {
                row(&format!("{label}, slab {place}"), slab);
                row(&format!("{label}, ramp {place}"), ramp);
            }
        }
        // Six edits inside one frame: one call each, timed together.
        let c = wall(&module, false);
        let mut six = Vec::new();
        for _ in 0..REPS / 4 {
            let t = Instant::now();
            let (mut bytes, mut meshes) = (0, 0);
            for i in 0..6 {
                let s = call(
                    &module,
                    "set",
                    json!({"x": c[0], "y": c[1], "z": c[2] + i / 2,
                        "material": if i % 2 == 0 { json!(0) } else { json!("stone") }}),
                );
                bytes += s.bytes;
                meshes += s.meshes;
            }
            six.push(Sample {
                ms: t.elapsed().as_secs_f64() * 1e3,
                bytes,
                meshes,
            });
        }
        row(&format!("{label}, six edits in one frame"), six);
    }
}

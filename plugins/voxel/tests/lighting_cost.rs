//! What lighting costs a streamed frame. `cargo test -p blockloom-voxel
//! --release --test lighting_cost -- --ignored --nocapture` prints the
//! frame times with lighting off and on.
use blockloom_plugin_host::{native::NativeModule, services::HostServices};
use serde_json::{Value, json};
use std::time::Instant;

const ID: &str = "com.blockworked.voxel";

fn module() -> NativeModule {
    unsafe {
        NativeModule::from_entry(
            blockloom_voxel::blockloom_plugin_entry_v1,
            Default::default(),
            HostServices::new("0.0.1").for_plugin(ID),
        )
    }
    .unwrap()
}

fn payload(lighting: bool, height: i32) -> Value {
    json!({
        "preset": "infinite",
        "streamed": true,
        "size": [4096, height, 4096],
        "origin": [-2048, 0, -2048],
        "seed": 7,
        "stream_radius": 3,
        "vertical_radius": 3,
        "lighting": lighting,
    })
}

/// Frame times in ms: the frames until the first terrain is in, then
/// `steady` frames standing still.
fn frames(lighting: bool, height: i32, steady: usize) -> (Vec<f64>, Vec<f64>) {
    let m = module();
    m.call_json(
        "world.start",
        &json!({"resources":[{"type_id":"world","payload":payload(lighting, height)}]}),
    )
    .unwrap();
    let at = json!({"x": 8, "y": 120, "z": 8});
    let mut loading = Vec::new();
    for _ in 0..2000 {
        let t = Instant::now();
        let answer = m.call_json("stream", &at).unwrap();
        loading.push(t.elapsed().as_secs_f64() * 1000.0);
        if answer["pending"] == 0 {
            break;
        }
    }
    let mut still = Vec::new();
    for tick in 0..steady {
        let t = Instant::now();
        m.call_json("hook.tick", &json!({"tick": tick, "dt": 0.016}))
            .unwrap();
        m.call_json("hook.stream", &json!({"tick": tick, "dt": 0.016}))
            .unwrap();
        m.call_json("stream", &at).unwrap();
        still.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    (loading, still)
}

fn summary(name: &str, ms: &[f64]) {
    let mut sorted = ms.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mean = ms.iter().sum::<f64>() / ms.len().max(1) as f64;
    let at = |q: f64| sorted[((sorted.len() - 1) as f64 * q) as usize];
    println!(
        "{name}: {} frames, mean {mean:.2} ms, p50 {:.2}, p95 {:.2}, max {:.2}, total {:.0} ms",
        ms.len(),
        at(0.5),
        at(0.95),
        at(1.0),
        ms.iter().sum::<f64>()
    );
}

#[test]
#[ignore = "timing; run by hand with --release"]
fn lighting_cost_per_streamed_frame() {
    for height in [416, 768] {
        for lighting in [false, true] {
            let (loading, still) = frames(lighting, height, 60);
            summary(&format!("h{height} lighting {lighting} loading"), &loading);
            summary(&format!("h{height} lighting {lighting} standing"), &still);
        }
    }
}

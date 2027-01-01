//! The plugin as a game gets it: compiled to WebAssembly, behind the host's
//! gate, inside the work limit its package declares.

mod common;
#[path = "common/scene.rs"]
mod scene;

use blockloom_plugin_api::manifest::Capability;
use blockloom_plugin_api::manifest::{PluginManifest, PortableEntry};
use blockloom_plugin_api::schema::Contributions;
use blockloom_plugin_host::native::default_services;
use blockloom_plugin_host::portable::PortableModule;
use common::Hall;
use scene::Scene;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

const WASM_TARGET: &str = "wasm32-unknown-unknown";

/// The wasm module, or `None` when the target is not installed here.
fn wasm() -> Option<Vec<u8>> {
    let installed = Command::new("rustc")
        .args(["--print", "target-libdir", "--target", WASM_TARGET])
        .output()
        .ok()
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .is_some_and(|dir| dir.exists());
    if !installed {
        assert!(
            std::env::var_os("BLOCKLOOM_REQUIRE_WASM").is_none(),
            "{WASM_TARGET} is required but not installed"
        );
        eprintln!("skipping: {WASM_TARGET} is not installed (rustup target add {WASM_TARGET})");
        return None;
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let output = Command::new(cargo)
        .args(["build", "--release", "--package", "blockloom-relativity"])
        .args(["--target", WASM_TARGET, "--message-format=json"])
        .output()
        .expect("cargo runs");
    assert!(
        output.status.success(),
        "build failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let built = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|m| {
            m["reason"] == "compiler-artifact" && m["target"]["name"] == "blockloom_relativity"
        })
        .flat_map(|m| m["filenames"].as_array().cloned().unwrap_or_default())
        .filter_map(|name| name.as_str().map(PathBuf::from))
        .find(|path| path.extension().is_some_and(|e| e == "wasm"))
        .expect("the build reported a module");
    Some(std::fs::read(built).unwrap())
}

fn package() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("package")
}

fn entry() -> PortableEntry {
    let text = std::fs::read_to_string(package().join("plugin.json")).unwrap();
    let manifest: PluginManifest = serde_json::from_str(&text).unwrap();
    manifest.runtime.portable.expect("it is portable")
}

fn load(wasm: &[u8], entry: &PortableEntry) -> PortableModule {
    PortableModule::load(
        wasm,
        entry,
        [Capability::ProjectStorage, Capability::GpuCompute].into(),
        default_services("0.0.1".into()),
    )
    .unwrap()
}

/// A running exhibit costs a small part of a frame at thirty pictures a
/// second, drawn or not.
#[test]
fn a_running_exhibit_leaves_time_for_the_game() {
    let Some(wasm) = wasm() else { return };
    for (size, records, most) in [("small", small(), 20), ("largest", largest(), 200)] {
        let mut plugin = load(&wasm, &entry());
        let start = json!({"records": records});
        plugin.call_json("world.start", &start).unwrap();
        plugin.call_json("advance", &json!({"beats": 12})).unwrap();
        plugin.call_json("run", &json!({})).unwrap();
        let begun = std::time::Instant::now();
        let (mut sent, mut worst) = (0, 0);
        for _ in 0..30 {
            for _ in 0..2 {
                plugin
                    .call_json("hook.keep_beat", &json!({"dt": 1.0 / 60.0}))
                    .unwrap();
            }
            let drawn = plugin.call("hook.show_hall", b"{}").unwrap().len();
            sent += drawn;
            worst = worst.max(drawn);
        }
        let each = begun.elapsed() / 30;
        println!(
            "{size}: {each:?} a picture, {} bytes, {worst} at most",
            sent / 30
        );
        assert!(worst > 1000, "{size} drew nothing");
        assert!(each.as_millis() < most, "{size}: {each:?}");
    }
}

/// As large as the limits let an exhibit get.
fn largest() -> Value {
    let mut hall = Hall::new(200.0);
    for i in 0..8 {
        let flashes: Vec<f64> = (0..8).map(|k| 1.25 + f64::from(k * 11 + i)).collect();
        hall = hall.lamp(&format!("Lamp {i}"), f64::from(i * 7) - 20.0, &flashes);
    }
    for i in 0..6 {
        let way = if i % 2 == 0 { 1.0 } else { -1.0 };
        let legs: Vec<(f64, f64)> = (0..8)
            .map(|k| {
                (
                    10.0 + f64::from(i),
                    way * f64::from([3, -3, 4, -4, 5, -5, 2, -2][k]),
                )
            })
            .collect();
        hall = hall.observer(&format!("Seat {i}"), f64::from(i * 3) - 8.0, &legs);
    }
    for i in 0..8 {
        let at = format!("Seat {}", i % 6);
        let ask = ["arrived_first", "sent_first"][i % 2];
        hall = hall.ask(&format!("Question {i}"), ask, &at);
    }
    hall.value()
}

#[test]
fn the_package_is_well_formed() {
    let text = std::fs::read_to_string(package().join("schemas/relativity.json")).unwrap();
    let c: Contributions = serde_json::from_str(&text).unwrap();
    c.check_definition().unwrap();
}

/// Every call a game or the editor makes fits the limit, for the sample's
/// size and for the largest exhibit there can be.
#[test]
fn every_call_fits_the_work_limit() {
    let Some(wasm) = wasm() else { return };
    let declared = entry();
    for (size, records, limit) in [
        ("small", small(), 250),
        ("largest", largest(), declared.call_limit_ms),
    ] {
        let begin = ("world.start", json!({"records": records}));
        let project = json!({"puzzle": 0, "$project": {"records": records}});
        let calls = [
            begin.clone(),
            ("advance", json!({"beats": 60})),
            ("hook.show_hall", json!({})),
            ("look_next", json!({})),
            ("transcript", json!({"observer": ""})),
            ("answer", json!({"question": 1, "answer": 1})),
            ("world.save", json!({})),
            ("set_puzzle", json!({"number": 1})),
            ("set_puzzle", json!({"number": 7})),
            ("check", project),
        ];
        for (op, input) in &calls {
            let mut plugin = load(&wasm, &declared);
            if *op != "world.start" {
                plugin.call_json(begin.0, &begin.1).unwrap();
            }
            let input = serde_json::to_vec(input).unwrap();
            if let Err(error) = plugin.call_limited(op, &input, limit) {
                panic!("{size} {op}: {error}");
            }
        }
    }
}

fn small() -> Value {
    Hall::new(16.0)
        .lamp("Amber", -6.0, &[1.0])
        .lamp("Fern", -2.0, &[4.0])
        .lamp("Cobalt", 6.0, &[2.0])
        .observer("Bell", 1.0, &[])
        .observer("Ferry", 1.0, &[(5.0, 3.0), (5.0, -3.0)])
        .observer("Vault", -4.0, &[])
        .set("log_from", json!(5))
        .ask("First to come", "arrived_first", "Bell")
        .ask("First to flash", "sent_first", "Bell")
        .ask("Longer count", "clock_ahead", "Bell")
        .set("other", json!("Ferry"))
        .value()
}

/// As much as a trip may hold: eight places, half of them falling, with
/// things to see and processes at every one.
fn busy_space() -> Value {
    let mut scene = Scene::hole().ship([100.0, 0.0, 0.0], json!({"thrust": 100}));
    for i in 0..8 {
        let (x, z) = (90.0 + 7.0 * f64::from(i), 20.0 * f64::from(i % 3));
        let moves = ["stays", "falls", "circles", "falls"][i as usize % 4];
        let name = format!("P{i}");
        scene = scene.place(&name, [x, 3.0, z], json!({"moves": moves, "pulse": 1}));
        for j in 0..3 {
            scene = scene.add(
                &format!("s{i}{j}"),
                "sight",
                [x + f64::from(j), 5.0, z],
                json!({"on": name.to_lowercase(), "blink": 2}),
            );
        }
        for (kind, seconds) in [("repeats", 3), ("makes", 2)] {
            scene = scene.process(
                &format!("{kind} {i}"),
                &name.to_lowercase(),
                json!({"kind": kind,
                "seconds": seconds, "most": 1000000,
                "stages": [{"name": "a", "seconds": 1}, {"name": "b", "seconds": 2}]}),
            );
        }
    }
    Value::Array(scene.records)
}

/// Milliseconds the middle one of `count` runs takes.
fn middle(count: usize, mut run: impl FnMut()) -> f64 {
    let mut took: Vec<f64> = (0..count)
        .map(|_| {
            let clock = std::time::Instant::now();
            run();
            clock.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    took.sort_by(f64::total_cmp);
    took[count / 2]
}

#[test]
fn a_trip_leaves_time_for_the_game() {
    let Some(wasm) = wasm() else { return };
    let usual = Scene::hole()
        .ship([240.0, 0.0, 0.0], json!({"thrust": 120}))
        .place("Station", [240.0, 4.0, 0.0], json!({"pulse": 1}))
        .process(
            "Garden",
            "station",
            json!({"kind": "grows",
            "stages": [{"name": "seed", "seconds": 30}, {"name": "ripe"}]}),
        )
        .add(
            "plot",
            "sight",
            [242.0, 4.0, 0.0],
            json!({"on": "station", "follows": "garden", "grows": true}),
        );
    let view = json!({"position": [239, 1, 0], "forward": [-1, 0, 0], "up": [0, 1, 0],
        "viewport_width": 1280, "viewport_height": 720, "fov_y": 60});
    for (size, records, most) in [
        ("usual", Value::Array(usual.records), 6.0),
        ("busiest", busy_space(), 40.0),
    ] {
        let mut plugin = load(&wasm, &entry());
        let begun = plugin
            .call_json("world.start", &json!({"records": records}))
            .unwrap();
        assert!(!begun.to_string().contains("error"), "{begun}");
        // Half a minute first, for the tracks to fill.
        for _ in 0..1800 {
            plugin
                .call_json("hook.keep_beat", &json!({"dt": 1.0 / 60.0}))
                .unwrap();
        }
        // The middle one of many, so a busy machine doesn't decide it.
        let step = middle(120, || {
            plugin
                .call_limited("hook.keep_beat", br#"{"dt": 0.0166666}"#, 200)
                .unwrap();
        });
        let mut sent = 0;
        let ask = serde_json::to_vec(&json!({"view": view})).unwrap();
        let draw = middle(31, || {
            sent = plugin.call("hook.show_hall", &ask).unwrap().len();
        });
        let over = plugin.call_json("trip_ended", &json!({})).unwrap();
        assert_eq!(over["value"], "", "{size} is over");
        println!("{size}: a step {step:.2} ms, asking for a picture {draw:.2} ms, {sent} bytes");
        assert!(sent > 5000, "{size} asked for nothing");
        assert!(step + draw < most, "{size}: {step} {draw}");
    }
}

/// Frames, their size and where they look from are only looks.
#[test]
fn pictures_never_reach_the_trip() {
    let Some(wasm) = wasm() else { return };
    let fly = |rows: u32, frames: u32, seen_from: &str| {
        let space = json!({"signal_speed": 25, "hole_size": 12, "rows": rows});
        let scene = Scene::new(space)
            .ship([100.0, 0.0, 0.0], json!({"thrust": 60}))
            .place(
                "Lamp",
                [90.0, 0.0, 5.0],
                json!({"moves": "falls", "pulse": 1}),
            );
        let mut plugin = load(&wasm, &entry());
        let start = json!({"records": Value::Array(scene.records)});
        plugin.call_json("world.start", &start).unwrap();
        let burn = json!({"ahead": 0.3, "right": 0.1, "up": 0});
        plugin.call_json("ship_fly", &burn).unwrap();
        let who = json!({"who": seen_from});
        plugin.call_json("view_from", &who).unwrap();
        for step in 0..300 {
            plugin
                .call_json("hook.keep_beat", &json!({"dt": 1.0 / 60.0}))
                .unwrap();
            for frame in 0..frames {
                let way = f64::from(step * frame) * 0.01;
                let view = json!({"position": [way, 9, 40], "forward": [way, 0.1, 1],
                    "up": [0, 1, 0], "viewport_width": 800 + frame, "viewport_height": 600,
                    "fov_y": 40 + frame});
                plugin
                    .call_json("hook.show_hall", &json!({"view": view}))
                    .unwrap();
            }
        }
        plugin.call_json("trip_mark", &json!({})).unwrap()["value"].clone()
    };
    let plain = fly(360, 0, "");
    assert_eq!(plain.as_str().map(str::len), Some(16));
    assert_eq!(plain, fly(360, 1, ""));
    assert_eq!(plain, fly(90, 2, "Lamp"));
}

#[test]
fn the_panel_draws_the_space_and_what_it_comes_to() {
    let Some(wasm) = wasm() else { return };
    let check = |records: Value| {
        let mut plugin = load(&wasm, &entry());
        let ask = json!({"$project": {"records": records}});
        plugin.call_json("check_trip", &ask).unwrap()
    };
    let good = check(busy_space());
    assert_eq!(good["ok"], true);
    assert_eq!(good["lines"].as_array().unwrap().len(), 3 + 8 + 16);
    let edge = |answer: &Value| {
        let picture = &answer["picture"];
        let (w, h) = (picture["width"].as_u64(), picture["height"].as_u64());
        let (w, h) = (w.unwrap(), h.unwrap());
        assert_eq!(picture["rgb"].as_str().unwrap().len() as u64, w * h * 6);
        w.max(h)
    };
    assert!(edge(&good) <= 1024);
    let none = check(json!([]));
    assert_eq!(none["ok"], false);
    edge(&none);
}

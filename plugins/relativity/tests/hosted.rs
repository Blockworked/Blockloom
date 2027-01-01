//! The plugin as a game gets it: compiled to WebAssembly, behind the host's
//! gate, inside the work limit its package declares.

mod common;

use blockloom_plugin_api::manifest::Capability;
use blockloom_plugin_api::manifest::{PluginManifest, PortableEntry};
use blockloom_plugin_api::schema::Contributions;
use blockloom_plugin_host::native::default_services;
use blockloom_plugin_host::portable::PortableModule;
use common::Hall;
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
        [Capability::ProjectStorage].into(),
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

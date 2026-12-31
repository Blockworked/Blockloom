//! The captured samples come out playable: made as anybody would make one,
//! checked against shots nothing was made from, and walked through.

use blockloom_app::{AppHandle, Backend};
use serde_json::{Value, json};
use std::path::Path;

fn run(backend: &Backend, command: &str, args: Value) -> Value {
    backend
        .dispatch(command, args.clone())
        .unwrap_or_else(|e| panic!("{command} {args}: {e}"))
}

fn sample(backend: &Backend, home: &Path, sample: &str) -> Value {
    let args = json!({"name": sample, "location": home, "mode": "ThreeD", "sample": sample});
    let started = std::time::Instant::now();
    run(backend, "create_project", args);
    println!("{sample} took {:?}", started.elapsed());
    let all = run(backend, "list_captures", json!({}));
    let capture = &all["captures"][0];
    assert_eq!(capture["revision"], capture["adopted"], "{all}");
    let path = json!({"capture": capture["capture"]});
    let checked = run(backend, "check_capture", path.clone());
    for held in checked["held"].as_array().unwrap() {
        println!("{held}");
        assert!(held["spots"].as_u64().unwrap() > 1000, "{held}");
        assert!(held["right"].as_f64().unwrap() > 0.8, "{held}");
    }
    println!("{}", checked["troubles"]);
    // Nothing to bring up to date right after it was made.
    let again = run(
        backend,
        "adopt_capture",
        json!({"capture": capture["capture"], "revision": capture["revision"], "plan": true}),
    );
    println!("{}", again["summary"]);
    checked
}

#[test]
fn the_captured_samples_hold_up() {
    let home = std::env::temp_dir().join(format!("blockloom-captured-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    // SAFETY: this test binary runs one test, before any other thread.
    unsafe {
        std::env::set_var("BLOCKLOOM_DATA_DIR", &home);
    }
    let backend = Backend::start(AppHandle::new(|_| {}));
    let checked = sample(&backend, &home, "captured-workshop");
    let ways = checked["passages"].as_array().unwrap();
    assert!(ways.iter().any(|p| p["way"]["Clear"].is_object()));
    sample(&backend, &home, "captured-outcrop");
    if std::env::var_os("KEEP").is_none() {
        let _ = std::fs::remove_dir_all(&home);
    }
}

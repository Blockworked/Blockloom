//! What other systems are told of a body: the planets' boundary, contract 1.

#[path = "common/scene.rs"]
mod scene;

use blockloom_plugin_api::manifest::Capability;
use blockloom_plugin_sdk::testing::Harness;
use scene::{STEP, Scene};
use serde_json::{Value, json};

fn start(scene: Scene) -> Harness {
    let plugin = blockloom_plugin_sdk::harness!(
        blockloom_relativity::Relativity,
        [Capability::ProjectStorage]
    )
    .unwrap();
    let records = json!({"records": Value::Array(scene.records)});
    plugin.call("world.start", records).unwrap();
    plugin
}

fn steps(plugin: &mut Harness, count: usize) {
    for _ in 0..count {
        plugin.call("hook.keep_beat", json!({"dt": STEP})).unwrap();
    }
}

fn sample(plugin: &mut Harness, who: &str) -> Value {
    let answer = plugin.call("body_sample", json!({"who": who})).unwrap();
    serde_json::from_str(answer["value"].as_str().unwrap()).unwrap()
}

/// Metres from the hole's middle.
fn metres(sample: &Value) -> [f64; 3] {
    [0, 1, 2].map(|axis| {
        let sector: f64 = sample["at"]["sector"][axis]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let rest = sample["at"]["rest"][axis].as_f64().unwrap();
        assert!((0.0..1024.0).contains(&rest));
        sector * 1024.0 + rest
    })
}

fn a_scene() -> Scene {
    Scene::new(json!({"signal_speed": 25, "hole_size": 12, "pace": 2}))
        .ship([-60.0, 3.0, 0.0], json!({"thrust": 60}))
        .place("Lamp", [0.0, 0.0, 30.0], json!({"moves": "falls"}))
        .place("Mill", [1500.0, 0.0, 0.0], json!({}))
}

#[test]
fn a_sample_goes_by_the_game_s_steps_and_its_speed_by_their_seconds() {
    let mut plugin = start(a_scene());
    plugin.call("ship_coast", json!({})).unwrap();
    steps(&mut plugin, 60);
    let was = sample(&mut plugin, "");
    steps(&mut plugin, 1);
    let now = sample(&mut plugin, "");
    steps(&mut plugin, 1);
    let next = sample(&mut plugin, "");
    assert_eq!(now["contract"], 1);
    assert_eq!(now["body"], "com.blockworked.relativity/ship");
    assert_eq!(now["epoch"], json!({"step": 61, "rate": 60}));
    assert_eq!(now["generation"], was["generation"]);
    assert_eq!(now["trouble"], "");
    for axis in 0..3 {
        let went = (metres(&next)[axis] - metres(&was)[axis]) * 30.0;
        let told = now["velocity"][axis].as_f64().unwrap();
        assert!((went - told).abs() < 1e-2, "{axis}: {went} {told}");
    }
    // Twice the pace, and more as its own clock falls behind the map's.
    assert!(now["map"]["pace"].as_f64().unwrap() >= 2.0);
    let mill = sample(&mut plugin, "Mill");
    assert_eq!(mill["at"]["sector"], json!(["1", "0", "0"]));
    assert_eq!(mill["velocity"], json!([0.0, 0.0, 0.0]));
}

#[test]
fn starting_over_is_a_new_generation_and_looking_is_not() {
    let mut plugin = start(a_scene());
    steps(&mut plugin, 10);
    let of = |plugin: &mut Harness| sample(plugin, "")["generation"].as_u64().unwrap();
    let mut last = of(&mut plugin);
    for (op, args) in [
        ("ship_turn", json!({"yaw": 20, "pitch": 0})),
        ("view_from", json!({"who": "Mill"})),
        ("trip_save", json!({"slot": "a"})),
        ("trip_end_replay", json!({})),
        ("trip_pace", json!({"pace": 1})),
    ] {
        plugin.call(op, args).unwrap();
        assert_eq!(of(&mut plugin), last, "{op}");
    }
    for (op, args) in [
        ("trip_load", json!({"slot": "a"})),
        ("trip_replay", json!({})),
        ("trip_end_replay", json!({})),
        ("trip_restart", json!({})),
    ] {
        plugin.call(op, args).unwrap();
        let now = of(&mut plugin);
        assert!(now > last, "{op}");
        last = now;
    }
    // A replay that runs out goes back to the trip by itself.
    steps(&mut plugin, 3);
    plugin.call("trip_replay", json!({})).unwrap();
    let during = of(&mut plugin);
    steps(&mut plugin, 4);
    assert!(of(&mut plugin) > during);
}

#[test]
fn what_is_not_known_is_never_at_rest_in_the_middle() {
    let mut plugin = start(a_scene());
    steps(&mut plugin, 60 * 8);
    let lamp = sample(&mut plugin, "Lamp");
    assert!(lamp["trouble"].as_str().unwrap().contains("horizon"));
    assert!(lamp["at"].is_null() && lamp["velocity"].is_null());
    assert_eq!(sample(&mut plugin, "")["trouble"], "");
    // The ship goes in after it: where it was last is told, as not current.
    plugin.call("ship_coast", json!({})).unwrap();
    steps(&mut plugin, 60 * 20);
    let ship = sample(&mut plugin, "");
    assert!(ship["trouble"].as_str().unwrap().contains("ended"));
    assert!(ship["at"].is_object());
    let epoch = ship["epoch"].clone();
    steps(&mut plugin, 5);
    assert_eq!(sample(&mut plugin, "")["epoch"], epoch);
}

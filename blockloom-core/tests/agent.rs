use blockloom_core::agent::stage;
use blockloom_core::project::Project;
use blockloom_core::scene::Mode;
use blockloom_core::sense::{self, ActorSense, Sensors};
use blockloom_core::value::Evaluated;
use blockloom_core::vm::{Effect, Event, Vm};
use serde_json::{Value, json};

// Snapshot from Loom's buildExample("platformer", starter).
fn platformer() -> Project {
    blockloom_core::init();
    serde_json::from_str(include_str!("fixtures/loom-platformer.json")).unwrap()
}

fn proposal() -> Value {
    json!({
        "version": 1, "projectId": "demo-platformer", "baseRevision": 7,
        "recipe": "add-collectible",
        "args": {"player":"Player","name":"Test Coin","counter":"Test Score","points":1,"x":-355,"y":-82}
    })
}

#[test]
fn round_trip_only_adds_two_actors_and_one_global() {
    let base = platformer();
    assert_eq!(base.actors.len(), 84);
    let before = json!(base);
    let staged = stage(&base, &proposal()).unwrap();
    assert_eq!(json!(base), before);
    let encoded = json!(staged);
    assert_eq!(encoded["actors"], encoded["scenes"][0]["actors"]);
    let mut restored: Project = serde_json::from_value(encoded.clone()).unwrap();
    assert_eq!(json!(restored), encoded);
    assert!(stage(&restored, &proposal()).is_err());
    let display = restored.actors.pop().unwrap();
    assert_eq!(display.name, "Test Score display");
    assert!(display.visible());
    let coin = restored.actors.pop().unwrap();
    assert_eq!(coin.name, "Test Coin");
    assert!(coin.visible());
    assert_eq!(coin.placement().position, [-355., -82., 0.]);
    assert!(!coin.components.contains("Body"));
    assert_eq!(restored.globals.pop().unwrap().name, "Test Score");
    assert_eq!(json!(restored), before);
}

#[test]
fn rejects_invalid_wire_values_without_changing_project() {
    let base = platformer();
    let before = json!(base);
    for (key, bad) in [
        ("version", json!(2)),
        ("recipe", json!("publish")),
        ("projectId", json!("")),
        ("projectId", json!("../other")),
        ("baseRevision", json!(-1)),
        ("baseRevision", json!(9007199254740992u64)),
        ("baseRevision", json!(7.5)),
        ("baseRevision", json!("7")),
        ("apply", json!(true)),
        ("args", json!(["Player", "Coin", "Score", 1, 0, 0])),
    ] {
        let mut p = proposal();
        p[key] = bad;
        assert!(stage(&base, &p).is_err(), "{p}");
    }
    for (key, bad) in [
        ("player", json!("Ground")),
        ("name", json!(" coin")),
        ("counter", json!("Score ")),
        ("counter", json!("123")),
        ("name", json!("A/path")),
        ("name", json!("ABCDEFGHIJKLMNOPQRSTUVWXYZ")),
        ("points", json!(0)),
        ("points", json!(100)),
        ("points", json!(1.5)),
        ("points", json!("1")),
        ("x", json!(-451)),
        ("y", json!(241)),
        ("y", json!(false)),
        ("script", json!("extra")),
    ] {
        let mut p = proposal();
        p["args"][key] = bad;
        assert!(stage(&base, &p).is_err(), "{p}");
    }
    let mut p = proposal();
    p["args"].as_object_mut().unwrap().remove("x");
    assert!(stage(&base, &p).is_err());
    assert_eq!(json!(base), before);
    let mut p = proposal();
    p["baseRevision"] = json!(0);
    p["args"]["points"] = json!(99);
    p["args"]["x"] = json!(-450);
    p["args"]["y"] = json!(240);
    assert!(stage(&base, &p).is_ok());
}

#[test]
fn refuses_ambiguous_or_unsupported_scenes() {
    let base = platformer();
    let player = base.actors.iter().position(|a| a.name == "Player").unwrap();
    let mut p = base.clone();
    p.actors[player].name = "Other".into();
    assert!(stage(&p, &proposal()).is_err());
    p.actors[player].name = "Player".into();
    let mut other = p.actors[player].clone();
    other.id = "other".into();
    other.name = "player".into();
    p.actors.push(other);
    assert!(stage(&p, &proposal()).is_err());
    p.actors.pop();
    p.actors[player].components.0.clear();
    assert!(stage(&p, &proposal()).is_err());
    let mut p = base.clone();
    p.active_scene.clear();
    assert!(stage(&p, &proposal()).is_err());
    let mut p = base.clone();
    p.scenes[0].world.mode = Mode::ThreeD;
    assert!(stage(&p, &proposal()).is_err());
    p.scenes = vec![base.scenes[0].clone(), base.scenes[0].clone()];
    assert!(stage(&p, &proposal()).is_err());
    p.scenes.clear();
    assert!(stage(&p, &proposal()).is_err());
}

#[test]
fn checks_all_names_including_derived_and_local_data() {
    let base = platformer();
    for name in [
        "PLAYER",
        "COINS",
        "Collected",
        "Test score",
        "test SCORE display",
        "Picked Up",
    ] {
        let mut q = proposal();
        q["args"]["name"] = json!(name);
        assert!(stage(&base, &q).is_err(), "{name}");
    }
    for scope in 0..4 {
        let mut p = base.clone();
        let name = "Test SCORE display";
        match scope {
            0 => p.create_global_list(name),
            1 => p.create_global_dict(name),
            2 => p.actors[0].create_list(name),
            _ => p.actors[0].create_dict(name),
        }
        .unwrap();
        assert!(stage(&p, &proposal()).is_err());
    }
}

#[test]
fn vm_awards_once_on_entry_and_displays_score_through_restart_and_reentry() {
    let mut q = proposal();
    q["args"]["points"] = json!(7);
    let p: Project = serde_json::from_value(json!(stage(&platformer(), &q).unwrap())).unwrap();
    let coin = &p.actors[84];
    let display = &p.actors[85];
    let mut vm = Vm::new();
    vm.load(&p);
    vm.fire(Event::Started);
    let mut hides = 0;
    let mut said = String::new();
    for tick in 0..60 {
        let mut sensors = Sensors::default();
        for actor in &p.actors {
            let mut position = actor.placement().position;
            if actor.name == "Player" && ((10..30).contains(&tick) || tick >= 40) {
                position = coin.placement().position;
            }
            sensors.actors.insert(
                actor.id.clone(),
                ActorSense {
                    name: actor.name.clone(),
                    position,
                    ..Default::default()
                },
            );
        }
        sense::publish(sensors);
        if tick == 32 {
            vm.fire(Event::Message("Restart".into()));
        }
        let mut effects = vec![];
        vm.tick((tick + 1) as f64 / 60., &mut effects);
        for effect in effects {
            match effect {
                Effect::SetVisible { actor, visible } if actor == coin.id => {
                    assert!(!visible);
                    hides += 1;
                }
                Effect::Say { actor, text } if actor == display.id => said = text,
                _ => {}
            }
        }
        if tick == 9 || tick >= 15 {
            let expected = if tick == 9 { 0 } else { 7 };
            assert_eq!(
                vm.variables().globals["Test Score"],
                Evaluated::Number(expected as f64)
            );
            assert_eq!(said, format!("Test Score {expected}"));
            assert_eq!(hides, usize::from(tick >= 15));
        }
    }
}

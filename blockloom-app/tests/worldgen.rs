//! A World generator end to end through the editor's own commands: the panel
//! looks first, growing is one undo step, hand work stays, and a saved
//! project comes back as it was.

use blockloom_app::{AppHandle, Backend};
use blockloom_core::components::ActorComponent;
use blockloom_core::physics::spec::{ColliderShape, ColliderSpec};
use blockloom_core::prefab;
use blockloom_core::project::Actor;
use blockloom_core::scene::Visual;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const LAND: &str = r#"{
  "version": 2,
  "transition": 8,
  "parameters": {"tall": {"value": 14, "min": 0, "max": 40}},
  "climate": {"temperature": 0, "moisture": 0},
  "biomes": [{
    "name": "green",
    "terrain": {"type": "sum", "inputs": [13,
      {"type": "multiply", "inputs": [{"type": "noise2d", "scale": 60, "octaves": 3, "seed": "h"}, {"parameter": "tall"}]},
      {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
    "materials": {"type": "solidity", "solid": "grass", "empty": {"type": "horizontal", "top": 8, "material": "water"}},
    "props": [{"id": "pines", "positions": {"type": "triangular", "spacing": 7, "jitter": 0.7, "seed": "p"}, "on": ["grass"], "chance": 0.7,
      "prop": {"type": "object", "name": "Pine", "scale": [0.8, 1.4], "radius": 1}}]
  }],
  "structures": [{"name": "huts", "spacing": 64, "seed": "huts", "floor": [9, 60], "rotate": true, "bed": 5,
    "pieces": [{"type": "prefab", "file": "assets/Hut.blockprefab"}]}],
  "routes": [{"id": "road", "kind": "Road", "through": [[-80, -60], [70, 80]], "steep": 0.2}]
}
"#;

struct Editor {
    backend: Backend,
    dir: PathBuf,
}

impl Editor {
    fn run(&self, command: &str, args: Value) -> Value {
        self.backend
            .dispatch(command, args.clone())
            .unwrap_or_else(|e| panic!("{command} {args}: {e}"))
    }

    fn refuse(&self, command: &str, args: Value) -> String {
        match self.backend.dispatch(command, args.clone()) {
            Err(why) => why,
            Ok(got) => panic!("{command} {args} went through: {got}"),
        }
    }

    fn tool(&self, name: &str, args: Value) -> Value {
        let command = format!("blockloom.worldgen/{name}");
        self.run("plugin_call", json!({"command": command, "args": args}))
    }

    fn state(&self) -> Value {
        self.run("get_state", json!({}))
    }

    fn actors(&self) -> Vec<Value> {
        self.state()["project"]["actors"]
            .as_array()
            .unwrap()
            .clone()
    }

    fn named(&self, name: &str) -> Vec<Value> {
        let actors = self.actors().into_iter();
        actors.filter(|a| a["name"] == name).collect()
    }

    fn problems(&self) -> String {
        self.run("problems", json!({})).to_string()
    }
}

/// A solid block, `up` metres over the ground.
fn block(name: &str, size: [f32; 3], up: f32) -> Actor {
    let mut block = Actor::new(
        name,
        Visual::Cuboid {
            color: "#A07040".into(),
            size,
        },
    );
    block.components.placement_mut().position = [0.0, up, 0.0];
    block.components.remove("Collider");
    let shape = ColliderShape::Box { size };
    block.components.insert(ActorComponent::Collider {
        collider: ColliderSpec::new(shape),
    });
    block
}

fn write(dir: &Path, path: &str, text: &str) {
    let full = dir.join(path);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(full, text).unwrap();
}

#[test]
fn a_graph_is_previewed_edited_grown_undone_saved_and_opened_again() {
    let data = std::env::temp_dir().join(format!("blockloom-worldgen-{}", uuid::Uuid::new_v4()));
    let projects = data.join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    unsafe {
        std::env::set_var("BLOCKLOOM_DATA_DIR", &data);
    }
    let e = Editor {
        backend: Backend::start(AppHandle::new(|_| {})),
        dir: projects.join("Land"),
    };
    e.run(
        "create_project",
        json!({"name": "Land", "location": projects, "mode": "ThreeD"}),
    );
    // A project with no generator has no panel for one.
    assert!(e.state()["plugins"].is_null());

    write(&e.dir, "assets/worlds/land.blockgen", LAND);
    let hut = block("Hut", [6.0, 4.0, 4.0], 0.0);
    let part = |name: &str, up: f32| {
        let mut part = block(name, [1.0; 3], up);
        part.components.set_parent(&hut.id);
        part
    };
    let hut_of = |parts: &[Actor]| {
        prefab::write_members(&e.dir, "assets/Hut.blockprefab", &hut, parts).unwrap();
    };
    hut_of(&[part("Roof", 2.5)]);
    // Opening it again finds the files put there.
    e.run("close_project", json!({}));
    e.run("open_project", json!({"path": e.dir}));
    let land = e.actors()[0]["id"].as_str().unwrap().to_owned();
    let bad = e.refuse(
        "use_worldgen_graph",
        json!({"actorId": land, "path": "assets/worlds/gone.blockgen"}),
    );
    assert!(bad.contains("gone.blockgen"), "{bad}");
    e.run(
        "use_worldgen_graph",
        json!({"actorId": land, "path": "assets/worlds/land.blockgen"}),
    );
    assert!(e.problems().contains("hasn't grown"));

    // The panel is there, with a picture of land nobody has kept yet.
    let panels = e.state()["plugins"]["panels"].clone();
    assert_eq!(panels[0]["plugin"], "blockloom.worldgen");
    assert_eq!(panels[0]["panel"]["name"], "worldgen");
    let before = e.state()["project"].clone();
    let seen = e.tool("preview_worldgen", json!({"seed": "4"}));
    assert_eq!(seen["picture"]["width"], 257);
    assert_eq!(seen["seed"], 4);
    assert_eq!(seen["source"]["file"], "assets/worlds/land.blockgen");
    assert!(seen["summary"].as_str().unwrap().contains("Pine"));
    let cut = e.tool("preview_worldgen", json!({"view": "slice", "z": 10}));
    assert_ne!(cut["picture"]["rgb"], seen["picture"]["rgb"]);
    assert_eq!(e.state()["project"], before);
    assert!(!e.dir.join("terrain").exists(), "a preview writes nothing");

    // A card's number changes that number alone, in a draft.
    let board = e.tool("outline_worldgen", json!({}));
    assert_eq!(board["problem"], Value::Null, "{board}");
    assert_eq!(board["source_text"], LAND);
    let draft = e.tool(
        "set_worldgen_value",
        json!({"path": "/parameters/tall/value", "value": "3"}),
    );
    let text = draft["text"].as_str().unwrap();
    assert_eq!(text, LAND.replace("\"value\": 14", "\"value\": 3"));
    let flat = e.tool("preview_worldgen", json!({"seed": "4", "text": text}));
    let range = |v: &Value| {
        let ground = &v["report"]["ground"];
        ground[1].as_f64().unwrap() - ground[0].as_f64().unwrap()
    };
    assert!(
        range(&flat) < range(&seen) / 2.0,
        "{} {}",
        flat["report"],
        seen["report"]
    );
    let wrong = e.tool(
        "outline_worldgen",
        json!({"text": LAND.replace("Hut.blockprefab", "Gone.blockprefab")}),
    );
    assert!(wrong["problem"].as_str().unwrap().contains("Gone"));

    // Growing is one undo step, and the same whichever door it goes by.
    let grown = e.tool("grow_world", json!({"seed": "4"}));
    assert_eq!(grown["report"], Value::Null);
    let buildings = grown["buildings"].as_u64().unwrap() as usize;
    assert!(buildings >= 3, "{grown}");
    assert_eq!(e.named("Hut").len(), buildings);
    assert_eq!(e.named("Road road").len(), 1);
    assert!(
        !e.problems().contains("World generator"),
        "{}",
        e.problems()
    );
    let there = e.state()["project"]["actors"].clone();
    e.run("undo", json!({}));
    assert!(e.named("Hut").is_empty() && e.named("Road road").is_empty());
    e.run("redo", json!({}));
    assert_eq!(e.state()["project"]["actors"], there);
    e.run("grow_world", json!({"actorId": land, "seed": 4}));
    assert_eq!(e.state()["project"]["actors"], there);

    // A hut moved by hand stays there, and one deleted stays gone.
    let huts: Vec<String> = e
        .named("Hut")
        .iter()
        .map(|a| a["id"].as_str().unwrap().to_owned())
        .collect();
    e.run(
        "set_property",
        json!({"target": format!("actor:{}/Place", huts[0]), "path": "placement.position", "value": [1.0, 40.0, 2.0]}),
    );
    // Deleting an actor leaves what hangs off it, so its roof goes by itself.
    let mut roofs = e.named("Roof").into_iter();
    let roof = roofs.find(|a| a.to_string().contains(&huts[1])).unwrap();
    e.run("remove_actor", json!({"actorId": roof["id"]}));
    e.run("remove_actor", json!({"actorId": huts[1]}));
    let again = e.run("grow_world", json!({}));
    assert_eq!(again["yours"], 2, "{again}");
    let ids: Vec<Value> = e.named("Hut").iter().map(|a| a["id"].clone()).collect();
    assert!(ids.contains(&json!(huts[0])) && !ids.contains(&json!(huts[1])));

    // Closed and opened, it is the same project with the same files.
    let kept = e.state()["project"]["actors"].clone();
    e.run("close_project", json!({}));
    e.run("open_project", json!({"path": e.dir}));
    assert_eq!(e.state()["project"]["actors"], kept);
    let store = |dir: &Path| {
        let files = std::fs::read_dir(dir.join("terrain")).unwrap().flatten();
        files.map(|f| f.file_name()).collect::<Vec<_>>().len()
    };
    let tidy = store(&e.dir);
    e.run("grow_world", json!({}));
    assert_eq!(e.state()["project"]["actors"], kept);
    assert_eq!(
        store(&e.dir),
        tidy,
        "growing the same land writes nothing new"
    );

    // Neither opening it nor its prefab's file changing is work by hand: the
    // huts of a seed still make way for the next one's, with every part.
    let reopen = || {
        e.run("close_project", json!({}));
        e.run("open_project", json!({"path": e.dir}));
    };
    reopen();
    let other = e.run("grow_world", json!({"seed": 9}));
    assert_eq!(other["yours"], 2, "{other}");
    let stood = other["buildings"].as_u64().unwrap() as usize;
    // A part its prefab gained is numbered as it comes in.
    let count = |names: [&str; 3]| {
        let actors = e.actors();
        let called = |name: &str| {
            let names = actors.iter().filter_map(|a| a["name"].as_str());
            names.filter(|n| n.starts_with(name)).count()
        };
        names.map(called)
    };
    let parts = ["Hut", "Roof", "Chimney"];
    assert_eq!(count(parts), [stood + 1, stood + 1, 0]);
    e.run("save_project", json!({}));
    hut_of(&[part("Chimney", 3.0)]);
    reopen();
    assert_eq!(count(parts), [stood + 1, 0, stood + 1]);
    let back = e.run("grow_world", json!({"seed": 4}));
    assert_eq!(back["yours"], 2, "{back}");
    assert_eq!(count(parts), [ids.len(), 0, ids.len()]);
    // No two copies of a prefab share a collider, or the game wouldn't start.
    let problems = e.problems();
    assert!(!problems.contains("is used on"), "{problems}");

    // A repainted hut and one with something hung off it are yours.
    let huts: Vec<String> = e
        .named("Hut")
        .iter()
        .map(|a| a["id"].as_str().unwrap().to_owned())
        .filter(|id| *id != huts[0])
        .collect();
    e.run(
        "set_property",
        json!({"target": format!("actor:{}/Look", huts[0]), "path": "visual.color", "value": "#3060A0"}),
    );
    e.run("add_actor", json!({"shape": "Cuboid", "name": "Lamp"}));
    let lamp = e.named("Lamp")[0]["id"].clone();
    e.run(
        "add_actor_component",
        json!({"actorId": lamp, "component": {"component": "Parent", "parent": huts[1]}}),
    );
    let next = e.run("grow_world", json!({"seed": 9}));
    assert_eq!(next["yours"], 4, "{next}");
    let now: Vec<Value> = e.named("Hut").iter().map(|a| a["id"].clone()).collect();
    assert!(now.contains(&json!(huts[0])) && now.contains(&json!(huts[1])));
    assert_eq!(e.named("Lamp").len(), 1);

    // The graph changing outside is something to say.
    write(
        &e.dir,
        "assets/worlds/land.blockgen",
        &LAND.replace("\"value\": 14", "\"value\": 9"),
    );
    assert!(e.problems().contains("grow it again"), "{}", e.problems());

    // Land from nothing, twice: each has a graph of its own, and one undo
    // takes it out again.
    let before = e.state()["project"]["actors"].clone();
    let made = e.run("add_land", json!({}));
    assert_eq!(made["graph"], "assets/worlds/land-2.blockgen", "{made}");
    assert!(made["summary"].as_str().unwrap().contains("Tree"), "{made}");
    let land = e.named("Land").len();
    let crags = e.run("add_land", json!({"form": "Solid", "name": "Fells"}));
    assert_eq!(crags["graph"], "assets/worlds/crags.blockgen", "{crags}");
    assert_eq!(e.named("Fells").len(), 1);
    let state = e.state();
    let actors = state["project"]["actors"].as_array().unwrap().iter();
    let ground = actors.filter(|a| a["name"].as_str().unwrap().starts_with("Ground "));
    assert!(ground.count() >= 16);
    e.run("save_project", json!({}));
    let report = e.run("validate_project", json!({"path": e.dir}));
    assert_eq!(report["valid"], true, "{report}");
    e.run("undo", json!({}));
    assert_eq!((e.named("Fells").len(), e.named("Land").len()), (0, land));
    e.run("undo", json!({}));
    assert_eq!(e.state()["project"]["actors"], before);
    e.run("close_project", json!({}));
    std::fs::remove_dir_all(&data).ok();
}

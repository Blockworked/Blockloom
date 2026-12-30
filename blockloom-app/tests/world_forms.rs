//! The other forms land takes, through the editor's own commands: 3D ground
//! with a tunnel through it, and tiles seen from above. Each is previewed,
//! grown, undone, opened again and matched to an example of itself.

use blockloom_app::{AppHandle, Backend};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const HILLS: &str = r#"{
  "version": 2,
  "climate": {"temperature": 0, "moisture": 0},
  "caves": [{"wander": 0, "points": [[-70, 9, 4], [0, 10, 0], [70, 9, -4]], "radius": 4}],
  "biomes": [{
    "name": "country",
    "terrain": {"type": "sum", "inputs": [24,
      {"type": "multiply", "inputs": [{"type": "noise2d", "scale": 50, "octaves": 3, "seed": "own"}, 20]},
      {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
    "materials": {"type": "solidity",
      "solid": {"type": "queue", "queue": [{"type": "horizontal", "top": 23, "material": "sand"}, "grass"]},
      "empty": {"type": "horizontal", "top": 20, "material": "water"}}
  }]
}
"#;

struct Editor {
    backend: Backend,
    dir: PathBuf,
}

impl Editor {
    fn open(projects: &Path, name: &str, mode: &str) -> Self {
        let e = Self {
            backend: Backend::start(AppHandle::new(|_| {})),
            dir: projects.join(name),
        };
        e.run(
            "create_project",
            json!({"name": name, "location": projects, "mode": mode}),
        );
        std::fs::create_dir_all(e.dir.join("assets/worlds")).unwrap();
        std::fs::write(e.dir.join("assets/worlds/hills.blockgen"), HILLS).unwrap();
        e.reopen();
        e
    }

    fn reopen(&self) {
        self.run("close_project", json!({}));
        self.run("open_project", json!({"path": self.dir}));
    }

    fn run(&self, command: &str, args: Value) -> Value {
        self.backend
            .dispatch(command, args.clone())
            .unwrap_or_else(|e| panic!("{command} {args}: {e}"))
    }

    fn tool(&self, name: &str, args: Value) -> Value {
        let command = format!("blockloom.worldgen/{name}");
        self.run("plugin_call", json!({"command": command, "args": args}))
    }

    fn create(&self, name: &str, args: Value) -> Value {
        let seen = self.tool(name, args.clone());
        assert!(seen["review"].is_object(), "{}", seen["summary"]);
        let command = format!("blockloom.worldgen/{name}");
        self.run(
            "plugin_apply_output",
            json!({"command": command, "args": args, "expected": seen["review"]}),
        );
        seen
    }

    fn actors(&self) -> Value {
        self.run("get_state", json!({}))["project"]["actors"].clone()
    }

    fn set(&self, target: &str, path: &str, value: Value) {
        self.run(
            "set_property",
            json!({"target": target, "path": path, "value": value}),
        );
    }

    /// Grows it, undoes that and does it again, and opens the project anew.
    fn grow(&self, seed: i64) -> Value {
        let before = self.actors();
        let grown = self.run("grow_world", json!({"seed": seed}));
        let there = self.actors();
        assert_ne!(there, before);
        self.run("undo", json!({}));
        assert_eq!(self.actors(), before);
        self.run("redo", json!({}));
        assert_eq!(self.actors(), there);
        self.reopen();
        assert_eq!(self.actors(), there, "saved as it stood");
        self.run("grow_world", json!({}));
        assert_eq!(self.actors(), there, "and the same again");
        grown
    }

    /// Keeps an example of the world and matches a graph to it.
    fn learn(&self, from: Value, start: &str) -> (Value, Value, String) {
        let kept = self.create("add_reference", json!({"name": "country", "from": from}));
        let ask = json!({
            "name": "matched",
            "examples": [{"file": "references/country.blockref", "use": "fit"}],
            "start": start,
            "effort": "quick",
        });
        let fit = self.create("match_reference", ask);
        let text = std::fs::read_to_string(self.dir.join("assets/worlds/matched.blockgen"));
        (kept, fit, text.unwrap())
    }
}

fn number(text: &str, name: &str) -> f64 {
    let doc: Value = serde_json::from_str(text).unwrap();
    doc["parameters"][name]["value"]
        .as_f64()
        .unwrap_or_else(|| panic!("no {name} in {text}"))
}

/// How many colours a preview is drawn in.
fn colours(seen: &Value) -> usize {
    let rgb = seen["picture"]["rgb"].as_str().unwrap().as_bytes();
    // Six digits a pixel.
    let pixels: std::collections::HashSet<_> = rgb.as_chunks::<6>().0.iter().collect();
    pixels.len()
}

#[test]
fn land_becomes_solid_ground_or_a_map_and_is_learned_from_either() {
    let data = std::env::temp_dir().join(format!("blockloom-forms-{}", uuid::Uuid::new_v4()));
    let projects = data.join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    unsafe {
        std::env::set_var("BLOCKLOOM_DATA_DIR", &data);
    }
    solid(&projects);
    above(&projects);
    std::fs::remove_dir_all(&data).ok();
}

fn solid(projects: &Path) {
    let e = Editor::open(projects, "Solid", "ThreeD");
    let land = e.actors()[0]["id"].as_str().unwrap().to_owned();
    let file = json!({"actorId": land, "path": "assets/worlds/hills.blockgen"});
    e.run("use_worldgen_graph", file);
    let part = format!("actor:{land}/Worldgen");
    e.set(&part, "worldgen.form", json!("Solid"));
    e.set(&part, "worldgen.size", json!([128.0, 56.0, 128.0]));

    let map = e.tool("preview_worldgen", json!({"seed": "4"}));
    let cut = e.tool(
        "preview_worldgen",
        json!({"seed": "4", "view": "slice", "z": 0}),
    );
    assert!(colours(&map) > 100, "{}", map["summary"]);
    // Sky, water, sand and grass, each lit at its skin and dark inside.
    assert!(colours(&cut) > 4, "{}", cut["summary"]);

    let grown = e.grow(4);
    let covers = grown["covers"].to_string();
    assert!(
        covers.contains("Sand") && covers.contains("Grass"),
        "{grown}"
    );
    let ground = |actors: &Value| {
        let all = actors.as_array().unwrap().iter();
        all.filter(|a| a["name"].as_str().unwrap().starts_with("Ground "))
            .count()
    };
    assert!(ground(&e.actors()) >= 16, "{}", ground(&e.actors()));

    let world = json!({"kind": "world", "x0": -60, "z0": -60, "x1": 60, "z1": 60, "every": 1});
    let (kept, fit, text) = e.learn(world, "hills");
    let said = kept["summary"].as_str().unwrap();
    assert!(said.contains("Sand"), "{said}");
    let off = fit["matches"][0]["off"].as_f64().unwrap();
    assert!(off < 2.2, "{}", fit["summary"]);
    assert!((number(&text, "land_height") - 24.0).abs() < 7.0, "{text}");
    assert!((number(&text, "sea_level") - 20.0).abs() < 2.0, "{text}");
    e.tool(
        "use_worldgen",
        json!({"file": "assets/worlds/matched.blockgen"}),
    );
    let grown = e.tool("grow_world", json!({"seed": "9"}));
    assert!(grown["covers"].to_string().contains("Sand"), "{grown}");
    e.run("close_project", json!({}));
}

fn above(projects: &Path) {
    let e = Editor::open(projects, "Above", "TwoD");
    let land = e.actors()[0]["id"].as_str().unwrap().to_owned();
    let set = |name: &str, tile: i32| json!({"name": name, "rules": [{"mask": 85, "tile": tile}]});
    let map = json!({
        "tile_size": [16, 16], "width": 128, "height": 128, "sheet_columns": 8, "sheet_rows": 8,
        "tiles": vec![-1; 128 * 128],
        "autotiles": [set("Grass", 1), set("Sand", 2), set("Water", 3)],
    });
    let visual = json!({"shape": "Tilemap", "tilemap": map});
    e.run(
        "set_actor_visual",
        json!({"actorId": land, "visual": visual}),
    );
    let file = json!({"actorId": land, "path": "assets/worlds/hills.blockgen"});
    e.run("use_worldgen_graph", file);
    let part = format!("actor:{land}/Worldgen");
    let form = |e: &Editor| {
        let actors = e.actors();
        let parts = actors[0]["components"].as_array().unwrap().clone();
        let own = parts.iter().find(|c| c["component"] == "Worldgen").unwrap();
        own["worldgen"]["form"].clone()
    };
    assert_eq!(form(&e), "Side", "a generator on a map grows its tiles");
    e.set(&part, "worldgen.floor", json!(20.0));
    let side = e.tool("preview_worldgen", json!({"seed": "4"}));
    assert!(colours(&side) >= 4, "{}", side["summary"]);
    e.set(&part, "worldgen.form", json!("Above"));
    let seen = e.tool("preview_worldgen", json!({"seed": "4"}));
    assert_eq!(colours(&seen), 3, "{}", seen["summary"]);

    let grown = e.grow(4);
    let wet = grown["water"].as_f64().unwrap();
    assert!(
        grown["tiles"] == true && (0.03..0.6).contains(&wet),
        "{grown}"
    );

    // Only covers can be seen on it, and that is all it is matched by.
    let world = json!({"kind": "world", "x0": -64, "z0": -64, "x1": 63, "z1": 63, "every": 1});
    let (kept, fit, _) = e.learn(world, "hills");
    let said = kept["summary"].as_str().unwrap();
    assert!(said.contains("can't be seen"), "{said}");
    let off = fit["matches"][0]["off"].as_f64().unwrap();
    assert!(off < 1.5, "{}", fit["summary"]);
    e.tool(
        "use_worldgen",
        json!({"file": "assets/worlds/matched.blockgen"}),
    );
    let again = e.tool("grow_world", json!({"seed": "9"}));
    let now = again["water"].as_f64().unwrap();
    assert!((now - wet).abs() < 0.2, "{now} under water for {wet}");
    e.run("close_project", json!({}));
}

//! Matching a scene's land to examples through the editor's own commands: an
//! example of land grown and changed by hand, and one drawn as pictures.

use blockloom_app::{AppHandle, Backend};
use blockloom_core::prefab;
use blockloom_core::project::Actor;
use blockloom_core::scene::Visual;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Hills a creator made and nobody will be told the numbers of.
const HIDDEN: &str = r#"{
  "version": 2,
  "climate": {"temperature": 0, "moisture": 0},
  "biomes": [{
    "name": "country",
    "terrain": {"type": "sum", "inputs": [21,
      {"type": "multiply", "inputs": [{"type": "noise2d", "scale": 70, "octaves": 4, "seed": "own"}, 26]},
      {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
    "materials": {"type": "solidity",
      "solid": {"type": "queue", "queue": [{"type": "horizontal", "top": 15, "material": "sand"}, "grass"]},
      "empty": {"type": "horizontal", "top": 12, "material": "water"}},
    "props": [{"id": "pines", "positions": {"type": "triangular", "spacing": 9, "jitter": 0.7, "seed": "p"}, "on": ["grass"], "chance": 0.7,
      "prop": {"type": "object", "name": "Pine", "scale": [0.8, 1.4], "radius": 1}}]
  }],
  "structures": [{"name": "huts", "spacing": 48, "seed": "huts", "floor": [16, 60], "rotate": true, "bed": 5,
    "pieces": [{"type": "prefab", "file": "assets/Hut.blockprefab"}]}]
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

    fn tool(&self, name: &str, args: Value) -> Value {
        let command = format!("blockloom.worldgen/{name}");
        self.run("plugin_call", json!({"command": command, "args": args}))
    }

    /// Looks at what a tool would write, then has it written.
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

    fn named(&self, name: &str) -> usize {
        let state = self.run("get_state", json!({}));
        let actors = state["project"]["actors"].as_array().unwrap().iter();
        actors.filter(|a| a["name"] == name).count()
    }
}

fn write(dir: &Path, path: &str, bytes: &[u8]) {
    let full = dir.join(path);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(full, bytes).unwrap();
}

fn number(text: &str, name: &str) -> f64 {
    let doc: Value = serde_json::from_str(text).unwrap();
    doc["parameters"][name]["value"]
        .as_f64()
        .unwrap_or_else(|| panic!("no {name} in {text}"))
}

#[test]
fn land_is_matched_to_a_scene_and_to_pictures_and_grown() {
    let data = std::env::temp_dir().join(format!("blockloom-refs-{}", uuid::Uuid::new_v4()));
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
    write(&e.dir, "assets/worlds/hidden.blockgen", HIDDEN.as_bytes());
    let hut = Actor::new(
        "Hut",
        Visual::Cuboid {
            color: "#A07040".into(),
            size: [6.0, 4.0, 4.0],
        },
    );
    prefab::write_members(&e.dir, "assets/Hut.blockprefab", &hut, &[]).unwrap();
    // Heights as a creator would paint them: a slope from 6 to 40 metres
    // with hills on it, sand low down, and a map of the same place.
    let side = 128u32;
    let high = |x: u32, z: u32| {
        let wave = (x as f32 / 17.0).sin() * (z as f32 / 13.0).cos();
        22.0 + wave * 9.0 + (z as f32 / 9.0).sin() * 3.0
    };
    let heights = image::GrayImage::from_fn(side, side, |x, z| {
        image::Luma([(high(x, z) / 40.0 * 255.0).round() as u8])
    });
    let map = image::RgbImage::from_fn(side, side, |x, z| {
        image::Rgb(match high(x, z) {
            h if h < 14.0 => [0x3f, 0x76, 0xc4],
            h if h < 18.0 => [0xd8, 0xc8, 0x78],
            _ => [0x5a, 0xa0, 0x50],
        })
    });
    std::fs::create_dir_all(e.dir.join("references")).unwrap();
    heights.save(e.dir.join("references/heights.png")).unwrap();
    map.save(e.dir.join("references/map.png")).unwrap();
    e.run("close_project", json!({}));
    e.run("open_project", json!({"path": e.dir}));
    let state = e.run("get_state", json!({}));
    let land = state["project"]["actors"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    e.run(
        "use_worldgen_graph",
        json!({"actorId": land, "path": "assets/worlds/hidden.blockgen"}),
    );
    e.run("grow_world", json!({"seed": 7}));
    let huts = e.named("Hut");
    assert!(huts >= 6, "{huts} huts to learn from");

    // An example of it as it stands.
    let world = json!({"kind": "world", "x0": -120, "z0": -120, "x1": 119, "z1": 119, "every": 1});
    let kept = e.create("add_reference", json!({"name": "country", "from": world}));
    let said = kept["summary"].as_str().unwrap();
    assert!(
        said.contains("Pine") && said.contains("Hut.blockprefab"),
        "{said}"
    );
    assert!(said.contains("metres"), "{said}");
    assert!(e.dir.join("references/country.blockref").is_file());

    // A match of it has to be walkable near the middle, on every seed.
    let ask = json!({
        "name": "matched",
        "examples": [{"file": "references/country.blockref", "use": "fit"}],
        "start": "hills",
        "effort": "quick",
        "wants": [
            {"rule": "route", "from_x": 0, "from_z": 0, "to_x": 24, "to_z": 20, "must": false},
            {"rule": "flat_spot", "x": 0, "z": 0, "within": 60, "size": 6, "uneven": 2, "must": false},
            {"rule": "water", "x0": -100, "z0": -100, "x1": 99, "z1": 99, "least": 0, "most": 60}
        ],
    });
    let fit = e.create("match_reference", ask.clone());
    let said = fit["summary"].as_str().unwrap();
    let off = fit["matches"][0]["off"].as_f64().unwrap();
    assert!(off < 1.8, "{said}");
    assert!(
        !said.contains("UNKNOWN") && !said.contains("block"),
        "{said}"
    );
    let text = std::fs::read_to_string(e.dir.join("assets/worlds/matched.blockgen")).unwrap();
    assert!((number(&text, "land_height") - 21.0).abs() < 5.0);
    assert!((number(&text, "sea_level") - 12.0).abs() < 1.5);
    assert!(text.contains("\"object\"") && text.contains("Hut.blockprefab"));
    assert!(e.dir.join("references/matched.blockmatch").is_file());
    // The same ask gives the same answer.
    assert_eq!(e.tool("match_reference", ask)["output"], fit["output"]);

    // It grows like any other graph.
    e.tool(
        "use_worldgen",
        json!({"file": "assets/worlds/matched.blockgen"}),
    );
    let grown = e.tool("grow_world", json!({"seed": "31"}));
    let now = e.named("Hut");
    assert!(
        (huts / 3..=huts * 3).contains(&now),
        "{now} huts for {huts}"
    );
    assert!(grown["things"][0][1].as_u64().unwrap() > 60, "{grown}");
    assert!(
        grown["covers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c[0] == "Sand"),
        "{grown}"
    );

    // The same from two pictures.
    e.create(
        "add_reference",
        json!({"name": "drawn", "from": {
        "kind": "map", "picture": "references/map.png", "heights": "references/heights.png",
        "width": 256, "every": 2, "black": 0, "white": 40,
        "legend": [
            {"color": "#5aa050", "block": "grass"},
            {"color": "#d8c878", "block": "Sand"},
            {"color": "#3f76c4", "block": "water"}
        ]}}),
    );
    e.create(
        "match_reference",
        json!({"name": "from_pictures", "examples": [{"file": "references/drawn.blockref"}], "start": "hills", "effort": "quick"}),
    );
    let text = std::fs::read_to_string(e.dir.join("assets/worlds/from_pictures.blockgen")).unwrap();
    assert!((number(&text, "land_height") - 22.0).abs() < 5.0, "{text}");
    assert!((number(&text, "sea_level") - 14.0).abs() < 2.0, "{text}");
    e.run("close_project", json!({}));
    std::fs::remove_dir_all(&data).ok();
}

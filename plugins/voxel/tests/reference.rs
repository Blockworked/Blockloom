//! Worldgen from a reference, asked the way the editor asks: an example is
//! kept, a match is made from it, and what comes out plays like any other
//! graph and remembers nothing of where it came from.
use blockloom_plugin_api::manifest::Capability;
use blockloom_plugin_host::{
    native::NativeModule,
    services::{HostServices, ServiceProvider},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

const ID: &str = "com.blockworked.voxel";
const GRAPH: &str = "assets/worlds/survival.blockgen";

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The editor's private reader, with pictures as raw `width height` files
/// so the test needs no decoder.
struct References(PathBuf);

impl ServiceProvider for References {
    fn call(&self, _: &str, service: &str, input: &Value) -> Option<Result<Value, String>> {
        (service == "references.read").then(|| {
            let path = input["path"].as_str().unwrap();
            assert!(path.starts_with("references/"), "{path}");
            let data = std::fs::read(self.0.join(path)).map_err(|e| e.to_string())?;
            if input["as"] == "text" {
                return Ok(json!({"text": String::from_utf8(data).unwrap()}));
            }
            let edge = |n: usize| u32::from_le_bytes(data[n..n + 4].try_into().unwrap());
            use base64::Engine as _;
            let rgba = base64::engine::general_purpose::STANDARD.encode(&data[8..]);
            Ok(json!({"width": edge(0), "height": edge(4), "rgba": rgba}))
        })
    }
}

struct Project {
    dir: tempfile::TempDir,
    world: Value,
}

impl Project {
    fn new(world: Value) -> Project {
        let dir = tempfile::tempdir().unwrap();
        copy(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("samples/mini-survival"),
            dir.path(),
        );
        std::fs::create_dir(dir.path().join("references")).unwrap();
        let mut settings = json!({
            "preset": "graph", "worldgen_file": GRAPH,
            "block_set": "assets/blocks/survival.blockset",
            "seed": 7, "size": [256, 64, 256],
        });
        for (k, v) in world.as_object().unwrap() {
            settings[k] = v.clone();
        }
        Project {
            dir,
            world: settings,
        }
    }

    fn module(&self, editor: bool) -> NativeModule {
        let mut services = HostServices::new("0.0.1").with_assets(self.dir.path().to_path_buf());
        if editor {
            services = services.with_provider(Arc::new(References(self.dir.path().into())));
        }
        unsafe {
            NativeModule::from_entry(
                blockloom_voxel::blockloom_plugin_entry_v1,
                BTreeSet::from([Capability::ProjectStorage]),
                services.for_plugin(ID),
            )
        }
        .unwrap()
    }

    fn project(&self) -> Value {
        json!({"resources": [{"type_id": "world", "payload": self.world}]})
    }

    /// Asks as the editor would, on a player that has started no game.
    fn ask(&self, op: &str, mut args: Value) -> Result<Value, String> {
        args["$project"] = self.project();
        let m = self.module(true);
        m.call_json(op, &args).map_err(|e| {
            let logs: Vec<String> = m.take_logs().into_iter().map(|l| l.1).collect();
            format!("{e:?} {}", logs.join("\n"))
        })
    }

    fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        let path = self.dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(path)).unwrap()
    }

    /// Keeps an example and gives its path.
    fn example(&self, name: &str, from: Value) -> String {
        let got = self
            .ask(
                "reference.capture",
                json!({"name": name, "from": from, "note": "drawn by ZEBRA_SENTINEL"}),
            )
            .unwrap_or_else(|e| panic!("{e}"));
        println!("--- {name}\n{}", got["summary"].as_str().unwrap());
        let path = format!("references/{name}.blockref");
        self.write(&path, got["output"].as_str().unwrap());
        path
    }
}

/// The sample's graph with other numbers: the land somebody has in mind.
fn hidden(project: &Project) {
    let text = project
        .read(GRAPH)
        .replace(r#""base": 22, "sea": 20"#, r#""base": 31, "sea": 27"#)
        .replace(r#""scale": 48"#, r#""scale": 74"#)
        .replace(r#""name": "hills"}, 6]"#, r#""name": "hills"}, 13]"#);
    assert_ne!(text, project.read(GRAPH));
    project.write("assets/worlds/hidden.blockgen", text);
}

fn number(text: &str, pointer: &str) -> f64 {
    let v: Value = serde_json::from_str(text).unwrap();
    v.pointer(pointer).and_then(Value::as_f64).unwrap()
}

#[test]
fn a_creators_own_graph_turns_toward_an_example_and_keeps_the_rest() {
    let p = Project::new(json!({}));
    hidden(&p);
    let example = p.example(
        "lakes",
        json!({"kind": "graph", "file": "assets/worlds/hidden.blockgen", "seed": "991",
            "x0": 0, "z0": 0, "x1": 143, "z1": 111}),
    );
    let ask = json!({"name": "matched", "examples": [{"file": example, "use": "fit"}],
        "start": "file", "file": GRAPH, "keep": ["wheat chance"], "wants": [], "effort": "quick", "pick": 1});
    let got = p
        .ask("reference.match", ask.clone())
        .unwrap_or_else(|e| panic!("{e}"));
    println!("{}", got["summary"].as_str().unwrap());
    let text = got["output"].as_str().unwrap();
    let (base, sea) = (
        number(text, "/constants/base"),
        number(text, "/constants/sea"),
    );
    assert!((base - 31.0).abs() < 3.0, "{base}");
    assert!((sea - 27.0).abs() < 1.6, "{sea}");
    assert!(got["matches"][0]["off"].as_f64().unwrap() < 1.5, "{got}");

    // Only numbers moved: with every number blanked, the files are one.
    let blank = |t: &str| -> String {
        let mut out = String::new();
        let mut quoted = false;
        for c in t.chars() {
            quoted ^= c == '"';
            if quoted || !(c.is_ascii_digit() || ".-".contains(c)) {
                out.push(c);
            }
        }
        out
    };
    assert_eq!(blank(text), blank(&p.read(GRAPH)));
    assert!(text.contains(r#""on": ["grass"], "chance": 0.15"#), "kept");
    assert!(!text.contains("ZEBRA_SENTINEL") && !text.contains("lakes"));

    // It plays, in a game that knows nothing of references.
    p.write("assets/worlds/matched.blockgen", text);
    let game = p.module(false);
    let mut world = p.world.clone();
    world["worldgen_file"] = "assets/worlds/matched.blockgen".into();
    let started = game
        .call_json(
            "world.start",
            &json!({"resources": [{"type_id": "world", "payload": world}]}),
        )
        .unwrap();
    assert!(!started.to_string().contains("\"error\""), "{started}");
    assert!(
        game.call_json("reference.match", &json!({"examples": [{"file": example}]}))
            .is_err()
    );

    // The record asks again and gets the same answer, whatever the threads
    // did. Only it holds where the match came from.
    let record = got["record"].as_str().unwrap();
    assert!(record.contains("references/lakes.blockref") && !record.contains("ZEBRA_SENTINEL"));
    p.write("references/matched.blockmatch", record);
    let again = p
        .ask(
            "reference.match",
            json!({"name": "other", "again": "references/matched.blockmatch", "pick": 1}),
        )
        .unwrap();
    assert_eq!(again["output"], got["output"]);
    assert_eq!(again["summary"], got["summary"]);
}

/// Lines that build a small hut with its floor's lowest corner at `at`:
/// planks to stand on, two walls and a roof.
fn hut([x, y, z]: [i64; 3]) -> Vec<String> {
    let mut lines = Vec::new();
    for dx in 0..3 {
        for dz in 0..3 {
            lines.push(format!("set {} {y} {} glow", x + dx, z + dz));
            lines.push(format!("set {} {} {} wood", x + dx, y + 3, z + dz));
        }
        for dy in 1..3 {
            lines.push(format!("set {} {} {z} stone", x + dx, y + dy));
        }
    }
    lines
}

fn heights(p: &Project, file: &str) -> Vec<i64> {
    let got = p
        .ask(
            "worldgen.preview",
            json!({"file": file, "view": "map", "x0": 0, "x1": 160, "z0": 0, "z1": 160}),
        )
        .unwrap();
    got["heights"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h.as_i64().unwrap())
        .collect()
}

/// An example from the world as it is built: trees looked through, huts
/// found where they stand, and new land that gets huts of its own while a
/// place built by hand keeps its floor.
#[test]
fn the_projects_own_world_gives_an_example_and_its_huts_come_along() {
    // Bare meadow, so a preview's heights are the ground's.
    let plain = Project::new(json!({"size": [160, 64, 160]}));
    let bare = {
        let mut v: Value = serde_json::from_str(&plain.read(GRAPH)).unwrap();
        for biome in v["biomes"].as_array_mut().unwrap() {
            biome.as_object_mut().unwrap().remove("props");
        }
        v["constants"]["sea"] = json!(2);
        v["default_biome"] = "meadow".into();
        v["biome_map"] = json!(0);
        v.to_string()
    };
    plain.write(GRAPH, &bare);
    let tops = heights(&plain, GRAPH);
    let top = |x: i64, z: i64| tops[(z * 160 + x) as usize];
    let mut spots = Vec::new();
    for gz in 0..4 {
        for gx in 0..4 {
            // Loose rows, each hut on the highest ground under it.
            let (x, z) = (12 + gx * 38 + (gz * 7) % 11, 10 + gz * 38 + (gx * 5) % 9);
            let floor = (0..3)
                .flat_map(|dx| (0..3).map(move |dz| top(x + dx, z + dz)))
                .max();
            spots.push([x, floor.unwrap() + 1, z]);
        }
    }
    let mut world = plain.world.clone();
    world["edits"] = json!(spots.iter().flat_map(|s| hut(*s)).collect::<Vec<_>>());
    let p = Project { world, ..plain };
    let [x, y, z] = spots[0];
    let stamp = p
        .ask(
            "editor.capture_stamp",
            json!({"name": "hut", "from": [x, y, z], "to": [x + 2, y + 3, z + 2],
                "pivot": [x + 1, y, z + 1], "opening": false, "opening_from": [0, 0, 0],
                "opening_to": [0, 0, 0], "leave": []}),
        )
        .unwrap();
    p.write(
        "assets/stamps/hut.blockstamp",
        stamp["output"].as_str().unwrap(),
    );

    let example = p.example(
        "village",
        json!({"kind": "world", "x0": 0, "z0": 0, "x1": 159, "z1": 159, "every": 1,
            "stamps": ["assets/stamps/hut.blockstamp"], "things": []}),
    );
    let kept: Value = serde_json::from_str(&p.read(&example)).unwrap();
    let mut found: Vec<Vec<i64>> = kept["stamps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            s["at"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n.as_i64().unwrap())
                .collect()
        })
        .collect();
    let mut built: Vec<Vec<i64>> = spots
        .iter()
        .map(|[x, y, z]| vec![x + 1, *y, z + 1])
        .collect();
    found.sort();
    built.sort();
    assert_eq!(found, built);
    assert_eq!(kept["soil"]["grass"], json!(["dirt", 3]));
    assert_eq!(kept["rock"], "stone");

    let got = p
        .ask(
            "reference.match",
            json!({"name": "new", "examples": [{"file": example, "use": "fit"}], "start": "hills",
                "effort": "quick", "stamps": true, "pick": 1,
                "wants": [
                    {"rule": "flat_spot", "x": 60, "z": 60, "within": 40, "size": 5, "uneven": 2, "must": true, "seeds": "every"},
                    {"rule": "route", "from_x": 20, "from_z": 20, "to_x": 60, "to_z": 20, "must": false, "seeds": "world"},
                    {"rule": "water", "x0": 0, "z0": 0, "x1": 100, "z1": 100, "least": 0, "most": 5, "must": true, "seeds": "every"}],
                "hold": [{"from": [70, 30, 70], "to": [78, 36, 76], "ease": 14}]}),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    println!("{}", got["summary"].as_str().unwrap());
    let text = got["output"].as_str().expect("every rule holds");
    let doc: Value = serde_json::from_str(text).unwrap();
    assert!(doc["exports"]["kept_places"].is_object());
    assert!(text.contains("assets/stamps/hut.blockstamp"));

    // Only its huts, for a graph that is fine as it is.
    let got = p
        .ask(
            "reference.match",
            json!({"name": "same", "examples": [{"file": example, "use": "stamps"}],
                "start": "file", "file": GRAPH, "effort": "quick", "pick": 1}),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    println!("{}", got["summary"].as_str().unwrap());
    let mut doc: Value = serde_json::from_str(got["output"].as_str().unwrap()).unwrap();
    let props = doc["biomes"][0]["props"].take();
    assert_eq!(props.as_array().unwrap().len(), 1);
    assert_eq!(props[0]["id"], "hut");
    doc["biomes"][0].as_object_mut().unwrap().remove("props");
    assert_eq!(doc, serde_json::from_str::<Value>(&bare).unwrap());
}

/// `width height` and the colors, as [`References`] reads them.
fn picture(width: u32, height: u32, at: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
    let mut data = [width.to_le_bytes(), height.to_le_bytes()].concat();
    for y in 0..height {
        for x in 0..width {
            data.extend(at(x, y));
            data.push(255);
        }
    }
    data
}

/// A height picture and a colored map of land nobody here has a graph for.
/// Half the map is a color its legend doesn't explain.
#[test]
fn pictures_of_land_are_an_example_too() {
    let p = Project::new(json!({}));
    hidden(&p);
    // A height picture shows the ground, not the trees on it.
    let mut bare: Value = serde_json::from_str(&p.read("assets/worlds/hidden.blockgen")).unwrap();
    for biome in bare["biomes"].as_array_mut().unwrap() {
        biome.as_object_mut().unwrap().remove("props");
    }
    p.write("assets/worlds/hidden.blockgen", bare.to_string());
    let tops = heights(&p, "assets/worlds/hidden.blockgen");
    let top = |x: u32, z: u32| tops[(z * 160 + x) as usize];
    p.write(
        "references/tops.png",
        picture(160, 160, |x, z| [(top(x, z) * 4) as u8; 3]),
    );
    p.write(
        "references/map.png",
        picture(160, 160, |x, z| match top(x, z) {
            _ if z > 80 => [200, 40, 200],
            ..=27 => [0x3f, 0x76, 0xc4],
            _ => [0x5a, 0xa0, 0x50],
        }),
    );
    let legend =
        json!([{"color": "#3f76c4", "block": "water"}, {"color": "#5aa050", "block": "grass"}]);
    let example = p.example(
        "drawn",
        json!({"kind": "map", "picture": "references/map.png", "legend": legend, "width": 160,
            "every": 1, "x0": 0, "z0": 0, "heights": "references/tops.png",
            "black": 0, "white": 63.75, "relief": 32}),
    );
    let ask = |wants: Value| {
        p.ask(
            "reference.match",
            json!({"name": "drawn", "examples": [{"file": example, "use": "fit"}],
                "start": "file", "file": GRAPH, "wants": wants, "effort": "quick", "pick": 1}),
        )
        .unwrap_or_else(|e| panic!("{e}"))
    };
    let got = ask(json!([]));
    let summary = got["summary"].as_str().unwrap();
    println!("{summary}");
    let text = got["output"].as_str().unwrap();
    let base = number(text, "/constants/base");
    assert!((base - 31.0).abs() < 3.5, "{base}");
    // A height picture says nothing of trees or wheat, so theirs stay.
    let before: Value = serde_json::from_str(&p.read(GRAPH)).unwrap();
    let after: Value = serde_json::from_str(text).unwrap();
    for (a, b) in before["biomes"]
        .as_array()
        .unwrap()
        .iter()
        .zip(after["biomes"].as_array().unwrap())
    {
        assert_eq!(a["props"], b["props"]);
    }
    // A rule no land of this kind can keep gives nothing to save, and says
    // which seed shows it.
    let got = ask(
        json!([{"rule": "height", "x0": 0, "z0": 0, "x1": 90, "z1": 90,
        "least": 30, "most": 31, "must": true, "seeds": "every"}]),
    );
    assert!(got["output"].is_null(), "{got}");
    let summary = got["summary"].as_str().unwrap();
    println!("{summary}");
    assert!(summary.contains("seed"), "{summary}");
}

/// A drawing seen from the ground tells how high and how rough the land
/// is, and says nothing of where anything stands.
#[test]
fn a_drawing_from_the_ground_leads_to_land_like_it() {
    let p = Project::new(json!({}));
    let skyline = |x: u32| {
        let t = f64::from(x) / 240.0 * std::f64::consts::TAU;
        58.0 + 14.0 * (t * 1.7).sin() + 7.0 * (t * 4.3 + 1.0).sin() + 3.0 * (t * 9.1).sin()
    };
    p.write(
        "references/ridge.png",
        picture(240, 135, |x, y| {
            if f64::from(y) < skyline(x) {
                [0x8f, 0xb8, 0xe0]
            } else {
                [0x5a, 0xa0, 0x50]
            }
        }),
    );
    let example = p.example(
        "ridge",
        json!({"kind": "view", "picture": "references/ridge.png",
            "legend": [{"color": "#8fb8e0", "block": "sky"}, {"color": "#5aa050", "block": "grass"}],
            "across": 70, "horizon": 55, "eye": 2}),
    );
    let got = p
        .ask(
            "reference.match",
            json!({"name": "ridge", "examples": [{"file": example, "use": "fit"}],
                "start": "any", "wants": [], "effort": "quick", "pick": 1}),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    println!("{}", got["summary"].as_str().unwrap());
    assert!(got["matches"].as_array().unwrap().len() > 1, "{got}");
    assert!(got["output"].is_string());
}

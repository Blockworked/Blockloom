//! Terrain ecology through the editor's own commands: rules and masks are
//! undo steps of the terrain, they survive a save and a pack, what the editor
//! explains is what stands, and a terrain without rules is saved as it
//! always was.

use blockloom_app::{AppHandle, Backend};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

struct Editor {
    backend: Backend,
    land: String,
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

    fn edit(&self, change: Value) {
        self.run(
            "edit_ecology",
            json!({"actorId": self.land, "edit": change}),
        );
    }

    fn actor(&self, id: &str) -> Value {
        let state = self.run("get_state", json!({}));
        let actors = state["project"]["actors"].as_array().unwrap();
        actors.iter().find(|a| a["id"] == id).unwrap().clone()
    }

    fn terrain(&self) -> Value {
        let actor = self.actor(&self.land);
        let components = actor["components"].as_array().unwrap();
        components
            .iter()
            .find(|c| c["component"] == "Terrain")
            .unwrap()["terrain"]
            .clone()
    }

    fn report(&self) -> Value {
        self.run("ecology_report", json!({"actorId": self.land}))
    }

    /// How many of a scatter layer stand.
    fn standing(&self, layer: usize) -> u64 {
        self.report()["layers"][layer]["standing"].as_u64().unwrap()
    }
}

fn scatter(k: usize) -> Value {
    json!({"kind": "Scatter", "layer": k})
}

/// Every saved file that isn't a cache.
fn saved(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut left = vec![dir.to_path_buf()];
    let mut out = Vec::new();
    while let Some(folder) = left.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() && !path.ends_with(".blockloom") {
                left.push(path);
            } else if path
                .extension()
                .is_some_and(|e| e == "blockloom" || e == "json")
            {
                out.push((path.clone(), std::fs::read(&path).unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn rules_are_edited_undone_saved_and_explained() {
    let data = std::env::temp_dir().join(format!("blockloom-ecology-{}", uuid::Uuid::new_v4()));
    let projects = data.join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    unsafe {
        std::env::set_var("BLOCKLOOM_DATA_DIR", &data);
    }
    let mut e = Editor {
        backend: Backend::start(AppHandle::new(|_| {})),
        land: String::new(),
    };
    let dir = projects.join("Heath");
    e.run(
        "create_project",
        json!({"name": "Heath", "location": projects, "mode": "ThreeD"}),
    );
    let land = e.run("add_actor", json!({"shape": "Cuboid", "name": "Land"}));
    e.land = land.as_str().unwrap().to_owned();
    e.run(
        "add_actor_component",
        json!({"actorId": e.land, "component": {"component": "Terrain", "terrain": {"scatter": [
            {"name": "Trees", "density": 0.1, "spacing": 30.0, "radius": 0.5, "clumping": 0.0},
            {"name": "Ferns", "density": 20.0, "spacing": 2.0, "radius": 0.3, "clumping": 0.0},
        ]}}}),
    );
    e.run("save_project", json!({}));

    // A terrain nobody gave a rule says nothing of them in its file.
    let plain = e.terrain();
    assert!(plain.get("ecology").is_none(), "{plain}");
    assert!(plain["scatter"][1].get("rules").is_none(), "{plain}");
    let text = |dir: &Path| -> String {
        let files = saved(dir).into_iter();
        files
            .map(|(_, bytes)| String::from_utf8_lossy(&bytes).into_owned())
            .collect()
    };
    for word in ["\"ecology\"", "\"rules\""] {
        assert!(!text(&dir).contains(word), "{word} in a plain project");
    }
    let why = e.refuse("explain_terrain", json!({"actorId": e.land, "at": [0, 0]}));
    assert!(why.contains("edit-ecology"), "{why}");

    // One rule: one undo step, and the ferns gather.
    e.edit(json!({"kind": "AddRule", "layer": scatter(1), "preset": "Understory", "of": "Trees"}));
    let ruled = e.terrain();
    let under = e.standing(1);
    assert!(under > 0);
    let report = e.report();
    assert!(
        report["layers"][1]["rules"][0]["problem"].is_null(),
        "{report}"
    );
    e.run("undo", json!({}));
    assert_eq!(e.terrain(), plain);
    e.run("redo", json!({}));
    assert_eq!(e.terrain(), ruled);
    assert_eq!(e.standing(1), under);

    // Off, the same seed fills the place again, and every fern that stood
    // under a tree stands there still.
    e.edit(json!({"kind": "Settings", "enabled": false}));
    assert!(e.standing(1) > under * 2, "{} and {under}", e.standing(1));
    e.edit(json!({"kind": "Settings", "enabled": true}));
    assert_eq!(e.standing(1), under);

    // Every layer tells of its own nearest spot, and the steps say what the
    // rule did.
    let told = e.run("explain_terrain", json!({"actorId": e.land, "at": [3, 4]}));
    assert_eq!(told.as_array().unwrap().len(), 2, "{told}");
    let fern = e.run(
        "explain_terrain",
        json!({"actorId": e.land, "at": [3, 4], "layer": scatter(1)}),
    );
    assert!(fern[0]["steps"].as_array().unwrap().len() >= 2, "{fern}");
    let why = e.refuse(
        "explain_terrain",
        json!({"actorId": e.land, "at": [9999, 0]}),
    );
    assert!(why.contains("off the terrain"), "{why}");

    // A rule that looks down its own list is named, skipped and mended by
    // moving the layer.
    e.edit(json!({"kind": "MoveLayer", "layer": scatter(1), "to": 0}));
    let report = e.report();
    assert!(
        report["layers"][0]["rules"][0]["problem"].is_string(),
        "{report}"
    );
    e.run("undo", json!({}));

    // Another name keeps the rule pointing at the same trees.
    e.edit(json!({"kind": "RenameLayer", "layer": scatter(0), "name": "Oaks"}));
    assert_eq!(e.standing(1), under);
    assert!(e.report()["layers"][1]["rules"][0]["problem"].is_null());

    // A mask that keeps clear, painted: nothing stands on the paint.
    e.edit(json!({"kind": "AddMask", "name": "Camp", "keep_clear": true}));
    e.run(
        "paint_terrain",
        json!({"actorId": e.land, "stroke": {
            "brush": {"op": "Paint", "target": {"kind": "Mask", "layer": 0},
                "radius": 20.0, "strength": 1.0, "falloff": 0.0},
            "stamps": [[0.0, 0.0], [0.0, 0.0], [0.0, 0.0]],
        }}),
    );
    let cleared = e.standing(1);
    assert!(cleared < under, "{cleared} of {under}");
    let fern = e.run(
        "explain_terrain",
        json!({"actorId": e.land, "at": [0, 0], "layer": scatter(1)}),
    );
    assert_eq!(fern[0]["stands"], false, "{fern}");

    // Saved, closed and opened again, it is the same land and the same ferns.
    let before = e.terrain();
    e.run("save_project", json!({}));
    let first = saved(&dir);
    e.run("close_project", json!({}));
    e.run("open_project", json!({"path": dir}));
    assert_eq!(e.terrain(), before);
    assert_eq!(e.standing(1), cleared);
    e.run("save_project", json!({}));
    let again = saved(&dir);
    assert_eq!(again.len(), first.len());
    for (a, b) in first.iter().zip(&again) {
        assert!(a == b, "saving again changed {}", a.0.display());
    }

    drop(e);
    std::fs::remove_dir_all(&data).ok();
}

//! Corridors end to end through the editor's own commands: every edit is
//! baked before it is filed, a bad one keeps the last good corridor, and
//! undo, save, an edit outside the editor and a lost shelf all come back to
//! the same bake.

use blockloom_app::{AppHandle, Backend};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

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

    fn report(&self, id: &str) -> Value {
        self.run("corridor_report", json!({"actorId": id}))[0].clone()
    }

    fn component(&self, id: &str) -> Value {
        let state = self.run("get_state", json!({}));
        let actors = state["project"]["actors"].as_array().unwrap();
        let actor = actors.iter().find(|a| a["id"] == id).unwrap();
        let components = actor["components"].as_array().unwrap();
        components
            .iter()
            .find(|c| c["component"] == "Corridor")
            .unwrap()["corridor"]
            .clone()
    }

    fn set(&self, id: &str, path: &str, value: Value) {
        self.run(
            "set_property",
            json!({"target": format!("actor:{id}/Corridor"), "path": format!("corridor.{path}"), "value": value}),
        );
    }

    fn shelf(&self) -> Vec<(String, Vec<u8>)> {
        let mut out: Vec<_> = std::fs::read_dir(self.dir.join(".blockloom/cooked/corridors"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|f| {
                (
                    f.file_name().to_string_lossy().into_owned(),
                    std::fs::read(f.path()).unwrap(),
                )
            })
            .collect();
        out.sort();
        out
    }
}

/// The scene file holding a corridor.
fn scene_file(dir: &Path) -> PathBuf {
    let mut left = vec![dir.to_path_buf()];
    while let Some(folder) = left.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                left.push(path);
            } else if std::fs::read_to_string(&path)
                .is_ok_and(|t| t.contains("\"Corridor\"") && t.contains("\"actors\""))
            {
                return path;
            }
        }
    }
    panic!("no scene in {} holds a corridor", dir.display())
}

fn key(report: &Value) -> String {
    report["revision"].as_str().unwrap().to_owned()
}

#[test]
fn a_corridor_is_baked_as_it_is_edited_and_survives_everything_that_happens_to_it() {
    let data = std::env::temp_dir().join(format!("blockloom-corridor-{}", uuid::Uuid::new_v4()));
    let projects = data.join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    unsafe {
        std::env::set_var("BLOCKLOOM_DATA_DIR", &data);
    }
    let e = Editor {
        backend: Backend::start(AppHandle::new(|_| {})),
        dir: projects.join("Roads"),
    };
    e.run(
        "create_project",
        json!({"name": "Roads", "location": projects, "mode": "ThreeD"}),
    );

    // Making one bakes it, solid and all.
    let made = e.run(
        "create_corridor",
        json!({"preset": "Road", "points": [[0, 0, 0], [20, 2, -10], [40, 0, 0]]}),
    );
    let road = made["actor"].as_str().unwrap().to_owned();
    assert_eq!(made["state"], "baked", "{made}");
    let long = made["length"].as_f64().unwrap();
    assert!((44.0..60.0).contains(&long), "{long}");
    let first = key(&made);
    let first_files = e.shelf();
    assert_eq!(first_files.len(), 3, "a picture, a solid and a track");

    // An edit is a new revision, and undo is the old one again.
    let knot = made["knots"][1].clone();
    let moved = e.run(
        "set_knot",
        json!({"actorId": road, "knot": knot, "change": {"at": [20, 2, -16]}}),
    );
    assert_ne!(key(&moved), first);
    assert!(moved["length"].as_f64().unwrap() > long);
    e.run("undo", json!({}));
    assert_eq!(key(&e.report(&road)), first);
    e.run("redo", json!({}));
    assert_eq!(key(&e.report(&road)), key(&moved));
    e.run("undo", json!({}));

    // A knot put in part way changes nothing about the way it goes.
    let more = e.run("insert_knot", json!({"actorId": road, "metres": 12.0}));
    assert_eq!(more["knots"].as_array().unwrap().len(), 4);
    assert!((more["length"].as_f64().unwrap() - long).abs() < 0.02);
    e.run("undo", json!({}));

    // One that can't be built says why and leaves the road in use alone.
    let bad = e.run(
        "set_knot",
        json!({"actorId": road, "knot": knot, "change": {"at": [0, 0, 0]}}),
    );
    assert_eq!(bad["state"], "last good bake", "{bad}");
    assert_eq!(key(&bad), first);
    assert!(
        bad["trouble"]["message"]
            .as_str()
            .is_some_and(|m| m.contains(": "))
    );
    let problems = e.run("problems", json!({}));
    assert!(problems.to_string().contains("orridor"), "{problems}");
    // It outlives a save and a reopen, still waiting to be put right.
    e.run("save_project", json!({}));
    e.run("close_project", json!({}));
    e.run("open_project", json!({"path": e.dir}));
    let back = e.report(&road);
    assert_eq!(
        (&back["state"], key(&back)),
        (&json!("last good bake"), first.clone())
    );
    assert_eq!(
        e.component(&road)["path"]["knots"][1]["at"],
        json!([0.0, 0.0, 0.0])
    );
    let dropped = e.run("discard_corridor_edit", json!({"actorId": road}));
    assert_eq!(
        (&dropped["state"], key(&dropped)),
        (&json!("baked"), first.clone())
    );

    // Nobody writes a receipt by hand.
    let mut forged = e.component(&road);
    forged["path"]["knots"][1]["at"] = json!([20.0, 2.0, -12.0]);
    forged["baked"]["stats"]["length"] = json!(1.0);
    e.backend
        .dispatch(
            "set_property",
            json!({"target": format!("actor:{road}/Corridor"), "path": "corridor", "value": forged}),
        )
        .ok();
    let honest = e.report(&road);
    assert!(honest["length"].as_f64().unwrap() > 40.0, "{honest}");
    e.run("save_project", json!({}));

    // An edit made in the file, by anything at all, is baked on reload.
    let file = scene_file(&e.dir);
    let text = std::fs::read_to_string(&file).unwrap();
    let mut doc: Value = serde_json::from_str(&text).unwrap();
    let lift = |doc: &mut Value| {
        for actor in doc["actors"].as_array_mut().unwrap() {
            for c in actor["components"].as_array_mut().unwrap() {
                if c["component"] == "Corridor" {
                    c["corridor"]["path"]["knots"][2]["at"][1] = json!(3.0);
                }
            }
        }
    };
    lift(&mut doc);
    e.run("close_project", json!({}));
    std::fs::write(&file, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    e.run("open_project", json!({"path": e.dir}));
    let lifted = e.report(&road);
    assert_eq!(lifted["state"], "baked", "{lifted}");
    assert_ne!(key(&lifted), key(&honest));

    // The shelf is a cache: lose it, and the same files come back.
    e.run("save_project", json!({}));
    e.run("close_project", json!({}));
    let before: Vec<_> = e
        .shelf()
        .into_iter()
        .filter(|(name, _)| name.starts_with(&key(&lifted)))
        .collect();
    assert_eq!(before.len(), 3);
    std::fs::remove_dir_all(e.dir.join(".blockloom/cooked/corridors")).unwrap();
    e.run("open_project", json!({"path": e.dir}));
    assert_eq!(e.report(&road)["state"], "baked", "the receipt still holds");
    e.run("bake_corridor", json!({"actorId": road}));
    assert_eq!(key(&e.report(&road)), key(&lifted));
    assert!(e.shelf() == before, "byte for byte");

    // Joining is said, never guessed, and names a corridor.
    let path = e.run(
        "create_corridor",
        json!({"preset": "Path", "points": [[40, 3, 0], [60, 3, 10]]}),
    );
    let path = path["actor"].as_str().unwrap().to_owned();
    assert!(
        e.component(&path)["joins"].is_null(),
        "touching is not joining"
    );
    e.run(
        "join_corridor",
        json!({"actorId": path, "end": "Start", "to": road}),
    );
    let join = e.component(&path)["joins"][0].clone();
    let along = join["at"].as_f64().unwrap();
    assert!(
        (along - lifted["length"].as_f64().unwrap()).abs() < 0.1,
        "{join}"
    );
    let no = e.refuse(
        "join_corridor",
        json!({"actorId": path, "end": "End", "to": "nobody"}),
    );
    assert!(no.contains(": "), "{no}");

    // A cross-section in a file is one source for all that follow it.
    let twin = e.run(
        "create_corridor",
        json!({"preset": "Road", "points": [[0, 0, 60], [30, 0, 60]]}),
    );
    let twin = twin["actor"].as_str().unwrap().to_owned();
    let saved = e.run("save_corridor_profile", json!({"actorId": road}));
    let saved = saved.as_str().unwrap().to_owned();
    assert!(saved.ends_with(".blockprofile"), "{saved}");
    e.run(
        "use_corridor_profile",
        json!({"actorId": twin, "profile": saved}),
    );
    let was = key(&e.report(&twin));
    e.set(&road, "profile.surfaces.0.color", json!("#FF0000"));
    assert_eq!(key(&e.report(&twin)), was, "not until it is applied");
    assert_eq!(
        e.run("apply_corridor_profile", json!({"actorId": road})),
        json!(1)
    );
    assert_ne!(key(&e.report(&twin)), was);
    assert_eq!(
        e.component(&twin)["profile"]["surfaces"][0]["color"],
        "#FF0000"
    );
    e.run("unlink_corridor_profile", json!({"actorId": twin}));
    assert!(e.component(&twin)["follows"].is_null());

    e.run("save_project", json!({}));
    e.run("close_project", json!({}));

    // The sample opens finished.
    e.run(
        "create_project",
        json!({"name": "Valley", "location": projects, "mode": "ThreeD", "sample": "corridor-valley"}),
    );
    let all = e.run("corridor_report", json!({}));
    let all = all.as_array().unwrap();
    assert_eq!(all.len(), 6);
    for one in all {
        assert_eq!(one["state"], "baked", "{one}");
    }
    e.run("close_project", json!({}));
    let _ = std::fs::remove_dir_all(&data);
}

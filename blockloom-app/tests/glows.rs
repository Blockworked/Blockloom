//! Glows end to end through the editor's own commands: added, painted,
//! edited, copied, refused, undone, saved and opened again.

use blockloom_app::{AppHandle, Backend};
use serde_json::{Value, json};

struct Editor {
    backend: Backend,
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

    fn sphere(&self, name: &str) -> String {
        let id = self.run("add_actor", json!({"shape": "Sphere", "name": name}));
        id.as_str().unwrap().to_owned()
    }

    fn state(&self) -> Value {
        self.run("get_state", json!({}))
    }

    /// What glows on an actor, or nothing when it is no luminous body.
    fn glows(&self, id: &str) -> Option<Vec<Value>> {
        let state = self.state();
        let actors = state["project"]["actors"].as_array().unwrap();
        let actor = actors.iter().find(|a| a["id"] == id).expect("it is there");
        let all = actor["components"].as_array().unwrap();
        let body = all.iter().find(|c| c["component"] == "LuminousBody")?;
        Some(body["body"]["events"].as_array().unwrap().clone())
    }
}

#[test]
fn glows_are_made_edited_undone_and_kept() {
    let home = std::env::temp_dir().join(format!("blockloom-glows-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    // SAFETY: this test binary runs one test, before any other thread.
    unsafe {
        std::env::set_var("BLOCKLOOM_DATA_DIR", &home);
    }
    let backend = Backend::start(AppHandle::new(|_| {}));
    let e = Editor { backend };
    let projects = home.join("projects");
    let make = json!({"name": "Sky", "location": projects, "mode": "ThreeD"});
    e.run("create_project", make);
    let world = e.sphere("World");
    let crate_id = e.run("add_actor", json!({"shape": "Cuboid", "name": "Crate"}));

    // Only balls glow, and the first glow makes one a body.
    let why = e.refuse("add_glow", json!({"actorId": crate_id, "kind": "patch"}));
    assert!(why.contains("Sphere"), "{why}");
    assert!(e.glows(&world).is_none());
    let rift = json!({"actorId": world, "kind": "fissure", "at": [-14, 92], "name": "Rift"});
    let rift = e.run("add_glow", rift)["glow"].clone();
    let pool = e.run("add_glow", json!({"actorId": world, "kind": "patch"}))["glow"].clone();
    assert_ne!(rift, pool);
    e.run("undo", json!({}));
    assert_eq!(e.glows(&world).unwrap().len(), 1);
    e.run("undo", json!({}));
    assert!(
        e.glows(&world).is_none(),
        "one undo takes the body back too"
    );
    e.run("redo", json!({}));
    e.run("redo", json!({}));

    // By name or id, one field at a time, and what doesn't fit changes nothing.
    let change = json!({"nits": 60000, "cooling": [[40, 0.6], [90, 0]], "mark": {"stain": 0.5}});
    e.run(
        "edit_glow",
        json!({"actorId": world, "glow": "Rift", "change": change}),
    );
    let made = e.glows(&world).unwrap();
    assert_eq!(made[0]["nits"], 60000.0);
    assert_eq!(
        made[0]["mark"]["kind"], "crack",
        "the rest of the mark is as it was"
    );
    for (bad, said) in [
        (json!({"brightness": 2}), "nits"),
        (json!({"nits": "lots"}), "doesn't fit"),
        (json!({"id": "x"}), "keeps its id"),
        (json!({"mark": {"deep": 1}}), "depth"),
    ] {
        let why = e.refuse(
            "edit_glow",
            json!({"actorId": world, "glow": rift, "change": bad}),
        );
        assert!(why.contains(said), "{why}");
    }
    let none = json!({"actorId": world, "glow": rift, "points": []});
    e.refuse("paint_glow", none);
    assert_eq!(e.glows(&world).unwrap(), made);

    // Strokes, and a copy that is its own.
    let stroke = json!({"actorId": world, "glow": rift, "points": [[0, 80], [5, 95]], "width": 2});
    e.run("paint_glow", stroke);
    let hole =
        json!({"actorId": world, "glow": rift, "points": [[2, 86]], "width": 1, "erase": true});
    e.run("paint_glow", hole);
    let twin = e.run("copy_glow", json!({"actorId": world, "glow": rift}))["glow"].clone();
    e.run(
        "edit_glow",
        json!({"actorId": world, "glow": twin, "change": {"nits": 5}}),
    );
    let made = e.glows(&world).unwrap();
    assert_eq!(made.len(), 3);
    assert_eq!(made[2]["strokes"], made[0]["strokes"]);
    assert_eq!(made[2]["name"], "Rift 2");
    assert_eq!(made[0]["nits"], 60000.0);
    assert_eq!(
        made[0]["strokes"].as_array().unwrap().last().unwrap()["erase"],
        true
    );
    e.run("remove_glow", json!({"actorId": world, "glow": "Rift 2"}));
    for _ in made.len()..8 {
        e.run("add_glow", json!({"actorId": world, "kind": "impact"}));
    }
    e.run("add_glow", json!({"actorId": world, "kind": "impact"}));
    let why = e.refuse("add_glow", json!({"actorId": world, "kind": "impact"}));
    assert!(why.contains("8 glows"), "{why}");

    let made = e.glows(&world).unwrap();
    e.run("save_project", json!({}));
    let dir = e.state()["project_path"].clone();
    e.run("close_project", json!({}));
    e.run("open_project", json!({"path": dir}));
    assert_eq!(e.glows(&world).unwrap(), made);

    drop(e);
    let _ = std::fs::remove_dir_all(&home);
}

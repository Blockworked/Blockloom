//! Machines end to end through the editor's own commands: made from a brief
//! or by hand, checked, refused, repaired, undone, saved and opened again.

use blockloom_app::{AppHandle, Backend};
use serde_json::{Value, json};
use std::path::PathBuf;

struct Editor {
    backend: Backend,
    home: PathBuf,
}

impl Editor {
    fn new() -> Self {
        let home = std::env::temp_dir().join(format!("blockloom-machines-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        // SAFETY: this test binary runs one test, before any other thread.
        unsafe {
            std::env::set_var("BLOCKLOOM_DATA_DIR", &home);
        }
        let projects = home.join("projects");
        let backend = Backend::start(AppHandle::new(|_| {}));
        let editor = Self { backend, home };
        editor.run(
            "create_project",
            json!({"name": "Works", "location": projects, "mode": "ThreeD"}),
        );
        editor
    }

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

    fn actors(&self) -> Vec<Value> {
        let state = self.run("get_state", json!({}));
        state["project"]["actors"].as_array().unwrap().clone()
    }

    fn machine(&self, id: &str) -> Value {
        let actors = self.actors();
        let actor = actors.iter().find(|a| a["id"] == id).expect("it is there");
        let all = actor["components"].as_array().unwrap();
        let found = all.iter().find(|c| c["component"] == "Machine");
        found.expect("it carries one")["machine"].clone()
    }

    fn add(&self, name: &str, size: [f64; 3], at: [f64; 3]) -> String {
        let id = self.run("add_actor", json!({"shape": "Cuboid", "name": name}));
        let id = id.as_str().unwrap().to_owned();
        let look = json!({"shape": "Cuboid", "color": "#667788", "size": size});
        self.run("set_actor_visual", json!({"actorId": id, "visual": look}));
        let place = json!({"position": at, "rotation": [0, 0, 0], "scale": 1.0});
        self.run(
            "set_actor_placement",
            json!({"actorId": id, "placement": place}),
        );
        id
    }

    /// A solid box from one corner to the other.
    fn slab(&self, name: &str, lo: [f64; 3], hi: [f64; 3]) -> String {
        let size = std::array::from_fn(|i| hi[i] - lo[i]);
        let at = std::array::from_fn(|i| (hi[i] + lo[i]) / 2.0);
        let id = self.add(name, size, at);
        self.run(
            "add_collider",
            json!({"actorId": id, "collider": {"geometry": {"kind": "FromLook"}}}),
        );
        id
    }

    fn text(&self) -> String {
        let state = self.run("get_state", json!({}));
        serde_json::to_string(&state["project"]["actors"]).unwrap()
    }
}

#[test]
fn machines_are_made_checked_repaired_and_kept() {
    let e = Editor::new();
    e.slab("Floor", [-10.0, -1.0, -10.0], [10.0, 0.0, 14.0]);
    e.slab("Left wall", [-10.0, 0.0, -0.15], [-1.0, 3.2, 0.15]);
    e.slab("Right wall", [1.0, 0.0, -0.15], [10.0, 3.2, 0.15]);
    e.slab("Lintel", [-1.0, 2.5, -0.15], [1.0, 3.2, 0.15]);
    e.add("Hall", [0.5, 0.02, 0.5], [0.0, 0.01, -5.0]);
    e.add("Yard", [0.5, 0.02, 0.5], [0.0, 0.01, 6.0]);

    // Offers change nothing, and one that is out of date is turned down.
    let before = e.text();
    let brief = json!({"places": ["Hall", "Yard"], "locks": ["lever", "crate"], "offers": 2});
    let found = e.run("offer_machines", json!({"brief": brief}));
    let first = found["offers"][0].clone();
    assert!(first["steps"].as_array().unwrap().len() >= 2, "{first}");
    e.run("show_machine_offer", json!({"offer": first["id"]}));
    assert_eq!(e.text(), before);
    let late = e.add("Newcomer", [0.2, 0.2, 0.2], [8.0, 0.1, 10.0]);
    let why = e.refuse("take_machine_offer", json!({"offer": first["id"]}));
    assert!(why.contains("scene changed"), "{why}");
    e.run("remove_actor", json!({"actorId": late}));
    let before = e.text();
    let found = e.run("offer_machines", json!({"brief": brief}));
    let took = e.run(
        "take_machine_offer",
        json!({"offer": found["offers"][0]["id"]}),
    );
    let root = took["actor"].as_str().unwrap().to_owned();

    // What came of it is ordinary actors: undone and redone in one step.
    let after = e.text();
    assert_ne!(after, before);
    e.run("undo", json!({}));
    assert_eq!(e.text(), before);
    e.run("redo", json!({}));
    assert_eq!(e.text(), after);
    let check = e.run("check_machine", json!({"actorId": root}));
    assert_eq!(check["ok"], true, "{check}");
    assert_eq!(check["through"], "yes", "{check}");
    assert_eq!(check["neverStuck"], "yes", "{check}");
    assert!(check["seconds"].as_f64().unwrap() > 1.0);

    // Broken by hand, it is found out, and put right again.
    let machine = e.machine(&root);
    let wire = machine["wires"][0].clone();
    e.run(
        "unwire_machine",
        json!({"actorId": root, "wire": wire["id"]}),
    );
    let check = e.run("check_machine", json!({"actorId": root}));
    assert_eq!(
        (&check["ok"], &check["through"]),
        (&json!(false), &json!("no"))
    );
    let found = e.run("repair_machine", json!({"actorId": root}));
    assert!(!found["repairs"].as_array().unwrap().is_empty(), "{found}");
    e.run("use_machine_repair", json!({"actorId": root, "repair": 0}));
    let check = e.run("check_machine", json!({"actorId": root}));
    assert_eq!(check["through"], "yes", "{check}");
    let why = e.refuse("use_machine_repair", json!({"actorId": root, "repair": 0}));
    assert!(why.contains("gone"), "{why}");

    // An edit made from an older look is refused and changes nothing.
    let mut old = e.machine(&root);
    let revision = old["revision"].as_u64().unwrap();
    old["parts"][0]["label"] = json!("Old handle");
    let same = e.text();
    let why = e.refuse(
        "edit_machine",
        json!({"actorId": root, "machine": old, "revision": revision - 1}),
    );
    assert!(why.contains("changed meanwhile"), "{why}");
    assert_eq!(e.text(), same);
    let done = e.run(
        "edit_machine",
        json!({"actorId": root, "machine": old, "revision": revision}),
    );
    assert_eq!(done["revision"], revision + 1);
    assert_eq!(e.machine(&root)["parts"][0]["label"], "Old handle");

    // By hand, out of a kit, out of an actor that is there and out of nothing.
    let made = e.run(
        "create_machine",
        json!({"name": "By hand", "at": [4, 0, 8]}),
    );
    let hand = made["actor"].as_str().unwrap().to_owned();
    let part = |args: Value| -> String {
        let mut all = json!({"actorId": hand});
        for (key, value) in args.as_object().unwrap() {
            all[key] = value.clone();
        }
        let made = e.run("add_machine_part", all);
        made["part"].as_str().unwrap_or_default().to_owned()
    };
    let lever = part(json!({"kit": "lever", "at": [4, 0, 8]}));
    let gate = part(json!({"kit": {"kit": "gate", "run": -1.5, "wide": 1.4}, "at": [6, 0, 11]}));
    let not = part(json!({"does": {"kind": "logic", "op": "not"}, "name": "Other way round"}));
    let own = e.slab("Own switch", [2.0, 0.0, 8.0], [2.4, 1.0, 8.4]);
    let own = part(json!({"actor": own}));
    let kind = |id: &str| {
        let machine = e.machine(&hand);
        let parts = machine["parts"].as_array().unwrap().clone();
        parts.iter().find(|p| p["id"] == id).unwrap()["does"]["kind"].clone()
    };
    assert_eq!(kind(&gate), "mover");
    assert_eq!(kind(&own), "control");
    let wire = |from: &str, to: &str| json!({"actorId": hand, "from": from, "to": to});
    let text = e.text();
    for (from, to, says) in [
        (
            format!("{lever}.on"),
            format!("{gate}.follow"),
            "two of a kind",
        ),
        (format!("{lever}.off"), format!("{gate}.drive"), "no output"),
        (format!("{lever}.on"), "door.drive".into(), "no part"),
    ] {
        let why = e.refuse("wire_machine", wire(&from, &to));
        assert!(why.contains(says), "{why}");
    }
    assert_eq!(e.text(), text, "a wire that was refused left something");
    e.run(
        "wire_machine",
        wire(&format!("{lever}.on"), &format!("{not}.in")),
    );
    e.run(
        "wire_machine",
        wire(&format!("{not}.out"), &format!("{gate}.drive")),
    );
    let why = e.refuse(
        "wire_machine",
        wire(&format!("{not}.out"), &format!("{not}.in")),
    );
    assert!(why.contains("in a circle"), "{why}");
    // One wire goes in there, so the new one takes the old one's place.
    e.run(
        "wire_machine",
        wire(&format!("{own}.on"), &format!("{gate}.drive")),
    );
    let wires = e.machine(&hand)["wires"].as_array().unwrap().clone();
    assert_eq!(wires.len(), 2, "{wires:?}");
    let check = e.run("check_machine", json!({"actorId": hand}));
    assert_eq!(
        (&check["ok"], &check["through"]),
        (&json!(true), &json!("unknown")),
        "{check}"
    );
    e.run(
        "remove_machine_part",
        json!({"actorId": hand, "part": gate, "andActor": true}),
    );
    assert_eq!(e.machine(&hand)["wires"].as_array().unwrap().len(), 1);

    // It is all there again after a save and a reopen.
    let text = e.text();
    let library = e.run("get_state", json!({}));
    let dir = library["project_dir"]
        .as_str()
        .or(library["projectDir"].as_str());
    let dir = dir.map(str::to_owned).unwrap_or_else(|| {
        let mut found = std::fs::read_dir(e.home.join("projects")).unwrap();
        found.next().unwrap().unwrap().path().display().to_string()
    });
    e.run("close_project", json!({}));
    e.run("open_project", json!({"path": dir}));
    assert_eq!(e.text(), text);
    let check = e.run("check_machine", json!({"actorId": root}));
    assert_eq!(check["through"], "yes", "{check}");
    let _ = std::fs::remove_dir_all(&e.home);
}

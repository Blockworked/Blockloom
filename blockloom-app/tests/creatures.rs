//! Creatures end to end through the editor's own commands: a family made,
//! checked and edited, variants looked at, changed, turned down and taken,
//! a body put in the scene, undone, saved and opened again.

use blockloom_app::{AppHandle, Backend};
use serde_json::{Value, json};
use std::path::PathBuf;

struct Editor {
    backend: Backend,
    home: PathBuf,
}

impl Editor {
    fn new() -> Self {
        let home = std::env::temp_dir().join(format!("blockloom-creatures-{}", std::process::id()));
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
            json!({"name": "Zoo", "location": projects, "mode": "ThreeD"}),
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

    fn project(&self) -> Value {
        self.run("get_state", json!({}))["project"].clone()
    }

    fn families(&self) -> Vec<Value> {
        let families = self.project()["living"]["creatures"]["families"].clone();
        families.as_array().cloned().unwrap_or_default()
    }

    fn offers(&self, wish: Value) -> Vec<Value> {
        let found = self.run("propose_creatures", json!({"id": "moss", "wish": wish}));
        found["offers"].as_array().unwrap().clone()
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn gene(family: &Value, id: &str) -> i64 {
    let genes = family["recipe"]["genes"].as_array().unwrap();
    let found = genes.iter().find(|g| g["id"] == id);
    found.unwrap()["value"].as_i64().unwrap()
}

#[test]
fn a_family_is_made_varied_and_kept() {
    let editor = Editor::new();
    let before = editor.project();
    assert!(before["living"]["creatures"].is_null());
    let made = editor.run(
        "create_creature_family",
        json!({"starter": "crawler", "name": "Moss"}),
    );
    assert_eq!(made["family"], "moss");
    let living = editor.project()["living"].clone();
    assert_eq!(living["enabled"], true);
    assert_eq!(living["regions"].as_array().unwrap().len(), 1);
    assert!(
        editor
            .refuse("create_creature_family", json!({"starter": "whale"}))
            .contains("Crawler")
    );

    // One undo step, and back.
    editor.run("undo", json!({}));
    assert_eq!(editor.project()["living"], before["living"]);
    editor.run("redo", json!({}));
    assert_eq!(editor.project()["living"], living);

    let check = editor.run("check_creature_family", json!({"id": "moss"}));
    assert_eq!(check["ok"], true, "{check}");
    let parts = check["parts"].as_array().unwrap().len();
    assert!(parts > 10 && check["outlines"].as_array().unwrap().len() == parts);
    let unknown = check["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["is"] == "unknown");
    assert!(unknown, "nobody tried it yet: {check}");

    // An edit made from an older look is turned down.
    let mut family = editor.families()[0].clone();
    family["recipe"]["genes"][2]["locked"] = json!(true);
    let edit = |family: &Value, was: &Value| json!({"id": "moss", "family": family, "was": was});
    let done = editor.run("edit_creature_family", edit(&family, &check["mark"]));
    let why = editor.refuse("edit_creature_family", edit(&family, &check["mark"]));
    assert!(why.contains("changed meanwhile"), "{why}");
    let mut broken = family.clone();
    broken["recipe"]["root"] = json!("wing");
    let why = editor.refuse("edit_creature_family", edit(&broken, &done["mark"]));
    assert!(why.contains("first part"), "{why}");
    assert_eq!(editor.families()[0], family);

    // Variants change nothing until one is taken.
    let wish = json!({"count": 4, "bounds": [{"measure": "feet", "least": 8}]});
    let offers = editor.offers(wish.clone());
    assert_eq!(offers.len(), 4);
    assert_eq!(editor.families()[0], family);
    for offer in &offers {
        assert!(offer["measures"]["feet"].as_i64().unwrap() >= 8, "{offer}");
        assert_eq!(offer["genes"]["width"], 360, "it is locked");
    }
    let none = editor.run(
        "propose_creatures",
        json!({"id": "moss", "wish": {"bounds": [{"measure": "eyes", "least": 5}]}}),
    );
    assert_eq!(none["offers"], json!([]));
    assert!(none["failed"]["eyes"].as_u64().unwrap() > 10);

    // One that is turned down isn't offered again.
    let offers = editor.offers(wish.clone());
    let gone = offers[0]["id"].clone();
    editor.run("reject_creature_variant", json!({"variant": gone}));
    let again = editor.offers(wish);
    assert!(again.iter().all(|o| o["genes"] != offers[0]["genes"]));
    let why = editor.refuse("adopt_creature_variant", json!({"variant": gone}));
    assert!(why.contains("gone"), "{why}");

    // Changed by hand, inside what the family allows.
    let one = &again[0]["id"];
    let change = |genes: Value| json!({"variant": one, "genes": genes});
    let why = editor.refuse("edit_creature_variant", change(json!({"width": 400})));
    assert!(why.contains("locked"), "{why}");
    let why = editor.refuse("edit_creature_variant", change(json!({"segments": 40})));
    assert!(why.contains("1 to 5"), "{why}");
    let edited = editor.run("edit_creature_variant", change(json!({"segments": 4})));
    assert_eq!(
        (&edited["edited"], &edited["genes"]["segments"]),
        (&json!(true), &json!(4))
    );

    // In the scene as ordinary actors, held to each other.
    let count = editor.project()["actors"].as_array().unwrap().len();
    let placed = editor.run(
        "place_creature",
        json!({"variant": edited["id"], "name": "Statue", "at": [4, 0, 1]}),
    );
    let actors = editor.project()["actors"].as_array().unwrap().clone();
    let parts = edited["parts"].as_array().unwrap().len();
    assert_eq!(placed["actors"].as_array().unwrap().len(), parts);
    assert_eq!(actors.len(), count + parts);
    let ids: Vec<&str> = actors.iter().map(|a| a["id"].as_str().unwrap()).collect();
    for actor in &actors[count + 1..] {
        let all = actor["components"].as_array().unwrap();
        let joint = all
            .iter()
            .find(|c| c["component"] == "Constraint")
            .expect("it is held");
        assert!(ids.contains(&joint["constraint"]["target"].as_str().unwrap()));
    }
    editor.run("undo", json!({}));
    assert_eq!(editor.project()["actors"].as_array().unwrap().len(), count);

    // As a family of its own, with rules of its own.
    let kin = editor.run(
        "adopt_creature_variant",
        json!({"variant": edited["id"], "name": "Long moss"}),
    );
    assert_eq!(kin["family"], "long_moss");
    let families = editor.families();
    assert_eq!(
        (
            gene(&families[0], "segments"),
            gene(&families[1], "segments")
        ),
        (2, 4)
    );
    let rules = editor.project()["living"]["rules"]
        .as_array()
        .unwrap()
        .clone();
    let of = |id: &str| rules.iter().filter(|r| r["each"] == id).count();
    assert_eq!(of("moss"), of("long_moss"));

    // Into its own family, and not once that has changed.
    let offers = editor.offers(json!({"how": "nudge", "seed": 3}));
    editor.run(
        "adopt_creature_variant",
        json!({"variant": offers[0]["id"]}),
    );
    assert_ne!(editor.families()[0], families[0]);
    let why = editor.refuse(
        "adopt_creature_variant",
        json!({"variant": offers[1]["id"]}),
    );
    assert!(why.contains("changed since"), "{why}");

    // Closed and opened again it is all there.
    let was = editor.project()["living"].clone();
    let mut found = std::fs::read_dir(editor.home.join("projects")).unwrap();
    let path = found.next().unwrap().unwrap().path();
    editor.run("close_project", json!({}));
    editor.run("open_project", json!({"path": path}));
    assert_eq!(editor.project()["living"], was);
    editor.run("remove_creature_family", json!({"id": "long_moss"}));
    editor.run("remove_creature_family", json!({"id": "moss"}));
    let living = editor.project()["living"].clone();
    assert!(living["creatures"].is_null());
    let left = living["rules"].as_array().unwrap();
    assert!(
        left.iter()
            .all(|r| r["each"].as_str().is_none_or(str::is_empty)),
        "{left:?}"
    );
    a_family_names_its_kit_and_is_told_what_stays_plain(&editor);
    a_repaint_and_a_variant_leave_each_other_alone(&editor);
}

/// This edition is nowhere, so everything of it is plain.
fn a_family_names_its_kit_and_is_told_what_stays_plain(editor: &Editor) {
    editor.run("create_creature_family", json!({"name": "Fen"}));
    let bare = editor.run("check_creature_family", json!({"id": "fen"}));
    let fen = || {
        let mut all = editor.families().into_iter();
        all.find(|f| f["id"] == "fen").unwrap()
    };
    let first = fen();
    let foot = first["recipe"]["parts"].as_array().unwrap();
    let foot = foot.iter().position(|p| p["id"] == "foot").unwrap();
    let edit = |family: &Value| json!({"id": "fen", "family": family});
    let mut family = first.clone();
    family["recipe"]["parts"][foot]["wears"] = json!({"slot": "part/1", "function": "Support"});
    let why = editor.refuse("edit_creature_family", edit(&family));
    assert!(why.contains("the family has none"), "{why}");
    family["recipe"]["kit"] =
        json!({"family": "marsh", "profile": "Planar", "digest": "a".repeat(64)});
    let why = editor.refuse("edit_creature_family", edit(&family));
    assert!(why.contains("Smooth or Cubic"), "{why}");
    family["recipe"]["kit"]["profile"] = json!("Smooth");
    editor.run("edit_creature_family", edit(&family));
    assert_eq!(fen(), family, "it is saved as written");

    let check = editor.run("check_creature_family", json!({"id": "fen"}));
    assert_eq!(check["ok"], true, "{check}");
    assert_ne!(check["digest"], bare["digest"]);
    assert_eq!(check["parts"], bare["parts"], "the body is the same");
    let told = |list: &Value| -> Vec<String> {
        let list = list.as_array().unwrap().iter().map(|w| w.to_string());
        list.filter(|w| w.contains("restore")).collect()
    };
    assert_eq!(told(&check["warnings"]).len(), 1, "{check}");
    assert_eq!(told(&bare["warnings"]), Vec::<String>::new());
    let problems = editor.run("problems", json!({}));
    assert_eq!(told(&problems).len(), 1, "{problems}");
    let placed = editor.run("place_creature", json!({"id": "fen"}));
    assert_eq!(told(&placed["warnings"]).len(), 1, "{placed}");

    // Taken off again it is the recipe it was.
    editor.run("edit_creature_family", edit(&first));
    let check = editor.run("check_creature_family", json!({"id": "fen"}));
    assert_eq!(check["digest"], bare["digest"]);
}

/// Creature surfaces and the Creatures panel work on one project at once.
fn a_repaint_and_a_variant_leave_each_other_alone(editor: &Editor) {
    use blockloom_core::creature_kit::{
        Function,
        surface::{Book, SheetSlot},
    };
    editor.run("close_project", json!({}));
    let start =
        json!({"name": "Marsh", "function": "Support", "profile": "Smooth", "diameter": 140});
    let status = |args: Value| {
        let opened = editor.run("creature_kit_status", args);
        let book: Book = serde_json::from_value(opened["family"].clone()).unwrap();
        (opened["review"].clone(), book)
    };
    let check = |review: &Value, book: &Book| {
        let ask = json!({"review": review, "family": book});
        editor.run("creature_kit_preview", ask)["token"].clone()
    };
    let save = |review: &Value, book: &Book| {
        let args = json!({"review": review, "family": book, "token": check(review, book)});
        let copy = editor.run("creature_kit_apply", args);
        PathBuf::from(copy["path"].as_str().unwrap())
    };
    let open = |dir: &PathBuf| {
        editor.run("close_project", json!({}));
        editor.run("open_project", json!({"path": dir}));
    };
    let (review, mut book) = status(json!({"expectedProject": "", "template": start}));
    book.parts.get_mut("part/1").unwrap().right = true;
    let slot = SheetSlot {
        name: "Leg".into(),
        function: Function::Limb,
    };
    let leg = book.add_slot(slot, [90, 260, 90]).unwrap();
    let dir = save(&review, &book);
    open(&dir);

    // A family of that project wears it, and nothing is plain.
    editor.run("create_creature_family", json!({"name": "Moss"}));
    let kit = |dir: &PathBuf| -> Value {
        serde_json::from_slice(&std::fs::read(dir.join("looks.json")).unwrap()).unwrap()
    };
    let mut family = editor.families()[0].clone();
    family["recipe"]["kit"] = kit(&dir);
    for part in family["recipe"]["parts"].as_array_mut().unwrap() {
        if part["id"] == "leg" {
            part["wears"] = json!({"slot": leg, "function": "Limb"});
        } else if part["id"] == "foot" {
            part["wears"] = json!({"slot": "part/1", "function": "Support"});
        }
    }
    editor.run(
        "edit_creature_family",
        json!({"id": "moss", "family": family}),
    );
    let plain = || {
        let all = editor.run("problems", json!({}));
        let all = all.as_array().unwrap().iter().map(Value::to_string);
        all.filter(|p| p.contains("plain shape"))
            .collect::<Vec<_>>()
    };
    // Its legs may grow to sizes that nobody made, until that is locked.
    assert!(
        plain().iter().all(|p| p.contains("Wrong size")),
        "{:?}",
        plain()
    );
    assert!(!plain().is_empty());
    let genes = family["recipe"]["genes"].as_array_mut().unwrap();
    genes.iter_mut().find(|g| g["id"] == "leg_length").unwrap()["locked"] = json!(true);
    editor.run(
        "edit_creature_family",
        json!({"id": "moss", "family": family}),
    );
    assert_eq!(plain(), Vec::<String>::new());

    // The panel tells of a file that is gone, and stops when it is back.
    let digest = kit(&dir)["digest"].as_str().unwrap().to_string();
    let index = dir.join(format!("assets/creatures/editions/{digest}.json"));
    let bytes = std::fs::read(&index).unwrap();
    std::fs::remove_file(&index).unwrap();
    assert!(plain().iter().all(|p| p.contains("restore")) && !plain().is_empty());
    std::fs::write(&index, bytes).unwrap();
    assert_eq!(plain(), Vec::<String>::new());

    // A variant is open in one panel and a repaint in the other.
    let variant = editor.offers(json!({"count": 1}))[0].clone();
    let edited = editor.run(
        "edit_creature_variant",
        json!({"variant": variant["id"], "genes": {"segments": 4}}),
    );
    let was = editor.project();
    let (review, mut paint) = status(json!({"expectedProject": dir}));
    paint.parts.get_mut(&leg).unwrap().materials[0].base = [190, 60, 40];
    let token = check(&review, &paint);
    assert_eq!(editor.project(), was, "a check changes nothing");
    let offers = || editor.run("check_creature_family", json!({"id": "moss"}))["offers"].clone();
    assert!(offers().as_array().unwrap().contains(&edited["id"]));

    // The variant is taken. What was checked before that can't be published any more.
    editor.run(
        "adopt_creature_variant",
        json!({"variant": edited["id"], "name": "Long moss"}),
    );
    assert_eq!(gene(&editor.families()[1], "segments"), 4);
    let late = json!({"review": review, "family": paint, "token": token});
    editor.refuse("creature_kit_apply", late);
    assert_eq!(kit(&dir)["digest"], digest.as_str());
    editor.run("undo", json!({}));
    assert_eq!(
        editor.project()["living"],
        was["living"],
        "one step, and only its own"
    );
    editor.run("redo", json!({}));

    // The painter still has the draft. Looked at again it goes out as a copy, with the
    // variant that was taken and the look everybody wears.
    let taken = editor.project()["living"].clone();
    let next = editor.offers(json!({"count": 1}))[0]["id"].clone();
    let (review, _) = status(json!({"expectedProject": dir}));
    let copy = save(&review, &paint);
    assert_eq!(editor.project()["living"], taken);
    assert!(
        offers().as_array().unwrap().contains(&next),
        "it is still open"
    );
    assert_eq!(
        kit(&dir)["digest"],
        digest.as_str(),
        "the first project is as it was"
    );
    // Studio is in the copy now, and the variant can still be taken there.
    assert_eq!(
        editor.run("get_state", json!({}))["project_path"],
        json!(copy)
    );
    editor.run(
        "adopt_creature_variant",
        json!({"variant": next, "name": "Later moss"}),
    );
    assert_eq!(editor.families().len(), 3);
    editor.run("undo", json!({}));
    open(&copy);
    assert_eq!(editor.project()["living"], taken);
    assert_ne!(kit(&copy)["digest"], digest.as_str());
    assert_eq!(plain(), Vec::<String>::new(), "the older look came along");

    // The other way around: a variant outlives a check of the kit, and goes by the recipe
    // it was made from.
    let variant = editor.offers(json!({"count": 1}))[0]["id"].clone();
    let (review, paint) = status(json!({"expectedProject": copy}));
    check(&review, &paint);
    editor.run("creature_kit_cancel", json!({"review": review}));
    let mut family = editor.families()[0].clone();
    family["recipe"]["kit"] = kit(&copy);
    editor.run(
        "edit_creature_family",
        json!({"id": "moss", "family": family}),
    );
    assert_eq!(plain(), Vec::<String>::new());
    let why = editor.refuse("adopt_creature_variant", json!({"variant": variant}));
    assert!(why.contains("changed since"), "{why}");
}

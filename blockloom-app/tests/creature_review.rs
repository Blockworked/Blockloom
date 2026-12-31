//! End-to-end transactions through the same backend commands used in Studio.
use blockloom_app::{AppHandle, Backend};
use blockloom_core::{
    creature_kit::family::{Action, Family, Role, Socket},
    project,
};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn run(b: &Backend, cmd: &str, v: Value) -> Value {
    b.dispatch(cmd, v).unwrap_or_else(|e| panic!("{cmd} {e}"))
}

#[test]
fn accepted_graph_reopens_and_only_a_current_review_can_publish() {
    let data = tempfile::tempdir().unwrap();
    // Only test in this process. Set before any threads.
    unsafe {
        std::env::set_var("BLOCKLOOM_DATA_DIR", data.path());
    }
    let new_backend = || Backend::start(AppHandle::new(|_| {}));
    let b = new_backend();
    let fresh = run(&b, "creature_kit_status", json!({"expectedProject":""}));
    let mut f: Family = serde_json::from_value(fresh["family"].clone()).unwrap();
    assert!(f.parts.is_empty());
    f.name = "Fern".into();
    f.action = Action::Store;
    let preview = |b: &Backend, r: &Value, f: &Family| {
        b.dispatch(
            "creature_kit_preview",
            json!({"review":r["review"],"family":f}),
        )
    };
    let apply = |b: &Backend, r: &Value, p: &Value, f: &Family| {
        b.dispatch(
            "creature_kit_apply",
            json!({"review":r["review"],"token":p["token"],"family":f}),
        )
    };
    let a = f.add(None, Role::Anchor, Socket::Top).unwrap();
    let body = f.add(Some(a), Role::Plate, Socket::Top).unwrap();
    assert!(preview(&b, &fresh, &f).unwrap_err().contains("eye"));
    f.parts[0].lock_mark = true;
    f.add(Some(body), Role::Eye, Socket::Front).unwrap();
    f.add(Some(body), Role::Grip, Socket::Top).unwrap();
    let p = preview(&b, &fresh, &f).unwrap();
    let mut changed = f.clone();
    changed.parts[0].lock_mark = false;
    assert!(apply(&b, &fresh, &p, &changed).is_err());
    assert!(apply(&b, &fresh, &p, &f).is_err());
    let p = preview(&b, &fresh, &f).unwrap();
    let dest = Path::new(p["path"].as_str().unwrap());
    fs::create_dir_all(dest).unwrap();
    fs::write(dest.join("mine"), "unrelated").unwrap();
    assert!(apply(&b, &fresh, &p, &f).is_err());
    assert_eq!(fs::read(dest.join("mine")).unwrap(), b"unrelated");
    let fresh = run(&b, "creature_kit_status", json!({}));
    f.key = fresh["family"]["key"].as_str().unwrap().into();
    let p = preview(&b, &fresh, &f).unwrap();
    let published = apply(&b, &fresh, &p, &f).unwrap();
    let dir = Path::new(published["path"].as_str().unwrap());
    assert_eq!(dir, project::default_projects_dir().join("Fern 2"));
    assert!(apply(&b, &fresh, &p, &f).is_err());
    run(&b, "close_project", json!({}));
    drop(b);
    // A published sample can arrive without local editor state.
    let counter = blockloom_core::sync::revision_path(dir);
    fs::remove_file(&counter).unwrap();
    let b = new_backend();
    run(&b, "open_project", json!({"path":dir}));
    let status = || run(&b, "creature_kit_status", json!({"expectedProject":dir}));
    let reload = status();
    assert_eq!(reload["family"], json!(f));
    assert!(!counter.exists());
    let guard = preview(&b, &reload, &f).unwrap();
    fs::write(&counter, b"not a readable revision").unwrap();
    assert!(
        apply(&b, &reload, &guard, &f)
            .unwrap_err()
            .contains("revision")
    );
    assert!(b.dispatch("creature_kit_status", json!({})).is_err());
    fs::remove_file(&counter).unwrap();
    let reload = status();
    let original = project::read_project_dir(dir).unwrap();
    let recipe = dir.join("recipe.json");
    let bytes = fs::read(&recipe).unwrap();
    let p = preview(&b, &reload, &f).unwrap();
    fs::write(&recipe, serde_json::to_vec(&changed).unwrap()).unwrap();
    assert!(apply(&b, &reload, &p, &f).is_err());
    assert!(!Path::new(p["path"].as_str().unwrap()).exists());
    fs::write(&recipe, &bytes).unwrap();
    let r = status();
    let p = preview(&b, &r, &f).unwrap();
    let scene = dir.join(original.active_scene().asset_path());
    let file = fs::read(&scene).unwrap();
    let mut modified = original.clone();
    modified.world.camera.zoom = 2.;
    project::save_scene_file(dir, modified.active_scene()).unwrap();
    assert!(apply(&b, &r, &p, &f).is_err());
    fs::write(&scene, file).unwrap();
    let r = status();
    let p = preview(&b, &r, &f).unwrap();
    run(&b, "creature_kit_cancel", json!({"review":r["review"]}));
    assert!(apply(&b, &r, &p, &f).is_err());
    let r = status();
    f.action = Action::Lift;
    let p = preview(&b, &r, &f).unwrap();
    let published = apply(&b, &r, &p, &f).unwrap();
    let copy = project::read_project_dir(Path::new(published["path"].as_str().unwrap())).unwrap();
    assert_ne!(copy.id, original.id);
    assert!(!counter.exists());
    assert_eq!(
        blockloom_core::sync::read_revision(Path::new(published["path"].as_str().unwrap())),
        1
    );
    assert!(project::read_project_dir(dir).unwrap().scenes == original.scenes);
    assert_eq!(fs::read(&recipe).unwrap(), bytes);
    check_surface(&b, Path::new(published["path"].as_str().unwrap()));
    run(&b, "close_project", json!({}));
    run(
        &b,
        "create_project",
        json!({"name":"No recipe","mode":"TwoD"}),
    );
    assert!(b.dispatch("creature_kit_status", json!({})).is_err());
    run(&b, "close_project", json!({}));
    let plain = project::default_projects_dir().join("No recipe");
    assert!(project::read_project_dir(&plain).is_ok());
    assert!(!plain.join("recipe.json").exists());
    single_parts(&b);
    part_sheet(&b);
}
fn check_surface(b: &Backend, dir: &Path) {
    let old = project::read_project_dir(dir).unwrap();
    let note = dir.join("assets/notes.txt");
    fs::write(&note, b"authored").unwrap();
    let status = || run(b, "creature_kit_status", json!({"surfaces":true}));
    let r = status();
    let mut art = r["family"].clone();
    assert_eq!(
        art["family"],
        json!(
            serde_json::from_slice::<Family>(&fs::read(dir.join("recipe.json")).unwrap())
                .unwrap()
                .key
        )
    );
    let hint = r["hints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["role"] == "part/2")
        .unwrap();
    art["parts"]["part/2"] = hint["face"].clone();
    let preview = |r: &Value, a: &Value| {
        b.dispatch(
            "creature_kit_preview",
            json!({"review":r["review"],"family":a}),
        )
    };
    let apply = |r: &Value, p: &Value, a: &Value| {
        b.dispatch(
            "creature_kit_apply",
            json!({"review":r["review"],"token":p["token"],"family":a}),
        )
    };
    let mut bad = art.clone();
    bad["parts"]["part/2"]["span"] = json!(110);
    assert!(preview(&r, &bad).unwrap_err().contains("bearing"));
    let p = preview(&r, &art).unwrap();
    assert!(p["cost"]["texture_bytes"].as_u64().unwrap() > 0);
    fs::write(&note, b"edit").unwrap();
    assert!(apply(&r, &p, &art).is_err());
    fs::write(&note, b"authored").unwrap();
    let r = status();
    let p = preview(&r, &art).unwrap();
    let published = apply(&r, &p, &art).unwrap();
    let copy = Path::new(published["path"].as_str().unwrap());
    let new = project::read_project_dir(copy).unwrap();
    assert_ne!(new.id, old.id);
    assert_eq!(new.actors.len(), old.actors.len());
    assert_eq!(
        fs::read(copy.join("assets/notes.txt")).unwrap(),
        b"authored"
    );
    let actor = old.actors.iter().find(|a| a.name == "Plate 2").unwrap();
    assert!(matches!(
        actor.visual(),
        Some(blockloom_core::scene::Visual::Rect { .. })
    ));
    assert!(matches!(
        new.actor(&actor.id).unwrap().visual(),
        Some(blockloom_core::scene::Visual::Image { .. })
    ));
    run(b, "close_project", json!({}));
    run(b, "open_project", json!({"path":copy}));
    let r = status();
    assert_eq!(r["family"], art);
    let p = preview(&r, &art).unwrap();
    let asset = copy
        .join("assets/creatures")
        .read_dir()
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|file| file.extension().is_some_and(|e| e == "png"))
        .unwrap();
    fs::write(&asset, b"manual change").unwrap();
    assert!(apply(&r, &p, &art).is_err());
    assert!(b.dispatch("creature_kit_status", json!({})).is_err());
    assert_eq!(fs::read(&asset).unwrap(), b"manual change");
}

fn single_parts(b: &Backend) {
    use blockloom_core::creature_kit::{Rig, appearance::Edition, surface::Book};
    for profile in ["Smooth", "Cubic", "Planar"] {
        let start = json!({"name":format!("Seed {profile}"),"function":"Support","profile":profile,"diameter":140});
        let r = run(
            b,
            "creature_kit_status",
            json!({"expectedProject":"","template":start}),
        );
        let review = &r["review"];
        assert_eq!(r["surfaces"], true);
        let mut art = r["family"].clone();
        let mut wrong = art.clone();
        wrong["family"] = json!("another");
        assert!(
            b.dispatch(
                "creature_kit_preview",
                json!({"review":review,"family":wrong})
            )
            .is_err()
        );
        let step = if profile == "Planar" { 30 } else { 3 };
        art["parts"]["part/1"]["stencil"] = json!({"points":[[-step,0],[0,step],[step,0],[0,-step]],"ink":[255,233,184],"locked":true});
        let checked = run(
            b,
            "creature_kit_preview",
            json!({"review":review,"family":art}),
        );
        let copy = run(
            b,
            "creature_kit_apply",
            json!({"review":review,"family":art,"token":checked["token"]}),
        );
        let dir = Path::new(copy["path"].as_str().unwrap());
        let index = Edition::current(dir).unwrap();
        let record: Rig = serde_json::from_slice(&fs::read(dir.join("rig.json")).unwrap()).unwrap();
        assert_eq!(checked["cost"]["kit"], json!(index.key()));
        let key = record.reference("part/1").unwrap();
        assert_eq!(checked["cost"]["parts"]["part/1"], json!(key));
        let accepted = project::read_project_dir(dir).unwrap();
        assert_eq!(
            accepted
                .actor(&key.resolve(&record).unwrap().actor)
                .unwrap()
                .visual()
                .unwrap(),
            index.visual(&key).unwrap()
        );
        run(b, "close_project", json!({}));
        run(b, "open_project", json!({"path":dir}));
        let reopened = run(b, "creature_kit_status", json!({"expectedProject":dir}));
        let actual: Book = serde_json::from_value(art).unwrap();
        assert_eq!(reopened["family"], json!(actual));
        assert!(actual.parts["part/1"].stencil.as_ref().unwrap().locked);
        assert!(
            b.dispatch("creature_kit_status", json!({"template":start}))
                .is_err()
        );
        run(b, "close_project", json!({}));
    }
}

/// Several parts in one look, through a save, a copy and a removed part.
fn part_sheet(b: &Backend) {
    use blockloom_core::creature_kit::{
        Function, Rig,
        appearance::{Closet, Edition, Fit},
        surface::{Book, SheetSlot},
    };
    let start = json!({"name":"Mossback","function":"Body","profile":"Smooth","diameter":300});
    let opened = |args: Value| {
        let r = run(b, "creature_kit_status", args);
        let book: Book = serde_json::from_value(r["family"].clone()).unwrap();
        (r["review"].clone(), book)
    };
    let preview = |review: &Value, book: &Book| {
        b.dispatch(
            "creature_kit_preview",
            json!({"review":review,"family":book}),
        )
    };
    let save = |review: &Value, book: &Book| {
        let checked = preview(review, book).unwrap();
        let args = json!({"review":review,"family":book,"token":checked["token"]});
        let copy = run(b, "creature_kit_apply", args);
        let dir = Path::new(copy["path"].as_str().unwrap()).to_owned();
        run(b, "close_project", json!({}));
        run(b, "open_project", json!({"path":dir}));
        (checked, dir)
    };
    let (review, mut book) = opened(json!({"expectedProject":"","template":start}));
    let slot = |name: &str, function| SheetSlot {
        name: name.into(),
        function,
    };
    let leg = book
        .add_slot(slot("Leg", Function::Limb), [90, 180, 90])
        .unwrap();
    let foot = book
        .add_slot(slot("Foot", Function::Support), [140; 3])
        .unwrap();
    let (checked, first) = save(&review, &book);
    assert_eq!(checked["cost"]["sizes"][&leg], json!([90, 180, 90]));
    assert_eq!(checked["cost"]["parts"].as_object().unwrap().len(), 3);
    let pinned = Edition::current(&first).unwrap().key().clone();
    let legs = |reflected| Fit {
        slot: &leg,
        function: Function::Limb,
        role: "limb",
        reflected,
        size_mm: [90, 180, 90],
    };
    let look = Closet::new(&first).fit(&pinned, &legs(true)).unwrap();

    // A copy adds a part, repaints one and drops one. The older look comes along untouched.
    let (review, mut next) = opened(json!({"expectedProject":first}));
    assert_eq!(next, book);
    let mut wrong = next.clone();
    wrong
        .sheet
        .as_mut()
        .unwrap()
        .get_mut(&leg)
        .unwrap()
        .function = Function::Wing;
    assert!(preview(&review, &wrong).unwrap_err().contains("function"));
    let eye = next.add_slot(slot("Eye", Function::Eye), [40; 3]).unwrap();
    next.parts.get_mut(&leg).unwrap().materials[0].base = [190, 60, 40];
    next.remove_slot(&foot).unwrap();
    let (checked, second) = save(&review, &next);
    let lost = checked["cost"]["lost"].as_array().unwrap();
    assert_eq!(lost.len(), 1);
    assert!(lost[0].as_str().unwrap().contains(&foot));
    let closet = Closet::new(&second);
    assert_eq!(closet.fit(&pinned, &legs(true)).unwrap(), look);
    let newest = Edition::current(&second).unwrap();
    assert_ne!(newest.fit(&legs(true)).unwrap(), look);
    let rig: Rig = serde_json::from_slice(&fs::read(second.join("rig.json")).unwrap()).unwrap();
    assert!(rig.roles.keys().eq([&"part/1".to_owned(), &leg, &eye]));
    let game = project::read_project_dir(&second).unwrap();
    assert!(game.actors.iter().all(|a| a.name != "Foot"));

    // The removed slot's key can come back as itself and as nothing else.
    let (review, mut again) = opened(json!({"expectedProject":second}));
    again.parts.insert(foot.clone(), book.parts[&foot].clone());
    let sheet = again.sheet.as_mut().unwrap();
    sheet.insert(foot.clone(), slot("Horn", Function::Contact));
    assert!(
        preview(&review, &again)
            .unwrap_err()
            .contains("was a Support")
    );
    let sheet = again.sheet.as_mut().unwrap();
    sheet.insert(foot.clone(), slot("Foot", Function::Support));
    preview(&review, &again).unwrap();
    run(b, "close_project", json!({}));
}

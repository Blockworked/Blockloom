//! Exercise the same reviewed, one-use transaction as Projects and the shell.
use blockloom_app::{AppHandle, Backend, shell};
use blockloom_core::{checkout, project, sync};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};

const RECIPE: &str = ".blockloom/layout.json";

fn read_record(dir: &Path) -> Value {
    let bytes = fs::read(dir.join(RECIPE)).unwrap();
    serde_json::from_slice::<Value>(&bytes).unwrap()["record"].take()
}

fn bytes(dir: &Path, preview: &Value) -> BTreeMap<String, Vec<u8>> {
    preview["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|path| {
            let path = path.as_str().unwrap();
            (path.into(), fs::read(dir.join(path)).unwrap())
        })
        .collect()
}

fn room<'a>(spec: &'a mut Value, id: &str) -> &'a mut Value {
    spec["rooms"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["id"] == id)
        .unwrap()
}

fn run(backend: &Backend, command: &str, args: Value) -> Value {
    backend
        .dispatch(command, args.clone())
        .unwrap_or_else(|e| panic!("{command} {args}: {e}"))
}

fn preview(backend: &Backend, args: Value) -> Value {
    let result = run(backend, "layout_preview", args);
    assert!(result["token"].is_string(), "{result}");
    assert!(result["issue"].is_null());
    result
}

fn approve(preview: &Value) -> Value {
    json!({"token": preview["token"]})
}

fn refuse(backend: &Backend, preview: &Value) {
    assert!(backend.dispatch("layout_apply", approve(preview)).is_err());
}

fn cancel_during_preview(backend: &Backend, dir: &Path) {
    use std::time::{Duration, Instant};
    let start = Instant::now();
    let task = backend.clone();
    let running = std::thread::spawn(move || {
        task.dispatch(
            "layout_preview",
            json!({
                "name":"Garden", "expectedProject":"", "expectedRevision":0,
                "requestId":"active", "spec":blockloom_core::layout::Spec::district()
            }),
        )
    });
    let acknowledgement = loop {
        let sent = Instant::now();
        if run(backend, "layout_cancel", json!({"requestId":"active"})) == true {
            break sent.elapsed();
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "No cancellable preview"
        );
        std::thread::sleep(Duration::from_millis(1));
    };
    // Whether the reply raced ahead or cancellation won, no approval survives.
    match running.join().unwrap() {
        Ok(v) if v["token"].is_string() => refuse(backend, &v),
        Ok(v) => {
            assert_eq!(v["issue"]["status"], "unknown", "{v}");
            assert!(v["token"].is_null());
        }
        Err(e) => assert!(e.contains("expired"), "{e}"),
    }
    eprintln!(
        "Cancel acknowledged in {acknowledgement:?}, worker joined after {:?}",
        start.elapsed()
    );
    assert!(!dir.exists());
    assert_eq!(
        run(backend, "layout_cancel", json!({"requestId":"active"})),
        false
    );
}

fn create(backend: &Backend, dir: &Path) -> Value {
    let status = shell::run(backend, "layout-status", false);
    assert_eq!(status["ok"], true, "{status}");
    let mut spec = status["result"]["spec"].clone();
    assert_eq!(spec["revision"], 1);
    spec["required"] = json!(2);
    let invalid = run(backend, "layout_preview", json!({"spec":spec}));
    assert!(invalid["token"].is_null());
    assert!(invalid["issue"]["message"].is_string());
    spec["required"] = json!(1);
    spec["intent"]["questions"] = json!(["Can someone play this while blindfolded?"]);
    let unknown = run(backend, "layout_preview", json!({"spec":spec}));
    assert_eq!(unknown["issue"]["status"], "unknown", "{unknown}");
    assert!(unknown["token"].is_null());

    let args = json!({"name":"Garden", "expectedProject":"", "expectedRevision":0});
    let mut request = args.clone();
    request["requestId"] = json!("first");
    let old = preview(backend, request);
    assert_eq!(
        run(backend, "layout_cancel", json!({"requestId":"first"})),
        true
    );
    refuse(backend, &old);
    let cancelled = preview(backend, args.clone());
    assert_eq!(run(backend, "layout_cancel", approve(&cancelled)), true);
    refuse(backend, &cancelled);
    let pending = preview(backend, args.clone());
    let taken = preview(backend, args.clone());
    refuse(backend, &pending);
    assert!(!dir.exists());
    fs::create_dir_all(dir).unwrap();
    let sentinel = dir.join("creator.txt");
    fs::write(&sentinel, "keep this").unwrap();
    refuse(backend, &taken);
    assert_eq!(fs::read_to_string(sentinel).unwrap(), "keep this");
    fs::remove_dir_all(dir).unwrap();
    refuse(backend, &taken);

    #[cfg(unix)]
    {
        let parent = dir.with_file_name("Folder");
        let other = dir.with_file_name("Other");
        let proposal = preview(backend, json!({"name":"Garden","location":parent}));
        fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(&other, &parent).unwrap();
        refuse(backend, &proposal);
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
        fs::remove_file(parent).unwrap();
    }

    let accepted = preview(backend, args);
    assert_eq!(accepted["destination"], json!(dir));
    assert!(blockloom_core::library::list().is_empty());
    let mut modified = approve(&accepted);
    modified["name"] = json!("Substitute");
    assert!(backend.dispatch("layout_apply", modified).is_err());
    let result = shell::run(
        backend,
        &format!("layout-apply {}", approve(&accepted)),
        false,
    );
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["result"]["path"], json!(dir));
    assert_eq!(result["result"]["operation"], accepted["operation"]);
    refuse(backend, &accepted);
    let published = blockloom_core::library::list();
    assert_eq!(published.len(), 1);
    assert!(published[0].available && published[0].path == dir);
    assert!(
        !fs::read_dir(dir.parent().unwrap())
            .unwrap()
            .flatten()
            .any(|entry| { entry.file_name().to_string_lossy().starts_with(".layout-") })
    );
    assert!(checkout::validate(dir).is_empty());
    let actual = run(backend, "layout_analyze", json!({"expectedProject":dir}));
    assert_eq!(
        actual["report"]["digest"], accepted["report"]["digest"],
        "{actual}"
    );
    let original = bytes(dir, &accepted);
    run(backend, "undo", json!({}));
    assert!(read_record(dir).is_null());
    assert!(project::read_project_dir(dir).unwrap().actors.is_empty());
    run(backend, "redo", json!({}));
    assert!(bytes(dir, &accepted) == original);
    let path = original
        .keys()
        .find(|path| path.ends_with(".blockprefab"))
        .unwrap();
    fs::write(dir.join(path), b"changed prefab").unwrap();
    assert!(backend.dispatch("undo", json!({})).is_err());
    let result = run(backend, "layout_analyze", json!({}));
    assert_eq!(result["issue"]["status"], "unknown", "{result}");
    assert_eq!(fs::read(dir.join(path)).unwrap(), b"changed prefab");
    fs::write(dir.join(path), &original[path]).unwrap();
    run(backend, "undo", json!({}));
    run(backend, "redo", json!({}));
    assert!(original == bytes(dir, &accepted));
    accepted
}

fn interrupted_history(backend: &Backend, dir: &Path, accepted: &Value) {
    let original = bytes(dir, accepted);
    let digest = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
    let root = dunce::canonicalize(dir).unwrap();
    let id = project::read_project_dir(dir).unwrap().id;
    let bucket = project::data_dir()
        .join("layout-history")
        .join(digest(root.as_os_str().as_encoded_bytes()));
    let path = bucket.join(digest(id.as_bytes()));
    let other = bucket.join(digest(b"previous-project"));
    fs::create_dir_all(&bucket).unwrap();
    fs::write(&other, b"unrelated").unwrap();
    let status = run(backend, "layout_status", json!({}));
    let before = String::from_utf8(original[RECIPE].clone()).unwrap();
    let interrupted = format!("{before}\n");
    let journal = json!({
        "revision":status["revision"],
        "entries":{(RECIPE):{"before":before, "after":digest(interrupted.as_bytes())}}
    });
    fs::write(&path, serde_json::to_vec(&journal).unwrap()).unwrap();
    fs::write(dir.join(RECIPE), &interrupted).unwrap();
    assert!(
        backend
            .dispatch("layout_preview", json!({}))
            .unwrap_err()
            .contains("Interrupted")
    );
    assert_eq!(fs::read_to_string(dir.join(RECIPE)).unwrap(), interrupted);
    let revision = run(backend, "save_project", json!({}));
    assert_ne!(revision, status["revision"]);
    assert!(!path.exists());
    assert_eq!(fs::read(other).unwrap(), b"unrelated");
    assert!(original == bytes(dir, accepted));

    // The disk revision already advanced. Cleanup must keep the committed files.
    let journal = json!({
        "revision":status["revision"],
        "entries":{(RECIPE):{"before":interrupted, "after":digest(before.as_bytes())}}
    });
    fs::write(&path, serde_json::to_vec(&journal).unwrap()).unwrap();
    run(backend, "save_project", json!({}));
    assert!(!path.exists());
    assert!(original == bytes(dir, accepted));
}

fn stale_requests(backend: &Backend, dir: &Path, accepted: &Value) {
    let original = bytes(dir, accepted);
    let status = run(backend, "layout_status", json!({}));
    let mut draft = json!({"spec":status["spec"], "expectedRevision":status["revision"]});
    assert!(
        backend
            .dispatch("layout_preview", draft.clone())
            .unwrap_err()
            .contains("sourceFingerprint")
    );
    draft["sourceFingerprint"] = status["sourceFingerprint"].clone();
    let mut external: Value = serde_json::from_slice(&original[RECIPE]).unwrap();
    for key in ["spec", "resolved"] {
        room(&mut external["record"][key], "orchard")["pinned"] = json!(true);
    }
    let pinned = serde_json::to_vec(&external).unwrap();
    fs::write(dir.join(RECIPE), &pinned).unwrap();
    let now = run(backend, "layout_status", json!({}));
    assert_eq!(now["revision"], status["revision"]);
    assert_ne!(now["sourceFingerprint"], status["sourceFingerprint"]);
    assert!(
        backend
            .dispatch("layout_preview", draft)
            .unwrap_err()
            .contains("expired")
    );
    assert_eq!(fs::read(dir.join(RECIPE)).unwrap(), pinned);
    fs::write(dir.join(RECIPE), &original[RECIPE]).unwrap();
    let actor = read_record(dir)["ids"]["room/entry/floor"].clone();
    let proposed = preview(backend, json!({}));
    run(
        backend,
        "rename_actor",
        json!({"actorId":actor, "name":"Temporarily changed"}),
    );
    run(backend, "undo", json!({}));
    assert!(original == bytes(dir, accepted));
    refuse(backend, &proposed);
    assert!(
        backend
            .dispatch(
                "layout_preview",
                json!({"expectedRevision":proposed["revision"]})
            )
            .is_err()
    );

    let proposed = preview(backend, json!({}));
    let mut owner = sync::read_lock(dir).unwrap();
    owner.session = sync::new_session();
    sync::write_lock(dir, &owner).unwrap();
    refuse(backend, &proposed);
    run(backend, "take_over_lock", json!({}));
    let proposed = preview(backend, json!({}));
    run(backend, "take_over_lock", json!({}));
    refuse(backend, &proposed);
    assert!(backend.dispatch("undo", json!({})).is_err());

    let proposed = preview(backend, json!({}));
    let mut changed = original["assets.index"].clone();
    changed.push(b'\n');
    fs::write(dir.join("assets.index"), &changed).unwrap();
    refuse(backend, &proposed);
    assert_eq!(fs::read(dir.join("assets.index")).unwrap(), changed);
    fs::write(dir.join("assets.index"), &original["assets.index"]).unwrap();
    let proposed = preview(backend, json!({}));
    let manifest = dir.join("Cargo.toml");
    let generated = fs::read(&manifest).unwrap();
    fs::write(&manifest, b"# Local script analysis settings").unwrap();
    refuse(backend, &proposed);
    let issue = run(backend, "layout_preview", json!({}));
    assert_eq!(issue["issue"]["status"], "unknown");
    assert_eq!(
        fs::read(&manifest).unwrap(),
        b"# Local script analysis settings"
    );
    fs::write(&manifest, &generated).unwrap();
    #[cfg(unix)]
    {
        let proposed = preview(backend, json!({}));
        blockloom_core::files::write_atomic(&dir.join("assets.index"), &original["assets.index"])
            .unwrap();
        refuse(backend, &proposed);
    }
    for name in [
        "assets/private.txt",
        "Notes.txt",
        "scripts/level.rs",
        ".blockloom/custom-setting.json",
        "plugins.json",
        "plugins.lock",
        "plugins.local.json",
        "terrain/page",
        ".blockloom/pipeline.json",
        ".blockloom/imports.json",
        ".blockloom/plugin-data/state",
        ".blockloom/probes/env",
    ] {
        let proposed = preview(backend, json!({}));
        let private = dir.join(name);
        let parent = private.parent().unwrap();
        let new_dir = !parent.exists();
        fs::create_dir_all(parent).unwrap();
        fs::write(&private, "private").unwrap();
        refuse(backend, &proposed);
        let unknown = run(backend, "layout_preview", json!({}));
        assert_eq!(unknown["issue"]["status"], "unknown", "{unknown}");
        assert!(unknown["token"].is_null());
        assert!(!Path::new(proposed["destination"].as_str().unwrap()).exists());
        assert_eq!(fs::read_to_string(&private).unwrap(), "private");
        fs::remove_file(&private).unwrap();
        if new_dir {
            fs::remove_dir(parent).unwrap();
        }
    }
    assert!(original == bytes(dir, accepted));
}

fn exported_project(backend: &Backend, dir: &Path) {
    let valid = run(backend, "validate_project", json!({"path":dir}));
    assert_eq!(valid["valid"], true, "{valid}");
    let project = project::read_project_dir(dir).unwrap();
    let single = dir.with_file_name("Export.blockloom");
    let archive = dir.with_file_name("Export.zip");
    run(backend, "export_project", json!({"path":single}));
    assert_eq!(project::read_project(&single).unwrap(), project);
    run(backend, "export_project", json!({"path":archive}));
    let target = dir.with_file_name("Imported");
    let (mut imported, folder) = project::import_project_to(&archive, &target).unwrap();
    assert_ne!(project.id, imported.id);
    imported.id.clone_from(&project.id);
    assert_eq!(imported, project);
    assert!(checkout::validate(&folder).is_empty());
    assert!(!folder.join(RECIPE).exists());
    for entry in fs::read_dir(dir.join("assets/prefabs")).unwrap() {
        let entry = entry.unwrap();
        let copy = folder.join("assets/prefabs").join(entry.file_name());
        assert!(fs::read(entry.path()).unwrap() == fs::read(copy).unwrap());
    }
}

fn creator_edits(backend: &Backend, dir: &Path, accepted: &Value) {
    let record = read_record(dir);
    let wall = record["ids"]["room/entry/north-0"].as_str().unwrap();
    run(
        backend,
        "set_property",
        json!({
            "target":format!("actor:{wall}/Place"), "path":"placement.position", "value":[0,154,-1]
        }),
    );
    let blocked = run(backend, "layout_analyze", json!({}));
    assert!(blocked["issue"]["message"].is_string(), "{blocked}");
    let closed = bytes(dir, accepted);
    let refusal = run(backend, "layout_preview", json!({}));
    assert!(refusal["token"].is_null());
    assert!(closed == bytes(dir, accepted));
    run(backend, "undo", json!({}));

    let floor = record["ids"]["room/entry/floor"].as_str().unwrap();
    run(
        backend,
        "rename_actor",
        json!({"actorId":floor, "name":"My mossy entrance"}),
    );
    run(
        backend,
        "set_property",
        json!({
            "target":format!("actor:{floor}/Look"), "path":"visual.color", "value":"#00663D"
        }),
    );
    let orchard = record["ids"]["room/orchard/floor"].as_str().unwrap();
    run(
        backend,
        "set_property",
        json!({
            "target":format!("actor:{orchard}/Look"), "path":"visual.color", "value":"#374960"
        }),
    );
    let extra = run(
        backend,
        "add_actor",
        json!({"shape":"Circle","name":"Pebble"}),
    );
    let extra = extra.as_str().unwrap();
    run(
        backend,
        "set_property",
        json!({
            "target":format!("actor:{extra}/Place"), "path":"placement.position", "value":[84,84,-3]
        }),
    );
    run(backend, "save_project", json!({}));
    let evidence = run(backend, "layout_analyze", json!({}));
    assert!(evidence["issue"].is_null(), "{evidence}");
    assert_ne!(evidence["report"]["digest"], accepted["report"]["digest"]);
    let original = bytes(dir, accepted);
    let source = project::read_project_dir(dir).unwrap();
    let mut status = run(backend, "layout_status", json!({"expectedProject":dir}));
    let mut spec = status["spec"].clone();
    assert_eq!(spec["revision"], 2);
    room(&mut spec, "entry")["style"] = json!("stone");
    let pinned = run(
        backend,
        "layout_preview",
        json!({"spec":spec, "sourceFingerprint":status["sourceFingerprint"]}),
    );
    assert!(pinned["token"].is_null(), "{pinned}");
    assert!(original == bytes(dir, accepted));
    spec = status["spec"].clone();
    let stone = room(&mut status["resolved"], "orchard")["style"] == "stone";
    room(&mut spec, "orchard")["style"] = if stone {
        json!("garden")
    } else {
        json!("stone")
    };
    let proposal = preview(
        backend,
        json!({
            "spec":spec, "name":"Garden redux", "expectedProject":dir, "expectedRevision":status["revision"],
            "sourceFingerprint":status["sourceFingerprint"]
        }),
    );
    assert!(!proposal["report"]["changed"].as_array().unwrap().is_empty());
    let copy = dir.with_file_name("Garden redux");
    assert!(!copy.exists());
    run(backend, "layout_apply", approve(&proposal));
    assert!(original == bytes(dir, accepted));
    let saved = bytes(&copy, &proposal);
    let current = read_record(&copy);
    assert_eq!(current["ids"], record["ids"]);
    assert_eq!(current["scene"], record["scene"]);
    assert_eq!(current["spec"]["revision"], 2);
    let edited = project::read_project_dir(&copy).unwrap();
    assert_ne!(source.id, edited.id);
    assert!(blockloom_core::change::same_actor(
        source.actor(floor).unwrap(),
        edited.actor(floor).unwrap()
    ));
    assert_eq!(edited.actor(floor).unwrap().name, "My mossy entrance");
    assert_eq!(source.actor(extra), edited.actor(extra));
    let before = source.actor(orchard).unwrap();
    let after = edited.actor(orchard).unwrap();
    assert_eq!(before.visual(), after.visual());
    let link = |a| blockloom_core::prefab::link(a).unwrap().clone();
    assert_ne!(link(before).source, link(after).source);
    assert_eq!(link(after).overrides, ["Look.visual"]);
    run(backend, "undo", json!({}));
    assert_eq!(read_record(&copy)["spec"]["revision"], 1);
    assert!(run(backend, "layout_analyze", json!({}))["issue"].is_null());
    run(backend, "redo", json!({}));
    assert!(saved == bytes(&copy, &proposal));
    run(backend, "close_project", json!({}));
    run(backend, "open_project", json!({"path":copy}));
    let report = run(backend, "layout_analyze", json!({}));
    assert_eq!(
        report["report"]["digest"], proposal["report"]["digest"],
        "{report}"
    );
    exported_project(backend, &copy);
    let unchanged = preview(backend, json!({"name":"Another copy"}));
    let third = dir.with_file_name("Another copy");
    run(backend, "layout_apply", approve(&unchanged));
    assert_eq!(read_record(&third)["spec"]["revision"], 3);
    run(backend, "undo", json!({}));
    assert_eq!(read_record(&third)["spec"]["revision"], 2);
    run(backend, "redo", json!({}));
    assert_eq!(read_record(&third)["spec"]["revision"], 3);
    let prior = read_record(&third);
    let status = run(backend, "layout_status", json!({}));
    let mut spatial = status["spec"].clone();
    spatial["arrange"] = json!(true);
    spatial["seed"] = json!(2);
    let fourth = dir.with_file_name("West garden");
    let proposal = preview(
        backend,
        json!({"name": "West garden", "spec": spatial, "sourceFingerprint":status["sourceFingerprint"]}),
    );
    assert_eq!(proposal["report"]["retired"].as_object().unwrap().len(), 2);
    assert_eq!(proposal["report"]["added"].as_array().unwrap().len(), 2);
    assert!(!fourth.exists());
    run(backend, "layout_apply", approve(&proposal));
    let next = read_record(&fourth);
    assert_eq!(next["ids"]["room/orchard/floor"], orchard);
    let moved = project::read_project_dir(&fourth).unwrap();
    let mint = moved.actor(orchard).unwrap();
    assert_eq!(mint.placement().position, [-320., 0., -6.]);
    assert_eq!(mint.visual(), after.visual());
    assert_eq!(moved.actor(extra), edited.actor(extra));
    assert!(blockloom_core::change::same_actor(
        edited.actor(floor).unwrap(),
        moved.actor(floor).unwrap()
    ));
    run(backend, "undo", json!({}));
    assert_eq!(read_record(&fourth)["ids"], prior["ids"]);
    assert!(run(backend, "layout_analyze", json!({}))["issue"].is_null());
    run(backend, "redo", json!({}));
    assert_eq!(read_record(&fourth), next);
    assert_eq!(read_record(&third), prior);
    run(backend, "close_project", json!({}));
    run(backend, "open_project", json!({"path":fourth}));
    let report = run(backend, "layout_analyze", json!({}));
    assert_eq!(report["report"]["digest"], proposal["report"]["digest"]);
    run(backend, "close_project", json!({}));
    fs::remove_file(copy.join(RECIPE)).unwrap();
    run(backend, "open_project", json!({"path":copy}));
    assert!(backend.dispatch("layout_preview", json!({})).is_err());
    run(backend, "close_project", json!({}));
    assert_eq!(project::read_project_dir(&copy).unwrap(), edited);
    assert!(original == bytes(dir, accepted));
}

#[test]
fn reviewed_layouts_keep_the_source_and_admit_only_verified_copies() {
    let data = tempfile::tempdir().unwrap();
    // This is the only test in this process, before starting backend threads.
    unsafe {
        std::env::set_var("BLOCKLOOM_DATA_DIR", data.path());
    }
    let backend = Backend::start(AppHandle::new(|_| {}));
    let dir = project::default_projects_dir().join("Garden");
    cancel_during_preview(&backend, &dir);
    let accepted = create(&backend, &dir);
    interrupted_history(&backend, &dir, &accepted);
    stale_requests(&backend, &dir, &accepted);
    creator_edits(&backend, &dir, &accepted);
}

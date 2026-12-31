use super::*;
use crate::{commands::prepare_build_game, shell};
use blockloom_core::{checkpoint_room::Scenario, sync};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

#[test]
fn offline_authoring_and_play_preflight() {
    const CHILD: &str = "BLOCKLOOM_ROOM_EDITOR_TEST";
    let Some(root) = std::env::var_os(CHILD) else {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, root)
            .env("HOME", root)
            .env("BLOCKLOOM_DATA_DIR", root)
            .env("BLOCKLOOM_HUB_DIR", root.join("hub"))
            .status()
            .unwrap();
        assert!(result.success() && root.join("passed").is_file());
        return;
    };
    let root = PathBuf::from(root);
    assert_eq!(project::data_dir(), root.join("blockloom"));
    let backend = Backend::start(AppHandle::new(|_| {}));
    let run = |cmd: &str, args: Value| backend.dispatch(cmd, args).unwrap();
    let start = Spec::default();
    for invalid in [
        Value::Null,
        json!(["Bridge", true, true, false, true]),
        json!({"archive":true}),
    ] {
        assert!(
            backend
                .dispatch(
                    "create_checkpoint_project",
                    json!({"name":"Denied","location":root,"spec":invalid})
                )
                .is_err()
        );
    }
    let args = json!({"name":"Lookout", "spec": start, "location": root});
    let created = shell::run(&backend, &format!("create-checkpoint-project {args}"), true);
    assert_eq!(created["ok"], true, "{}", created["error"]);
    let path = PathBuf::from(created["state"]["project_path"].as_str().unwrap());
    let room = &created["state"]["project"];
    assert_eq!(room["systems"]["checkpoint"], json!(start));
    let saved = || project::read_project_dir(&path).unwrap();
    assert_eq!(saved().checkpoint, Some(start.clone()));
    save_for_play(&mut backend.state.lock().unwrap()).unwrap();
    assert!(backend.dispatch("add_guest_actions", json!({})).is_err());
    assert!(crate::loom_export::web_copy(&saved(), Some(&path)).is_err());
    run("open_world", json!({}));
    assert!(backend.state.lock().unwrap().runtime.is_none());
    assert!(
        backend
            .dispatch("run_project", json!({"headset":true}))
            .is_err()
    );
    let options = Spec {
        archive: true,
        import: true,
        travel: true,
        ..start.clone()
    };
    let setting = |spec: &Spec| json!({"path":path,"expected":start,"spec":spec});
    for spec in [
        Spec {
            scenario: Scenario::Supply,
            ..start.clone()
        },
        Spec {
            import: true,
            ..start.clone()
        },
    ] {
        assert!(
            backend
                .dispatch("set_checkpoint_room", setting(&spec))
                .is_err()
        );
    }
    backend.state.lock().unwrap().running = true;
    assert!(
        backend
            .dispatch("set_checkpoint_room", setting(&options))
            .is_err()
    );
    assert!(backend.dispatch("create_system", json!({})).is_err());
    backend.state.lock().unwrap().running = false;
    let command = format!("set-checkpoint-room {}", setting(&options));
    let changed = shell::run(&backend, &command, false);
    assert_eq!(changed["ok"], true, "{}", changed["error"]);
    assert_eq!(saved().checkpoint.as_ref(), Some(&options));
    assert_eq!(shell::run(&backend, &command, false)["ok"], false);
    run("undo", json!({}));
    assert_eq!(saved().checkpoint.as_ref(), Some(&start));
    run("redo", json!({}));
    assert_eq!(saved().checkpoint.as_ref(), Some(&options));

    let system = run("create_system", json!({"id":"controls"}));
    let script = path.join("assets/scripts/controls.rs");
    let source = fs::read(&script).unwrap();
    let prepared = checkpoint_room::prepare(&saved(), &path).unwrap();
    assert_eq!(
        checkpoint_room::bindings(&prepared).unwrap()["j"].command(),
        Some("save")
    );
    assert!(prepared.systems.is_empty());
    run("set_systems", json!({"systems":[]}));
    assert!(backend.dispatch("create_system", json!({})).is_err());
    assert_eq!(fs::read(&script).unwrap(), source);
    fs::write(&script, "fn tick() {}").unwrap();
    let attach = json!({"systems":[system]});
    assert!(backend.dispatch("set_systems", attach.clone()).is_err());
    fs::write(&script, source).unwrap();
    run("set_systems", attach);
    let full = root.join("standalone.blockloom");
    assert!(
        backend
            .dispatch("export_project", json!({"path":full}))
            .unwrap_err()
            .contains("ZIP")
    );
    assert!(!full.exists());
    let zip = root.join("source.zip");
    run("export_project", json!({"path":zip}));
    assert!(zip.is_file());
    run("close_project", json!({}));
    run("open_project", json!({"path":path}));
    save_for_play(&mut backend.state.lock().unwrap()).unwrap();

    let build =
        |options| prepare_build_game(&backend.state, serde_json::from_value(options).unwrap());
    let output = root.join("out");
    if build::host().is_some() {
        let targets = run("list_build_targets", json!({}));
        assert_eq!(targets.as_array().unwrap().len(), 1);
        assert_eq!(targets[0]["host"], true);
        assert_eq!(targets[0]["fast_ready"], false);
        build(json!({"path":output})).unwrap();
    }
    for flag in ["fast", "hdr", "dedicated", "addPlatform", "playBundle"] {
        assert!(build(json!({"path":output,(flag):true})).is_err());
    }
    assert!(!output.exists());
    let plugin = path.join("plugins.lock");
    fs::write(&plugin, "unknown").unwrap();
    assert!(
        backend
            .dispatch("run_project", json!({}))
            .unwrap_err()
            .contains("plugins.lock")
    );
    assert_eq!(fs::read(&plugin).unwrap(), b"unknown");
    fs::remove_file(plugin).unwrap();

    let lock = sync::read_lock(&path).unwrap();
    let mut other = lock.clone();
    other.session = sync::new_session();
    sync::write_lock(&path, &other).unwrap();
    assert!(save_for_play(&mut backend.state.lock().unwrap()).is_err());
    assert!(backend.dispatch("save_project", json!({})).is_err());
    sync::write_lock(&path, &lock).unwrap();
    run("save_project", json!({}));
    let revision = sync::revision_path(&path);
    let original = fs::read(&revision).unwrap();
    fs::remove_file(&revision).unwrap();
    let refused = || {
        let message = save_for_play(&mut backend.state.lock().unwrap()).unwrap_err();
        assert!(message.contains(".blockloom/revision.json"), "{message}");
        assert!(backend.dispatch("save_project", json!({})).is_err());
    };
    refused();
    assert!(!revision.exists());
    fs::write(&revision, b"unreadable").unwrap();
    refused();
    assert_eq!(fs::read(&revision).unwrap(), b"unreadable");
    fs::write(&revision, &original).unwrap();
    run("save_project", json!({}));
    sync::bump_revision(&path);
    assert!(save_for_play(&mut backend.state.lock().unwrap()).is_err());
    run("reload_project", json!({}));
    let index = project::project_file(&path);
    let mut changed: Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    changed["systems"]["checkpoint"] = json!(start);
    let revoked = serde_json::to_vec(&changed).unwrap();
    fs::write(&index, &revoked).unwrap();
    assert!(save_for_play(&mut backend.state.lock().unwrap()).is_err());
    assert!(backend.dispatch("save_project", json!({})).is_err());
    assert_eq!(fs::read(&index).unwrap(), revoked);
    sync::bump_revision(&path);
    run("reload_project", json!({"take_theirs":true}));
    assert_eq!(saved().checkpoint, Some(start.clone()));
    fs::write(&index, b"unreadable").unwrap();
    assert!(backend.dispatch("save_project", json!({})).is_err());
    assert!(backend.dispatch("run_project", json!({})).is_err());
    assert_eq!(fs::read(index).unwrap(), b"unreadable");
    run("close_project", json!({"discard":true}));
    assert!(!project::data_dir().join("saves").exists());
    run("create_project", json!({"name":"Ordinary","location":root}));
    let ordinary = run("get_state", json!({}));
    let edit = json!({"path":ordinary["project_path"],"expected":start,"spec":options});
    assert!(backend.dispatch("set_checkpoint_room", edit).is_err());
    backend.shutdown();
    fs::write(root.join("passed"), []).unwrap();
}

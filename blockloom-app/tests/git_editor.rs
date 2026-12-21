//! Editor operations against a disposable game with a real Git index and history.
use blockloom_app::{AppHandle, Backend};
use blockloom_core::project;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn git(dir: &Path, args: &[&str]) -> String {
    let mut command = Command::new("git");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            command.env_remove(key);
        }
    }
    let output = command.current_dir(dir).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn review_commit_switch_and_resolve_without_mutating_the_live_game_during_preview() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("Garden");
    unsafe {
        std::env::set_var("BLOCKLOOM_DATA_DIR", temp.path().join("data"));
        std::env::set_var("BLOCKLOOM_PLUGINS_OFFLINE", "1");
        std::env::set_var("TZ", "America/Chicago");
    }
    let backend = Backend::start(AppHandle::new(|_| {}));
    let run = |cmd: &str, args| backend.dispatch(cmd, args).unwrap();
    run(
        "create_project",
        json!({"name":"Garden","location":temp.path()}),
    );
    run("init_project_git", json!({"path":dir}));
    for (key, val) in [
        ("user.name", "Ethan Stokes"),
        ("user.email", "ethan@blockworked.com"),
        ("commit.gpgsign", "false"),
    ] {
        git(&dir, &["config", key, val]);
    }
    let request = |mut args: Value| {
        args["path"] = json!(dir);
        backend
            .dispatch("project_git", args)
            .map(|response| response["git"].clone())
    };
    let status = || request(json!({})).unwrap();
    let act = |mut args: Value| {
        let review = status()["review"].clone();
        args["stamp"] = review["stamp"].clone();
        if let Some(branch) = review["branches"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["name"] == args["name"])
        {
            args["target"] = branch["id"].clone();
        }
        request(args)
    };
    let commit = |message: &str| {
        let files: Vec<_> = status()["review"]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["selectable"] == true)
            .map(|f| f["path"].clone())
            .collect();
        act(json!({"action":"commit","message":message,"files":files})).unwrap()
    };
    assert_eq!(status()["history"], json!([]));
    assert!(act(json!({"action":"create","name":"-bad"})).is_err());
    assert!(act(json!({"action":"commit","message":"Partial","files":["assets.index"]})).is_err());
    assert!(git(&dir, &["ls-files"]).is_empty());
    check_bundled_plugin(&dir, &backend);
    // The package is complete on disk but one payload file is missing from the selection.
    let files: Vec<_> = status()["review"]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["selectable"] == true && f["path"] != "plugins/com.example.world/data.txt")
        .map(|f| f["path"].clone())
        .collect();
    let error =
        act(json!({"action":"commit","message":"Incomplete package","files":files})).unwrap_err();
    assert!(error.contains("plugins/com.example.world"), "{error}");
    assert!(git(&dir, &["ls-files"]).is_empty());
    let initial = commit("Start game");
    assert_eq!(initial["history"][0]["subject"], "Start game");
    assert_eq!(initial["review"]["changes"], json!([]));
    let detail = act(json!({"action":"show","id":initial["review"]["head"]})).unwrap();
    assert!(
        detail["detail"]
            .as_str()
            .unwrap()
            .contains("project.blockloom")
    );
    fs::write(dir.join("private.p12"), "local").unwrap();
    assert!(act(json!({"action":"commit","message":"Local","files":["private.p12"]})).is_err());
    fs::remove_file(dir.join("private.p12")).unwrap();
    let extra = "extra file.txt";
    let file = "dialog [1].txt";
    fs::write(dir.join(extra), "keep staged").unwrap();
    git(&dir, &["add", "--", extra]);
    fs::write(dir.join(file), "start").unwrap();
    let stamp = status()["review"]["stamp"].clone();
    fs::write(dir.join(file), "other").unwrap();
    assert!(
        request(json!({"action":"commit","message":"stale","files":[file],"stamp":stamp})).is_err()
    );
    act(json!({"action":"commit","message":"Dialogue","files":[file]})).unwrap();
    assert_eq!(
        git(&dir, &["diff", "--cached", "--name-only"]).trim(),
        extra
    );
    let binary = "texture.bin";
    fs::write(dir.join(binary), b"\0base").unwrap();
    commit("Extra");
    act(json!({"action":"create","name":"garden"})).unwrap();
    act(json!({"action":"rename","name":"plants/flowers"})).unwrap();
    assert_eq!(status()["review"]["branch"], "plants/flowers");
    let game = project::read_project_dir(&dir).unwrap();
    let actor = &game.actors[0].id;
    backend.save_when_idle(std::time::Duration::from_secs(60));
    run("rename_actor", json!({"actorId":actor,"name":"Lily"}));
    assert!(
        act(json!({"action":"switch","name":"main"}))
            .unwrap_err()
            .contains("Unsaved")
    );
    run("save_project", json!({}));
    assert!(
        act(json!({"action":"switch","name":"main"}))
            .unwrap_err()
            .contains("Working tree")
    );
    fs::write(dir.join(file), "flower").unwrap();
    fs::remove_file(dir.join(extra)).unwrap();
    fs::write(dir.join(binary), b"\0incoming").unwrap();
    commit("Lily");
    let back = act(json!({"action":"switch","name":"main"})).unwrap();
    assert_eq!(back["reloaded"], true);
    assert_eq!(run("get_state", json!({}))["can_undo"], false);
    assert!(
        !run("get_state", json!({}))["project"]
            .to_string()
            .contains("Lily")
    );
    fs::write(dir.join(file), "grass").unwrap();
    fs::write(dir.join(extra), "edit").unwrap();
    fs::write(dir.join(binary), b"\0current").unwrap();
    let main = commit("Grass");
    // A stale tip must not silently change the other side of a review.
    assert!(
        request(
            json!({"action":"preview","stamp":main["review"]["stamp"],"name":"plants/flowers",
        "target":initial["review"]["head"]})
        )
        .is_err()
    );
    let preview = act(json!({"action":"preview","name":"plants/flowers"})).unwrap();
    assert_eq!(preview["preview"]["conflicts"].as_array().unwrap().len(), 3);
    let diff = act(json!({"action":"compare","name":"plants/flowers","file":file})).unwrap();
    assert!(diff["detail"].as_str().unwrap().contains("+flower"));
    assert!(
        act(json!({"action":"merge","name":"plants/flowers","choices":{(file):"incoming"}}))
            .is_err()
    );
    assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), "grass");
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    assert_eq!(status()["review"]["head"], main["review"]["head"]);
    assert!(!dir.join(".git/MERGE_HEAD").exists());
    let result = act(json!({
        "action":"merge",
        "name":"plants/flowers",
        "choices":{(file):"current",(extra):"incoming",(binary):"incoming"}
    }))
    .unwrap();
    assert_eq!(fs::read(dir.join(binary)).unwrap(), b"\0incoming");
    assert_eq!(result["review"]["changes"], json!([]));
    assert_eq!(
        git(&dir, &["log", "-1", "--format=%P"])
            .split_whitespace()
            .count(),
        2
    );
    assert!(
        run("get_state", json!({}))["project"]
            .to_string()
            .contains("Lily")
    );
    assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), "grass");
    assert!(!dir.join(extra).exists());
    act(json!({"action":"switch","name":"plants/flowers"})).unwrap();
    assert_eq!(
        act(json!({"action":"preview","name":"main"})).unwrap()["preview"]["fast_forward"],
        true
    );
    let ff = act(json!({"action":"merge","name":"main","choices":{}})).unwrap();
    assert_eq!(ff["review"]["head"], result["review"]["head"]);
    run("close_project", json!({}));
    run("open_project", json!({"path":dir}));
    assert!(
        run("get_state", json!({}))["project"]
            .to_string()
            .contains("Lily")
    );
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
}

fn check_bundled_plugin(dir: &Path, backend: &Backend) {
    let folder = "plugins/com.example.world";
    let plugin = dir.join(folder);
    fs::create_dir_all(&plugin).unwrap();
    fs::write(
        plugin.join("plugin.json"),
        json!({
            "format":1,"id":"com.example.world","name":"World","version":"1.0.0","engine":">=0.0.1"
        })
        .to_string(),
    )
    .unwrap();
    fs::write(plugin.join("data.txt"), "terrain").unwrap();
    blockloom_plugin_host::package::seal(&plugin).unwrap();
    let hash = blockloom_plugin_host::package::Package::load(&plugin)
        .unwrap()
        .content_hash;
    let write_lock = |path: &str, hash: &str| {
        let source = format!("path:{path}");
        let dependencies = json!({"plugins": {
            "com.example.world": {"version": "*", "source": source}
        }});
        let lock = json!({"packages": [{
            "id": "com.example.world", "version": "1.0.0", "source": source,
            "dev": true, "hash": hash
        }]});
        fs::write(dir.join("plugins.json"), dependencies.to_string()).unwrap();
        fs::write(dir.join("plugins.lock"), lock.to_string()).unwrap();
    };
    let validate = || backend.dispatch("validate_project", json!({})).unwrap();
    for outside in [
        "../Garden/plugins/com.example.world",
        plugin.to_str().unwrap(),
    ] {
        write_lock(outside, &hash);
        assert_eq!(validate()["valid"], false);
    }
    #[cfg(unix)]
    {
        let alias = dir.join("linked-plugin");
        std::os::unix::fs::symlink(&plugin, &alias).unwrap();
        write_lock("linked-plugin", &hash);
        assert_eq!(validate()["valid"], false);
        fs::remove_file(alias).unwrap();
    }
    write_lock(folder, &"0".repeat(64));
    assert_eq!(validate()["valid"], false);
    write_lock(folder, &hash);
    assert_eq!(validate()["issues"], json!([]));
}

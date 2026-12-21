//! Editor operations against a disposable game with a real Git index and history.
use blockloom_app::{AppHandle, Backend};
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

fn identity(dir: &Path) {
    for (key, value) in [
        ("user.name", "Ethan Stokes"),
        ("user.email", "ethan@blockworked.com"),
        ("commit.gpgsign", "false"),
    ] {
        git(dir, &["config", key, value]);
    }
}
fn lines(name: &str, side: &str) -> String {
    (1..=40)
        .map(|n| {
            format!(
                "{name} {n} {}\n",
                match n {
                    3 | 28 => side,
                    10 if side == "current" => side,
                    35 if side == "incoming" => side,
                    _ => "base",
                }
            )
        })
        .collect()
}

#[test]
fn hunk_edits_and_renames_survive_a_round_trip_through_a_remote() {
    let temp = tempfile::tempdir().unwrap();
    unsafe {
        std::env::set_var("BLOCKLOOM_DATA_DIR", temp.path().join("data"));
        std::env::set_var("BLOCKLOOM_PLUGINS_OFFLINE", "1");
        std::env::set_var("TZ", "America/Chicago");
    }
    for format in ["sha1", "sha256"] {
        let root = temp.path().join(format);
        fs::create_dir(&root).unwrap();
        round_trip(&root, format);
    }
}

fn round_trip(root: &Path, format: &str) {
    let backend = Backend::start(AppHandle::new(|_| {}));
    let dir = root.join("Forest");
    backend
        .dispatch("create_project", json!({"name":"Forest","location":root}))
        .unwrap();
    backend
        .dispatch(
            "init_project_git",
            json!({"path":dir,"objectFormat":format}),
        )
        .unwrap();
    identity(&dir);
    let status = || {
        backend
            .dispatch("project_git", json!({"path":dir}))
            .unwrap()["git"]["review"]
            .clone()
    };
    assert_eq!(status()["object_format"], format);
    assert_eq!(
        git(&dir, &["rev-parse", "--show-object-format"]).trim(),
        format
    );
    let act = |mut args: Value| {
        let review = status();
        args["path"] = json!(dir);
        args["stamp"] = review["stamp"].clone();
        if args["remote"].is_null()
            && let Some(b) = review["branches"]
                .as_array()
                .unwrap()
                .iter()
                .find(|b| b["name"] == args["name"])
        {
            args["target"] = b["id"].clone();
        }
        backend
            .dispatch("project_git", args)
            .map(|v| v["git"].clone())
    };
    fs::create_dir(dir.join("maps")).unwrap();
    fs::write(dir.join("maps/level"), "base").unwrap();
    for path in ["chapter", "song", "one", "two", "removed"] {
        fs::write(dir.join(path), lines(path, "base")).unwrap();
    }
    let files: Vec<_> = status()["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["selectable"] == true)
        .map(|f| f["path"].clone())
        .collect();
    let first = act(json!({"action":"commit","message":"Game","files":files})).unwrap();
    let id = first["history"][0]["id"].as_str().unwrap();
    assert_eq!(id.len(), if format == "sha256" { 64 } else { 40 });
    assert_eq!(first["review"]["head"], id);
    let root_commit = act(json!({"action":"show","id":id})).unwrap();
    assert_eq!(root_commit["history"][0]["parents"], json!([]));
    assert_eq!(root_commit["inspection"]["message"], "Game");
    assert!(act(json!({"action":"inspect","id":id,"file":"../outside"})).is_err());
    assert!(act(json!({"action":"inspect","id":"--all"})).is_err());
    act(json!({"action":"create","name":"river"})).unwrap();
    git(&dir, &["mv", "maps", "levels"]);
    git(&dir, &["mv", "chapter", "chapter-river"]);
    git(&dir, &["mv", "song", "other-song"]);
    git(&dir, &["mv", "one", "combined"]);
    git(&dir, &["rm", "removed"]);
    fs::write(dir.join("chapter-river"), lines("chapter", "incoming")).unwrap();
    fs::write(dir.join("other-song"), lines("song", "incoming")).unwrap();
    git(&dir, &["commit", "-am", "River"]);
    act(json!({"action":"switch","name":"main"})).unwrap();
    assert!(act(json!({"action":"delete","name":"river","confirm":"river"})).is_err());
    fs::write(dir.join("maps/added"), "new level").unwrap();
    git(&dir, &["add", "maps/added"]);
    git(&dir, &["mv", "chapter", "chapter-main"]);
    git(&dir, &["mv", "removed", "kept"]);
    git(&dir, &["mv", "two", "combined"]);
    fs::write(dir.join("chapter-main"), lines("chapter", "current")).unwrap();
    fs::write(dir.join("song"), lines("song", "current")).unwrap();
    git(&dir, &["commit", "-am", "Forest"]);
    let plan = act(json!({"action":"preview","name":"river"})).unwrap();
    assert_eq!(plan["history"].as_array().unwrap().len(), 3);
    let river = act(json!({"action":"status","logRef":"refs/heads/river"})).unwrap();
    assert_eq!(river["history"].as_array().unwrap().len(), 2);
    assert_eq!(river["history"][0]["subject"], "River");
    assert_eq!(river["history"][0]["parents"], json!([id]));
    assert_eq!(river["review"]["branch"], "main");
    let files = plan["preview"]["conflicts"].as_array().unwrap();
    assert_eq!(files.len(), 5, "{files:?}");
    let chapter = files.iter().find(|f| f["path"] == "chapter").unwrap();
    assert_eq!(
        chapter["destinations"],
        json!(["chapter-main", "chapter-river"])
    );
    assert_eq!(chapter["text"]["hunks"].as_array().unwrap().len(), 2);
    let mut merge = json!({"action":"merge","name":"river","choices":{
        "chapter":{"destination":"chapter-river","edits":["first","second\n"]},
        "levels/added":{"destination":"levels/added","side":"current"},
        "combined":{"destination":"combined","side":"both"},
        "other-song":{"destination":"other-song","side":"current"},
        "kept":{"destination":"kept","side":"incoming"}
    }});
    let before = status()["head"].clone();
    for invalid in [
        json!({"destination":"../escape","side":"current"}),
        json!({"destination":"chapter-main","edits":["one"]}),
        json!({"destination":"chapter-main","edits":["<<<<<<< bad","two"]}),
    ] {
        let mut bad = merge.clone();
        bad["choices"]["chapter"] = invalid;
        assert!(act(bad).is_err());
        assert_eq!(status()["head"], before);
        assert!(!root.join("escape").exists());
    }
    let merged = act(merge.take()).unwrap();
    assert_eq!(
        merged["history"][0]["parents"],
        json!([before, river["history"][0]["id"]])
    );
    let inspection =
        act(json!({"action":"inspect","id":merged["review"]["head"],"file":"chapter-river"}))
            .unwrap();
    assert!(
        inspection["inspection"]["patch"]
            .as_str()
            .unwrap()
            .contains("+first")
    );
    assert!(
        inspection["inspection"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["path"] == "chapter-river" && f["code"] == "A")
    );
    assert_eq!(
        fs::read_to_string(dir.join("levels/added")).unwrap(),
        "new level"
    );
    assert!(!dir.join("maps/added").exists());
    let resolved = fs::read_to_string(dir.join("chapter-river")).unwrap();
    assert_eq!(
        resolved,
        lines("chapter", "current")
            .replace("chapter 3 current", "first")
            .replace("chapter 28 current", "second")
            .replace("chapter 35 base", "chapter 35 incoming")
    );
    assert_eq!(
        fs::read_to_string(dir.join("other-song")).unwrap(),
        lines("song", "current")
    );
    for old in [
        "chapter",
        "chapter-main",
        "song",
        "combined",
        "removed",
        "kept",
    ] {
        assert!(!dir.join(old).exists(), "{old}")
    }
    for new in ["one", "two"] {
        assert_eq!(
            fs::read_to_string(dir.join(new)).unwrap(),
            lines(new, "base")
        )
    }
    assert!(act(json!({"action":"delete","name":"main","confirm":"main"})).is_err());
    assert!(act(json!({"action":"delete","name":"river"})).is_err());
    act(json!({"action":"delete","name":"river","confirm":"river"})).unwrap();
    assert_eq!(status()["branches"].as_array().unwrap().len(), 1);

    let bare = root.join("shared.git");
    git(
        root,
        &[
            "init",
            "--bare",
            &format!("--object-format={format}"),
            "-b",
            "main",
            "shared.git",
        ],
    );
    for invalid in [
        "ext::anything",
        "https://user@example.invalid/game",
        "-option",
    ] {
        assert!(act(json!({"action":"add_remote","remote":"origin","url":invalid})).is_err());
    }
    act(json!({"action":"add_remote","remote":"origin","url":bare})).unwrap();
    assert!(act(json!({"action":"push","remote":"origin"})).is_err());
    let push = json!({"action":"push","remote":"origin","confirm":bare});
    act(push.clone()).unwrap();
    git(root, &["clone", "shared.git", "peer"]);
    let peer = root.join("peer");
    identity(&peer);
    fs::write(peer.join("received"), "from peer").unwrap();
    git(&peer, &["add", "received"]);
    git(&peer, &["commit", "-m", "Peer"]);
    git(&peer, &["branch", "pond"]);
    git(&peer, &["push", "origin", "main", "pond"]);
    assert!(act(push).is_err());
    let fetched = act(json!({"action":"fetch","remote":"origin"})).unwrap();
    assert_eq!(
        fetched["review"]["remotes"][0]["branches"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let peer_log =
        act(json!({"action":"status","logRef":"refs/remotes/origin/pond","limit":1})).unwrap();
    assert_eq!(peer_log["history"][0]["subject"], "Peer");
    assert_eq!(peer_log["log_ref"], "refs/remotes/origin/pond");
    assert_eq!(peer_log["history"].as_array().unwrap().len(), 1);
    assert_eq!(peer_log["has_more"], true);
    let inspected = act(
        json!({"action":"inspect","logRef":"refs/remotes/origin/pond",
        "id":peer_log["history"][0]["id"],"file":"received"}),
    )
    .unwrap();
    assert!(
        inspected["inspection"]["patch"]
            .as_str()
            .unwrap()
            .contains("+from peer")
    );
    assert!(
        act(json!({"action":"inspect","logRef":"refs/heads/main",
        "id":peer_log["history"][0]["id"]}))
        .is_err()
    );
    let pull = act(json!({"action":"pull","remote":"origin"})).unwrap();
    assert_eq!(pull["preview"]["fast_forward"], true);
    assert!(!dir.join("received").exists());
    let tip = pull["preview"]["target"].clone();
    act(json!({"action":"merge","remote":"origin","name":"main","target":tip,"choices":{}}))
        .unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("received")).unwrap(),
        "from peer"
    );
    act(json!({"action":"track","remote":"origin","name":"pond","target":tip})).unwrap();
    assert_eq!(
        git(&dir, &["rev-parse", "--abbrev-ref", "@{u}"]).trim(),
        "origin/pond"
    );
    git(&peer, &["switch", "pond"]);
    fs::write(peer.join("received"), "peer pond\n").unwrap();
    git(&peer, &["commit", "-am", "Peer pond"]);
    git(&peer, &["push", "origin", "pond"]);
    fs::write(dir.join("received"), "local pond\n").unwrap();
    git(&dir, &["commit", "-am", "Local pond"]);
    let pull = act(json!({"action":"pull","remote":"origin"})).unwrap();
    assert_eq!(pull["source_remote"], "origin");
    assert_eq!(pull["preview"]["conflicts"][0]["path"], "received");
    let mut finish = json!({
        "action":"merge","remote":"origin","name":"pond","target":tip,
        "choices":{"received":{"destination":"received","edits":["shared pond\n"]}}
    });
    assert!(act(finish.clone()).is_err());
    finish["target"] = pull["preview"]["target"].clone();
    act(finish).unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("received")).unwrap(),
        "shared pond\n"
    );
    assert_eq!(
        git(&dir, &["log", "-1", "--format=%P"])
            .split_whitespace()
            .count(),
        2
    );
    act(json!({"action":"remove_remote","remote":"origin","confirm":"origin"})).unwrap();
    assert_eq!(status()["remotes"], json!([]));
    assert_eq!(git(&bare, &["rev-parse", "main"]).trim(), tip);
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
}

use blockloom_app::{AppHandle, Backend};
use blockloom_core::project;
use serde_json::{Value, json};
use std::{env, process::Command, time::Duration};

#[test]
fn actor_block_survives_reopen() -> anyhow::Result<()> {
    // Only the child starts Blockloom. Its registry and project live under the same tempdir.
    const CHILD: &str = "BLOCKLOOM_GPUI_TEST_CHILD";
    if env::var_os(CHILD).is_none() {
        let root = tempfile::tempdir()?;
        let mut child = Command::new(env::current_exe()?);
        child.env_clear();
        for key in ["PATH", "LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH", "SystemRoot"] {
            if let Some(value) = env::var_os(key) {
                child.env(key, value);
            }
        }
        let status = child
            .args(["--exact", "actor_block_survives_reopen", "--nocapture"])
            .current_dir(root.path())
            .env(CHILD, "1")
            .env("HOME", root.path())
            .env("BLOCKLOOM_DATA_DIR", root.path().join("data"))
            .status()?;
        anyhow::ensure!(
            status.success(),
            "isolated backend test exited with {status}"
        );
        // An exact filter matching zero tests also exits successfully.
        assert!(project::is_project_dir(
            &root.path().join("projects/Bounce")
        ));
        return Ok(());
    }

    let root = std::path::PathBuf::from(env::var_os("HOME").expect("isolated home"));
    assert_eq!(root.canonicalize()?, env::current_dir()?.canonicalize()?);
    assert_eq!(project::data_dir(), root.join("data/blockloom"));
    let projects = root.join("projects");
    let backend = Backend::start(AppHandle::new(|_| {}));
    backend.save_when_idle(Duration::from_secs(10));
    let dispatch = |cmd, args| {
        backend
            .dispatch(cmd, args)
            .unwrap_or_else(|e| panic!("{cmd}: {e}"))
    };
    dispatch(
        "create_project",
        json!({"name": "Bounce", "location": projects, "mode": "TwoD"}),
    );
    let actor = dispatch("add_actor", json!({"name": "Ball", "shape": "Circle"}));
    dispatch("select_actor", json!({"actorId": actor}));
    let strand = dispatch(
        "add_strand",
        json!({
            "x": 40, "y": 60, "instruction": {"type": "WhenStarted"}
        }),
    );
    let path = json!([{"index": 1, "slot": null}]);
    dispatch(
        "add_instruction",
        json!({
            "strandId": strand, "path": path,
            "instruction": {"type": "Move", "steps": {"kind": "Number", "value": 10}}
        }),
    );
    dispatch(
        "edit_value_field",
        json!({
            "location": {
                "kind": "Field", "strand_id": strand, "index": path,
                "field_id": "MoveSteps", "path": []
            },
            "text": "37"
        }),
    );
    dispatch("save_project", json!({}));
    backend.shutdown();
    drop(backend);

    let reopened = Backend::start(AppHandle::new(|_| {}));
    reopened
        .dispatch("open_project", json!({"path": projects.join("Bounce")}))
        .expect("open saved project");
    let message: Value =
        serde_json::from_str(&reopened.frontend_state().expect("frontend snapshot"))?;
    reopened.shutdown();

    let ball = message["full"]["project"]["actors"]
        .as_array()
        .expect("actors")
        .iter()
        .find(|a| a["id"] == actor)
        .expect("saved Ball actor");
    let script = ball["strands"]
        .as_array()
        .expect("strands")
        .iter()
        .find(|s| s["id"] == strand)
        .expect("saved startup strand");
    let movement = &script["instructions"][1];
    assert_eq!(movement["type"], "Move");
    assert_eq!(movement["steps"]["value"].as_f64(), Some(37.0));
    Ok(())
}

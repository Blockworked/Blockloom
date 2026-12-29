use blockloom_app::{AppHandle, Backend};
use blockloom_core::simulation::{Graph, Preset};
use serde_json::{Value, json};

#[test]
fn simulation_edits_are_checked_before_save_and_undo() {
    let root = std::env::temp_dir().join(format!("loom-simulation-{}", uuid::Uuid::new_v4()));
    // This integration test runs alone in its process.
    unsafe { std::env::set_var("BLOCKLOOM_DATA_DIR", root.join("data")) };
    let backend = Backend::start(AppHandle::new(|_| {}));
    backend
        .dispatch(
            "create_project",
            json!({"name":"Glow","mode":"TwoD","location":root.join("projects")}),
        )
        .unwrap();
    let state = || backend.dispatch("get_state", json!({})).unwrap();
    let before = state();
    let check = |args| backend.dispatch("check_simulation", args);
    let preview = check(json!({"preset":"Ink"})).unwrap();
    assert_eq!(preview["simulation"], json!(Graph::preset(Preset::Ink)));
    assert_eq!(preview["budget"]["dispatches"], 2);
    assert_eq!(preview["first_step_cpu"].as_array().unwrap().len(), 16);
    assert!(check(json!({})).is_err());
    assert!(check(json!({"preset": "Ink", "simulation":preview["simulation"]})).is_err());
    let mut edit = json!({
        "simulation":Graph::preset(Preset::Ink),
        "expected":null,
        "scene":before["project"]["active_scene"],
        "path":before["project_path"],
    });
    let write = |v: &Value| backend.dispatch("set_simulation", v.clone());
    let mut bad = edit.clone();
    bad["simulation"]["output"] = json!(0);
    assert!(write(&bad).is_err());
    bad = edit.clone();
    bad["path"] = json!("different project");
    assert!(write(&bad).is_err());
    write(&edit).unwrap();
    assert_eq!(state()["project"]["simulation"], edit["simulation"]);
    assert_eq!(check(json!({})).unwrap(), preview);
    assert!(write(&edit).is_err());
    backend.dispatch("undo", json!({})).unwrap();
    assert!(state()["project"]["simulation"].is_null());
    backend.dispatch("redo", json!({})).unwrap();
    let disk = || {
        blockloom_core::project::read_project_dir(&root.join("projects/Glow"))
            .unwrap()
            .simulation
    };
    assert_eq!(disk(), Some(Graph::preset(Preset::Ink)));
    edit["expected"] = edit["simulation"].take();
    write(&edit).unwrap();
    assert!(disk().is_none());
    drop(backend);
    std::fs::remove_dir_all(root).unwrap();
}

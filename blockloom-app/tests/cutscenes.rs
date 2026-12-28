use blockloom_app::{AppHandle, Backend};
use serde_json::{Value, json};

#[test]
fn a_cutscene_is_made_renamed_and_removed_in_undo_steps() {
    let root = std::env::temp_dir().join(format!("blockloom-cutscenes-{}", uuid::Uuid::new_v4()));
    unsafe {
        std::env::set_var("BLOCKLOOM_DATA_DIR", root.join("data"));
    }
    let backend = Backend::start(AppHandle::new(|_| {}));
    let invoke = |cmd: &str, args: Value| backend.dispatch(cmd, args).unwrap();
    let refuse = |cmd: &str, args: Value| backend.dispatch(cmd, args).unwrap_err();
    refuse("set_cutscene", json!({"cutscene": {"name": "Early"}}));
    invoke(
        "create_project",
        json!({"name": "Reels", "mode": "ThreeD", "location": root.join("projects")}),
    );
    let reels = || invoke("get_state", json!({}))["project"]["world"]["cutscenes"].clone();
    let names = || -> Vec<String> {
        let reels = reels();
        let reels = reels.as_array().into_iter().flatten();
        reels
            .map(|r| r["name"].as_str().unwrap().to_owned())
            .collect()
    };

    let kept = invoke(
        "set_cutscene",
        json!({"cutscene": {
            "name": " Opener ",
            "shots": [{"dur": 2, "path": [{"at": 0, "pos": [0, 2, 8], "look": [0, 1, 0]}]}],
        }}),
    );
    assert_eq!(kept, "Opener");
    // The name is taken, whichever way it is spelled.
    refuse("set_cutscene", json!({"cutscene": {"name": "OPENER"}}));
    invoke(
        "set_cutscene",
        json!({"name": "opener", "cutscene": {"name": "Prologue"}}),
    );
    assert_eq!(names(), ["Prologue"]);
    refuse(
        "set_cutscene",
        json!({"name": "Opener", "cutscene": {"name": "Opener"}}),
    );

    // Looking at a reel is no edit.
    invoke(
        "show_cutscene",
        json!({"view": {"name": "Prologue", "time": 1}}),
    );
    refuse("show_cutscene", json!({"view": "Prologue"}));
    invoke("undo", json!({}));
    assert_eq!(names(), ["Opener"]);
    assert_eq!(reels()[0]["shots"][0]["dur"], 2.0);
    invoke("redo", json!({}));
    invoke("remove_cutscene", json!({"name": "Prologue"}));
    assert!(names().is_empty());
    refuse("remove_cutscene", json!({"name": "Prologue"}));
    invoke("undo", json!({}));
    assert_eq!(names(), ["Prologue"]);

    // A shot follows its actor's new name, and it all reaches the file.
    let actor = invoke("add_actor", json!({"shape": "Sphere", "name": "Crane"}));
    invoke(
        "set_cutscene",
        json!({"name": "Prologue", "cutscene": {
            "name": "Prologue", "shots": [{"camera": "crane"}],
        }}),
    );
    invoke("rename_actor", json!({"actorId": actor, "name": "Dolly"}));
    invoke("save_project", json!({}));
    let state = invoke("get_state", json!({}));
    let dir = std::path::PathBuf::from(state["project_path"].as_str().unwrap());
    let saved = blockloom_core::project::read_project_dir(&dir).unwrap();
    assert_eq!(saved.world.cutscenes[0].shots[0].camera, "Dolly");
    drop(backend);
    let _ = std::fs::remove_dir_all(root);
}

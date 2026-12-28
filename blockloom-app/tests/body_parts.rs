//! Naming a model's body parts through the command the editors use, and the
//! warning a wrong name gets.

use blockloom_app::{AppHandle, Backend};
use serde_json::{Value, json};

#[test]
fn a_models_body_parts_are_found_and_a_wrong_bone_is_a_problem() {
    let data = tempfile::tempdir().unwrap();
    unsafe {
        std::env::set_var("BLOCKLOOM_DATA_DIR", data.path());
    }
    let backend = Backend::start(AppHandle::new(|_| {}));
    let run = |command: &str, args: Value| {
        backend
            .dispatch(command, args.clone())
            .unwrap_or_else(|e| panic!("{command} {args}: {e}"))
    };
    let at = json!({"name": "Runner", "location": data.path(), "mode": "ThreeD",
        "sample": "third-person"});
    run("create_project", at);
    let player = || {
        let project = run("get_state", json!({}))["project"].take();
        let actors = project["actors"].as_array().unwrap().clone();
        let found = actors.into_iter().find(|a| a["name"] == "Player");
        found.expect("the sample's player")
    };
    let animation = || {
        let parts = player()["components"].take();
        let parts = parts.as_array().unwrap().clone();
        let found = parts.into_iter().find(|c| c["component"] == "Animation");
        found.unwrap()["animation"].take()
    };
    let warnings = || -> Vec<String> {
        let all = run("problems", json!({}));
        let lines = all.as_array().unwrap().iter();
        lines
            .filter(|p| p["source"] == "project")
            .map(|p| p["message"].as_str().unwrap().to_owned())
            .collect()
    };
    let id = player()["id"].take();
    let before = animation();
    assert!(before["ik"].get("left_hand").is_none());
    let found = run("name_body_parts", json!({"actorId": id}));
    // The sample already names its head, hips and feet, and has no eyes.
    assert_eq!(found["named"], 2, "{found}");
    assert_eq!(found["parts"]["right hand"], "RightHand");
    assert_eq!(found["problems"], json!([]));
    let named = animation();
    assert_eq!(named["ik"]["left_hand"], "LeftHand");
    assert_eq!(named["ik"]["feet"], before["ik"]["feet"]);
    assert_eq!(warnings(), [""; 0]);
    // Nothing new to find is no edit.
    assert_eq!(run("name_body_parts", json!({"actorId": id}))["named"], 0);
    run("undo", json!({}));
    assert_eq!(animation(), before);

    let mut wrong = named;
    wrong["ik"]["left_hand"] = json!("Paw");
    let component = json!({"component": "Animation", "animation": wrong});
    run(
        "set_actor_component",
        json!({"actorId": id, "name": "Animation", "component": component}),
    );
    let said = warnings();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("Player") && said[0].contains("Paw") && said[0].contains("left hand"),
        "{said:?}"
    );
    backend.shutdown();
}

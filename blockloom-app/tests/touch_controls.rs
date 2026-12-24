//! What an author sets on touch controls, through the commands the editors
//! use: art on an action, a control of the game's own, and its warnings.

use blockloom_app::{AppHandle, Backend};
use serde_json::{Value, json};

#[test]
fn an_author_dresses_an_action_and_places_a_control() {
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
    run(
        "create_project",
        json!({"name": "Thumbs", "location": data.path(), "mode": "TwoD"}),
    );
    let project = || run("get_state", json!({}))["project"].take();
    let warnings = || -> Vec<String> {
        let all = run("problems", json!({}));
        let touch = all.as_array().unwrap().iter();
        touch
            .filter(|p| p["message"].to_string().to_lowercase().contains("touch"))
            .map(|p| p["message"].as_str().unwrap().to_owned())
            .collect()
    };
    run("create_input_action", json!({"name": "Hop"}));
    let actions = project()["settings"]["input"]["actions"].take();
    let actions = actions.as_array().unwrap();
    let index = actions.iter().position(|a| a["name"] == "Hop").unwrap();
    let set = |field: &str, value: &str| {
        let path = format!("input.actions.{index}.{field}");
        run(
            "set_property",
            json!({"target": "settings", "path": path, "value": value}),
        );
    };
    assert_eq!(warnings(), [""; 0]);
    set("touch_image", "assets/hop.png");
    set("touch_label", "Leap");
    let said = warnings();
    assert!(said.len() == 1 && said[0].contains("Hop"), "{said:?}");
    let assets = data.path().join("Thumbs/assets");
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join("hop.png"), b"png").unwrap();
    assert_eq!(warnings(), [""; 0]);

    let hold = |action: &str| {
        let touch = json!({"control": "Hold", "action": action, "touch_only": true});
        let widget = json!({"element": {"id": "hop", "kind": "Panel"}, "touch": touch});
        run("set_interface", json!({"document": {"widgets": [widget]}}));
    };
    hold("Hopp");
    let said = warnings();
    assert!(said.len() == 1 && said[0].contains("Hopp"), "{said:?}");
    hold("Hop");
    assert_eq!(warnings(), [""; 0]);

    // The control and its picture follow a rename.
    run(
        "rename_input_action",
        json!({"oldName": "Hop", "newName": "Bounce"}),
    );
    let now = project();
    let widget = &now["world"]["interface"];
    assert!(widget.to_string().contains("\"Bounce\""), "{widget}");
    let action = &now["settings"]["input"]["actions"][index];
    assert_eq!(action["touch_image"], "assets/hop.png");
    assert_eq!(action["touch_label"], "Leap");
    assert_eq!(warnings(), [""; 0]);
}

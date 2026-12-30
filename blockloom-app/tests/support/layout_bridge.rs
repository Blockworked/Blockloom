//! Compare a local layout approval with ordinary authoring through the private test bridge.
use super::*;
use blockloom_core::project;
use std::path::Path;

pub(super) fn exercise(backend: &Backend, host: &mut Host, bridge: &mut Bridge, studio: &str) {
    let route = json!({"studio_id":studio});
    bridge.ok(
        "get_skill",
        json!({"studio_id":studio,"name":"blockloom-basics"}),
    );
    let proposal = backend
        .dispatch("layout_preview", json!({"name":"Garden"}))
        .unwrap();
    let token = proposal["token"].as_str().unwrap();
    let blocked = bridge.error(
        "run_commands",
        json!({
            "studio_id":studio,"commands":[format!("layout-apply token={token}")]
        }),
    );
    assert!(blocked.contains("isn't allowed"), "{blocked}");
    assert!(bridge.ok("get_studio_state", route.clone())["project"].is_null());
    let applied = backend
        .dispatch("layout_apply", json!({"token":token}))
        .unwrap();
    let dir = Path::new(applied["path"].as_str().unwrap());
    let current = bridge.ok("get_studio_state", route.clone());
    let revision = current["revision"].as_u64().unwrap();
    let layout = backend.dispatch("layout_analyze", json!({})).unwrap();
    let floor = layout["report"]["actor_ids"]["orchard floor"]
        .as_str()
        .unwrap();
    let inspect = json!({"studio_id":studio,"actor_id":floor});
    assert_eq!(
        bridge.ok("inspect_actor", inspect.clone())["name"],
        "orchard floor"
    );

    let rename = format!("rename-actor actorId={floor} name=\"North courtyard\"");
    let color =
        format!("set-property target=actor:{floor}/Look path=visual.color value=\"#306852\"");
    let mut edit =
        json!({"studio_id":studio, "expected_revision":revision, "commands":[rename,color]});
    host.request(&json!({"op":"set","access":"read"})).unwrap();
    let denied = bridge.error("run_commands", edit.clone());
    assert!(denied.contains("access"), "{denied}");
    host.request(&json!({"op":"set","access":"edit"})).unwrap();
    edit["expected_revision"] = json!(revision + 1);
    assert!(
        bridge
            .error("run_commands", edit.clone())
            .contains("revision")
    );
    let failed = bridge.error(
        "run_commands",
        json!({
            "studio_id":studio, "expected_revision":revision,
            "commands":[rename,"rename-scene sceneId=missing name=Nowhere"]
        }),
    );
    assert!(failed.contains("rolled back"), "{failed}");
    assert_eq!(
        bridge.ok("inspect_actor", inspect.clone())["name"],
        "orchard floor"
    );
    assert_eq!(
        project::read_project_dir(dir)
            .unwrap()
            .actor(floor)
            .unwrap()
            .name,
        "orchard floor"
    );

    edit["expected_revision"] = bridge.ok("get_studio_state", route.clone())["revision"].clone();
    let result = bridge.ok("run_commands", edit);
    assert_eq!(result["applied"], 2);
    assert_eq!(result["undo_steps"], 1);
    bridge.ok("undo", route.clone());
    assert_eq!(
        bridge.ok("inspect_actor", inspect.clone())["name"],
        "orchard floor"
    );
    bridge.ok("redo", route.clone());
    bridge.ok("save_project", route.clone());
    let problems = bridge.ok("get_problems", route.clone());
    assert!(
        !problems
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["severity"] == "error"),
        "{problems}"
    );
    backend.dispatch("close_project", json!({})).unwrap();
    backend
        .dispatch("open_project", json!({"path":dir}))
        .unwrap();
    assert_eq!(
        bridge.ok("inspect_actor", inspect)["name"],
        "North courtyard"
    );
    let review = backend
        .dispatch("layout_preview", json!({"name":"New courtyard"}))
        .unwrap();
    assert!(review["token"].is_string(), "{review}");
    assert_eq!(review["report"]["actor_ids"]["North courtyard"], floor);
    backend
        .dispatch("layout_cancel", json!({"token":review["token"]}))
        .unwrap();
    assert_eq!(
        project::read_project_dir(dir)
            .unwrap()
            .actor(floor)
            .unwrap()
            .visual()
            .unwrap()
            .color(),
        Some("#306852")
    );
    backend.dispatch("close_project", json!({})).unwrap();
}

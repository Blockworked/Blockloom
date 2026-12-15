use super::{model::*, tagged};
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path};

#[test]
fn folder_preview_uses_manifest_id_and_rechecks_permissions_before_a_write() {
    let folder = Path::new("project");
    let first = Request::add(folder, "path:my package", "stale.id").unwrap();
    let path = folder.join("my package").display().to_string();
    assert_eq!(first.command(), ("plugin_inspect", json!({"path":path})));
    let manifest = json!({
        "id":"com.example.health","source":format!("path:{path}"),"version":"1.2.0","capabilities":[]
    });
    let preview = inspected(folder, path.clone(), manifest.clone(), None).unwrap();
    let (name, mut args) = preview.command();
    assert_eq!(name, "plugin_install");
    assert_eq!(args["id"], "com.example.health");
    assert_eq!(args["source"], "path:my package");
    assert_eq!(args["dryRun"], true);
    let Request::Preview(change) = preview else {
        panic!("missing preview")
    };
    let verify = Request::confirm(change);
    assert_eq!(verify.command(), first.command());
    let Request::Inspect { confirm, .. } = verify else {
        panic!("missing verification")
    };
    let mut changed = manifest.clone();
    changed["capabilities"] = json!(["native-execution"]);
    assert!(inspected(folder, path.clone(), changed, confirm.clone()).is_err());
    assert!(inspected(folder, path.clone(), Value::Null, confirm.clone()).is_err());
    let apply = inspected(folder, path, manifest, confirm).unwrap();
    args["dryRun"] = false.into();
    assert_eq!(apply.command(), (name, args));
}

#[test]
fn nonlocal_sources_require_a_plugin_id_and_always_start_as_previews() {
    let folder = Path::new("project");
    for source in [
        "",
        "archive:file.zip",
        "git:https://example.test/plugin#rev",
        "registry:team",
    ] {
        assert!(Request::add(folder, source, "  ").is_err());
        let request = Request::add(folder, source, "  com.example.team ").unwrap();
        assert_eq!(
            request.command(),
            (
                "plugin_install",
                json!({"id":"com.example.team","source":source,"dryRun":true})
            )
        );
    }
    assert!(Request::add(folder, "path:", "com.example.team").is_err());
}

#[test]
fn preview_and_apply_target_the_same_dependency_set() {
    let id = "com.example.health";
    for (change, name, args) in [
        (Change::Remove(id.into()), "plugin_remove", json!({"id":id})),
        (
            Change::Update(Some(id.into())),
            "plugin_update",
            json!({"ids":[id]}),
        ),
        (Change::Update(None), "plugin_update", json!({"ids":[]})),
        (Change::Sync, "plugin_sync", json!({})),
    ] {
        let mut expected = args;
        expected["dryRun"] = true.into();
        assert_eq!(
            Request::Preview(change.clone()).command(),
            (name, expected.clone())
        );
        expected["dryRun"] = false.into();
        assert_eq!(Request::confirm(change).command(), (name, expected));
    }
    assert_eq!(
        Request::confirm(Change::Undo).command(),
        ("plugin_rollback", json!({}))
    );
}

#[test]
fn replies_cannot_cross_reopened_dialogs() {
    let mut old = HashMap::new();
    let mut active = HashMap::new();
    let (_, first) = tagged(&mut old, Request::List);
    let (_, second) = tagged(&mut active, Request::List);
    let token = |args: &Value| args["_plugins"].as_u64().unwrap();
    assert!(active.remove(&token(&first)).is_none());
    assert!(matches!(
        active.remove(&token(&second)),
        Some(Request::List)
    ));
    assert!(active.remove(&token(&second)).is_none());
}

#[test]
fn diagnostics_keep_both_sides_and_report_the_slowest_operation_and_counters() {
    let data = json!({
        "editor":{"plugins":{"demo":{"totalMs":13.5,"errors":2,
            "calls":{"slow":{"maxMs":7.12,"count":3},"fast":{"maxMs":1.0,"count":5}},
            "counters":{"frames":11}
        }}},
        "runtime":{"plugins":{"demo":{"totalMs":0.1,"errors":0}}}
    });
    let output = diagnostics(&data);
    assert_eq!(output.len(), 2);
    assert!(
        output[0].contains("Editor")
            && output[0].contains("slow   7.12 ms")
            && !output[0].contains("fast")
    );
    assert!(output[0].contains("2 errors") && output[0].contains("frames   11"));
    assert!(output[1].contains("Game") && output[1].contains("0.1 ms"));
    assert!(diagnostics(&Value::Null).is_empty());
}

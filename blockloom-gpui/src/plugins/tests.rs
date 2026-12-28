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
fn catalog_request_maps_responses_and_filters_items() {
    assert_eq!(
        Request::Catalog("voxel tools".into()).command(),
        ("plugin_catalog", json!({"q": "voxel tools"}))
    );
    let response = json!({
        "source": "https://plugins.blockworked.com/index.json",
        "offline": true,
        "items": [
            {
                "id": "com.example.voxel",
                "name": "Voxel Tools",
                "version": "1.2.0",
                "description": "Build with cubes",
                "license": "MIT",
                "tier": "portable",
                "capabilities": ["project-storage"],
                "categories": ["Building"],
                "publisher": {"name": "Example", "id": "example"},
                "installed": null,
                "updateAvailable": false,
                "compatible": true,
                "support": {"available": true}
            },
            {
                "id": "com.example.sound",
                "name": "Sound Kit",
                "description": "Audio helpers",
                "tier": "declarative",
                "capabilities": [],
                "publisher": {"name": "Other"},
                "installed": "1.0.0",
                "updateAvailable": true,
                "support": {"kind": "unsupported", "reason": "Needs native audio"}
            },
            {"name": "Missing id"},
            "not an object"
        ],
        "registries": ["blockworked"]
    });
    let catalog = Catalog::parse(&response);
    assert!(catalog.loaded && catalog.offline);
    assert_eq!(catalog.source, "https://plugins.blockworked.com/index.json");
    assert_eq!(catalog.items.len(), 2);
    assert_eq!(catalog.registries.len(), 1);
    assert!(catalog.find("com.example.voxel").is_some());
    assert!(catalog.find("missing").is_none());
    assert_eq!(catalog.matching("").len(), 2);
    assert_eq!(catalog.matching("EXAMPLE").len(), 2);
    let found = catalog.matching("cubes");
    assert_eq!(found.len(), 1);
    assert_eq!(text(&found[0]["id"]), "com.example.voxel");
    assert!(catalog.matching("nothing here").is_empty());

    let voxel = catalog.find("com.example.voxel").unwrap();
    assert_eq!(catalog_installed(voxel), None);
    assert!(!catalog_update_available(voxel));
    assert!(catalog_supported(voxel));
    assert_eq!(catalog_publisher(voxel), "Example");
    assert_eq!(
        catalog_permissions_summary(voxel),
        "Permissions: project-storage"
    );
    assert_eq!(catalog_tier("declarative"), "Declarative, no code");
    assert_eq!(catalog_tier("portable"), "Portable sandboxed module");
    assert_eq!(catalog_tier("native"), "Native code on this computer");
    assert_eq!(catalog_tier("adapter"), "Engine plugin built into runtime");

    let sound = catalog.find("com.example.sound").unwrap();
    assert_eq!(catalog_installed(sound), Some("1.0.0"));
    assert!(catalog_update_available(sound));
    assert!(!catalog_supported(sound));
    assert_eq!(catalog_support_reason(sound), "Needs native audio");
    assert!(!catalog_supported(
        &json!({"support": {"available": false}})
    ));
    assert!(!catalog_supported(
        &json!({"compatible": false, "support": {"kind": "native"}})
    ));
    assert!(catalog_supported(&json!({"support": {"kind": "portable"}})));

    assert!(catalog_error("you are offline").starts_with("Offline:"));
    assert!(catalog_error("boom").contains("Could not load the plugin catalog"));
    assert!(catalog_notice(&catalog, "").unwrap().contains("Offline"));
    assert_eq!(
        catalog_notice(&catalog, "catalog error").as_deref(),
        Some("catalog error")
    );
}

#[test]
fn catalog_install_previews_and_applies_from_the_blockworked_registry() {
    assert!(catalog_install(" ").is_err());
    let change = catalog_install(" com.example.voxel ").unwrap();
    assert_eq!(
        Request::Preview(change.clone()).command(),
        (
            "plugin_install",
            json!({"id": "com.example.voxel", "source": "registry:blockworked", "dryRun": true})
        )
    );
    assert_eq!(
        Request::confirm(change).command(),
        (
            "plugin_install",
            json!({"id": "com.example.voxel", "source": "registry:blockworked", "dryRun": false})
        )
    );
}

#[test]
fn engine_plan_always_offers_a_build_action_or_a_specific_reason() {
    fn engine(runtime: &str, kit: Value, needs_trust: bool) -> Value {
        json!({
            "runtime": runtime,
            "kit": kit,
            "plugins": [{
                "plugin": "com.example.tally",
                "hash": "abc",
                "local": false,
                "needsTrust": needs_trust
            }]
        })
    }
    let ready = json!({
        "status": "ready",
        "kind": "kit",
        "path": "/kit",
        "version": "0.9.0",
        "rustc": "rustc 1.90.0"
    });
    let missing_kit = json!({
        "status": "missing",
        "kind": "kit",
        "reason": "No engine kit was found beside the editor: reinstall Blockloom."
    });
    let incompatible = json!({
        "status": "incompatible",
        "kind": "kit",
        "reason": "The engine kit was built for Blockloom 0.8.0, but this editor is 0.9.0."
    });
    let cases = [
        (
            "missing",
            engine("missing", ready.clone(), false),
            false,
            "",
        ),
        ("stale", engine("stale", ready.clone(), false), false, ""),
        (
            "current",
            engine("current", ready.clone(), false),
            false,
            "",
        ),
        (
            "untrusted",
            engine("missing", ready.clone(), true),
            false,
            "",
        ),
        (
            "kit missing",
            engine("missing", missing_kit.clone(), false),
            false,
            "",
        ),
        (
            "kit incompatible",
            engine("stale", incompatible.clone(), false),
            false,
            "",
        ),
        (
            "building",
            engine("missing", ready.clone(), false),
            true,
            "",
        ),
        (
            "failed",
            engine("missing", ready.clone(), false),
            false,
            "link failed: missing rlib",
        ),
        ("ready", engine("current", ready.clone(), false), false, ""),
    ];
    for (name, engine, building, error) in cases {
        let plan = engine_plan(&engine, building, error);
        assert!(
            plan.invariant_holds(),
            "{name}: warning without enabled build action or reason: {plan:?}"
        );
        match name {
            "missing" => {
                assert_eq!(
                    plan.warning.as_deref(),
                    Some("Build the project runtime before Play.")
                );
                assert_eq!(
                    plan.action,
                    EngineAction::Build {
                        label: "Build runtime"
                    }
                );
                assert!(plan.invariant_holds());
                assert_eq!(
                    plan.kit_summary.as_deref(),
                    Some("Engine kit / Blockloom 0.9.0 / rustc 1.90.0")
                );
            }
            "stale" => {
                assert_eq!(
                    plan.warning.as_deref(),
                    Some("Rebuild the project runtime before Play.")
                );
                assert_eq!(
                    plan.action,
                    EngineAction::Build {
                        label: "Rebuild runtime"
                    }
                );
            }
            "current" | "ready" => {
                assert!(plan.warning.is_none());
                assert_eq!(plan.action, EngineAction::UpToDate);
            }
            "untrusted" => {
                assert!(plan.warning.is_some());
                assert!(matches!(
                    &plan.action,
                    EngineAction::Blocked { reason, .. }
                        if reason.contains("Trust com.example.tally before building the project runtime.")
                ));
            }
            "kit missing" => {
                assert!(plan.warning.is_some());
                assert_eq!(
                    plan.kit_warning.as_deref(),
                    Some("No engine kit was found beside the editor: reinstall Blockloom.")
                );
                assert!(matches!(
                    &plan.action,
                    EngineAction::Blocked { reason, .. }
                        if reason.contains("No engine kit was found")
                ));
            }
            "kit incompatible" => {
                assert!(plan.warning.is_some());
                assert!(matches!(
                    &plan.action,
                    EngineAction::Blocked { reason, .. }
                        if reason.contains("built for Blockloom 0.8.0")
                ));
            }
            "building" => {
                assert!(plan.warning.is_none());
                assert!(matches!(plan.action, EngineAction::Building { .. }));
            }
            "failed" => {
                assert_eq!(plan.error.as_deref(), Some("link failed: missing rlib"));
                assert!(plan.warning.is_some());
                assert_eq!(plan.action, EngineAction::Build { label: "Retry" });
            }
            _ => unreachable!(),
        }
    }
    let player = json!({"status":"ready","kind":"prelinked","version":"0.9.0"});
    let plan = engine_plan(&engine("current", player.clone(), false), false, "");
    assert_eq!(plan.action, EngineAction::UpToDate);
    assert_eq!(
        plan.kit_summary.as_deref(),
        Some("Installed player / Blockloom 0.9.0")
    );
    let untrusted = engine_plan(&engine("missing", player, true), false, "");
    assert!(
        matches!(untrusted.action,EngineAction::Blocked { ref reason,.. } if reason.contains("Trust"))
    );
    assert!(!untrusted.warning.unwrap().contains("Build"));
    let source = json!({
        "runtime": "missing",
        "kit": {"status": "ready", "kind": "source"},
        "plugins": []
    });
    assert_eq!(
        engine_kit_summary(&source).as_deref(),
        Some("Engine source")
    );
}

#[test]
fn runtime_build_failure_keeps_the_first_error_until_retry() {
    let engine = json!({
        "runtime": "missing",
        "kit": {"status": "ready", "kind": "kit", "version": "0.9.0", "rustc": "rustc 1.90.0"},
        "plugins": [{"plugin": "com.example.tally", "needsTrust": false}]
    });
    let mut stored = String::new();
    keep_runtime_error(&mut stored, "link failed".into());
    keep_runtime_error(&mut stored, "second failure".into());
    assert_eq!(stored, "link failed");
    let failed = engine_plan(&engine, false, &stored);
    assert_eq!(failed.error.as_deref(), Some("link failed"));
    assert_eq!(failed.action, EngineAction::Build { label: "Retry" });
    // A refreshed listing keeps the stored error and Retry action.
    let refreshed = json!({
        "runtime": "stale",
        "kit": {"status": "ready", "kind": "kit", "version": "0.9.0", "rustc": "rustc 1.90.0"},
        "plugins": [{"plugin": "com.example.tally", "needsTrust": false}]
    });
    let after_refresh = engine_plan(&refreshed, false, &stored);
    assert_eq!(after_refresh.error.as_deref(), Some("link failed"));
    assert_eq!(after_refresh.action, EngineAction::Build { label: "Retry" });
    // Retry clears it before starting the build again.
    stored.clear();
    let retry = engine_plan(&engine, false, &stored);
    assert!(retry.error.is_none());
    assert_eq!(
        retry.action,
        EngineAction::Build {
            label: "Build runtime"
        }
    );
    assert_eq!(
        built_runtime(&json!({"binary": "/bin/runtime", "plugins": ["com.example.tally"]}))
            .unwrap(),
        "Built the project runtime with com.example.tally."
    );
    assert!(built_runtime(&json!({})).is_err());

    assert_eq!(
        Request::BuildRuntime.command(),
        ("start_build_project_runtime", json!({}))
    );
    assert_eq!(
        Request::RuntimeStatus(7).command(),
        ("project_runtime_build_status", json!({"id": 7}))
    );
    assert_eq!(
        runtime_progress(
            &json!({"id": 7, "state": "running", "step": "Compiling tally", "detail": "error"}),
            Some(7)
        )
        .unwrap(),
        RuntimeProgress::Running {
            id: 7,
            step: "Compiling tally".into(),
            detail: "error".into()
        }
    );
    assert_eq!(
        runtime_progress(&json!({"id": 8, "state": "running"}), Some(7)).unwrap_err(),
        "The runtime build status belongs to another job: refresh and try again."
    );
    assert_eq!(
        runtime_progress(
            &json!({"id": 7, "state": "failed", "error": "link failed"}),
            Some(7)
        )
        .unwrap(),
        RuntimeProgress::Failed("link failed".into())
    );
    assert_eq!(
        runtime_progress(
            &json!({"id": 7, "state": "complete", "binary": "/bin/runtime", "plugins": []}),
            Some(7)
        )
        .unwrap(),
        RuntimeProgress::Complete("Built the project runtime.".into())
    );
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

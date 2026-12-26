//! The worker rechecks selection and the source before editing the scene.
use super::{AssetKind, Command, Value, json, thumbnails};
use blockloom_app::Backend;
use blockloom_core::assets::kind_of;
use std::path::Path;

pub(super) fn button(kind: AssetKind, path: &str) -> Option<(&'static str, &'static str)> {
    match kind {
        AssetKind::Text if path.ends_with(".sfx.json") => Some(("Add sound block", "plus")),
        AssetKind::Prefab => Some(("Place in scene", "package")),
        AssetKind::Material => Some(("Use on selected actor", "palette")),
        AssetKind::Lighting => Some(("Use in open scene", "sun")),
        AssetKind::Environment => Some(("Use in open scene", "cloud")),
        _ => None,
    }
}

pub(super) fn command(state: &Value, path: &str) -> Result<Command, String> {
    let kind = kind_of(path);
    if state["running"] == true || state["paused"] == true {
        return Err("Stop playback before changing the scene.".into());
    }
    let mut args = json!({
        "path":path,"project":state["project_path"],"scene":state["project"]["active_scene"]
    });
    if kind == AssetKind::Material || path.ends_with(".sfx.json") {
        let actor = state["selected_actor"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(if kind == AssetKind::Material {
                "Select an actor before assigning a material."
            } else {
                "No actor selected: choose an actor for the sound block"
            })?;
        args["actorId"] = actor.into();
    }
    Ok(("_gpui_use_asset", args))
}

pub(crate) fn apply(backend: &Backend, args: Value) -> Result<Value, String> {
    let state = backend.dispatch("get_state", json!({}))?;
    let path = args["path"].as_str().ok_or("Select an asset first.")?;
    if command(&state, path)?.1 != args {
        return Err("Selection changed. Select the asset again.".into());
    }
    let root = state["project_path"]
        .as_str()
        .ok_or("Open a project first.")?;
    thumbnails::open_media(Path::new(root), path)
        .map_err(|_| "Cannot open that project file. Refresh Assets.")?;
    match kind_of(path) {
        AssetKind::Text if path.ends_with(".sfx.json") => backend.dispatch(
            "add_sound_block",
            json!({"path":path,"actorId":args["actorId"]}),
        ),
        AssetKind::Prefab => backend.dispatch("instantiate_prefab", json!({"path":path})),
        AssetKind::Material => backend.dispatch(
            "assign_material",
            json!({"path":path,"actorId":args["actorId"]}),
        ),
        AssetKind::Lighting => backend.dispatch(
            "set_scene_lighting_asset",
            json!({"path":path,"sceneId":args["scene"]}),
        ),
        AssetKind::Environment => backend.dispatch("assign_environment", json!({"path":path})),
        _ => Err("Select a prefab, material, lighting or environment asset.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::{Backend, apply, command, json};
    #[test]
    fn sound_family_attaches_to_the_intended_actor_and_undo_preserves_wavs() {
        const CHILD: &str = "BLOCKLOOM_SFX_ACTIONS_TEST";
        let Some(root) = std::env::var_os(CHILD) else {
            let tmp = tempfile::tempdir().unwrap();
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", std::thread::current().name().unwrap()])
                    .env(CHILD, tmp.path())
                    .env("HOME", tmp.path())
                    .env("BLOCKLOOM_DATA_DIR", tmp.path())
                    .status()
                    .unwrap()
                    .success()
            );
            return;
        };
        let backend = Backend::start(blockloom_app::AppHandle::new(|_| {}));
        let run = |cmd, args| backend.dispatch(cmd, args).unwrap();
        run(
            "create_project",
            json!({"name":"Sfx","location":std::path::Path::new(&root)}),
        );
        let actor = run("add_actor", json!({"name":"Coin","shape":"Rect"}));
        run("select_actor", json!({"actorId":actor}));
        let family = run(
            "bake_sound_effects",
            json!({"name":"Token","preset":"pickup","seed":42}),
        );
        let path = family["path"].as_str().unwrap();
        let sound = &family["sounds"][0];
        assert_eq!(run("check_sound_effects", json!({"path":path})), family);
        assert_eq!(family["recipe"]["duration_ms"], 250);
        let state = || run("get_state", json!({}));
        let command = command(&state(), path).unwrap().1;
        assert_eq!(command["actorId"], actor);
        let before = run("asset_used_by", json!({"path":sound}));
        assert_eq!(before, json!([]));
        run("add_actor", json!({"name":"Other","shape":"Rect"}));
        assert!(apply(&backend, command.clone()).is_err());
        run("select_actor", json!({"actorId":actor}));
        assert!(apply(&backend, command.clone()).unwrap().is_string());
        assert!(apply(&backend, command).is_err());
        assert_eq!(
            run("asset_used_by", json!({"path":sound}))[0]["actor"],
            "Coin"
        );
        run("undo", json!({}));
        assert_eq!(run("asset_used_by", json!({"path":sound})), before);
        assert_eq!(run("check_sound_effects", json!({"path":path})), family);
        run("redo", json!({}));
        assert_eq!(
            run("asset_used_by", json!({"path":sound}))[0]["actor"],
            "Coin"
        );
        backend.shutdown();
    }

    #[test]
    fn placing_selects_an_undoable_instance_and_rejects_a_stale_selection() {
        const CHILD: &str = "BLOCKLOOM_ASSET_ACTIONS_TEST";
        let Some(root) = std::env::var_os(CHILD) else {
            let tmp = tempfile::tempdir().unwrap();
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", std::thread::current().name().unwrap()])
                    .env(CHILD, tmp.path())
                    .env("HOME", tmp.path())
                    .env("BLOCKLOOM_DATA_DIR", tmp.path())
                    .status()
                    .unwrap()
                    .success()
            );
            return;
        };
        let backend = Backend::start(blockloom_app::AppHandle::new(|_| {}));
        let run = |cmd, args| backend.dispatch(cmd, args).unwrap();
        run(
            "create_project",
            json!({"name":"Tray","location":std::path::Path::new(&root)}),
        );
        let actor = run("add_actor", json!({"name":"Box","shape":"Rect"}));
        run("select_actor", json!({"actorId":actor}));
        let file = run("create_prefab", json!({"actorId":actor}));
        let state = || run("get_state", json!({}));
        let before = state();
        let count = |v: &serde_json::Value| v["project"]["actors"].as_array().unwrap().len();
        let material = command(&before, "assets/Green.blockmaterial").unwrap().1;
        assert_eq!(material["actorId"], actor);
        let place = command(&before, file.as_str().unwrap()).unwrap().1;
        let id = apply(&backend, place).unwrap();
        assert_eq!(state()["selected_actor"], id);
        assert_eq!(count(&state()), count(&before) + 1);
        assert!(
            apply(&backend, material)
                .unwrap_err()
                .contains("Selection changed")
        );
        run("undo", json!({}));
        assert_eq!(count(&state()), count(&before));
        assert!(command(&json!({"paused":true}), "sky.blockenv").is_err());
        assert!(command(&json!({}), "metal.blockmaterial").is_err());
        backend.shutdown();
    }
}

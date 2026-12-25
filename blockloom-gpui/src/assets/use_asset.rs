//! The worker rechecks selection and the source before editing the scene.
use super::{AssetKind, Command, Value, json, thumbnails};
use blockloom_app::Backend;
use blockloom_core::assets::kind_of;
use std::path::Path;

pub(super) fn button(kind: AssetKind) -> Option<(&'static str, &'static str)> {
    match kind {
        AssetKind::Prefab => Some(("Place in scene", "package")),
        AssetKind::Material => Some(("Use on selected actor", "palette")),
        AssetKind::Lighting => Some(("Use in open scene", "sun")),
        AssetKind::Environment => Some(("Use in open scene", "cloud")),
        AssetKind::Screen => Some(("Place in scene", "app-window")),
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
    if kind == AssetKind::Material {
        let actor = state["selected_actor"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("Select an actor before assigning a material.")?;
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
        AssetKind::Screen => {
            // At eye height in a 3D world, ready to drag to where it goes. One
            // the scene has already keeps its place.
            let drawn = state["project"]["world"]["screens"]
                .as_array()
                .is_some_and(|layers| layers.iter().any(|layer| layer["screen"] == path));
            let space = if state["project"]["world"]["mode"] == "ThreeD" {
                json!({"on":"World","position":[0.0,1.5,0.0],"width":1.2})
            } else {
                Value::Null
            };
            if !drawn {
                backend.dispatch("add_screen_layer", json!({"path":path,"space":space}))?;
            }
            backend.dispatch("select_screen", json!({"path":path}))
        }
        _ => Err("Select a prefab, material, lighting, environment or screen asset.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::{Backend, apply, command, json};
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

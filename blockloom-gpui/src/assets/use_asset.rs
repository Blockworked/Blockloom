//! The worker rechecks selection and the source before editing the scene.
use super::{AssetKind, Command, Value, json, thumbnails};
use blockloom_app::Backend;
use blockloom_core::{assets::kind_of, scene::Visual};
use std::{fs::File, io::BufReader, path::Path};

pub(super) fn button(kind: AssetKind, path: &str) -> Option<(&'static str, &'static str)> {
    match kind {
        AssetKind::Text if path.ends_with(".sfx.json") => Some(("Add sound block", "plus")),
        AssetKind::Prefab => Some(("Place in scene", "package")),
        AssetKind::Image => Some(("Use on selected actor", "image")),
        AssetKind::Model => Some(("Use on selected actor", "box")),
        AssetKind::Material => Some(("Use on selected actor", "palette")),
        AssetKind::Profile => Some(("Use on selected corridor", "route")),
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
    let sound = path.ends_with(".sfx.json");
    if sound
        || matches!(
            kind,
            AssetKind::Material | AssetKind::Image | AssetKind::Model | AssetKind::Profile
        )
    {
        let actor = state["selected_actor"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(if sound {
                "No actor selected: choose an actor for the sound block"
            } else {
                "No actor selected: select an actor before applying this asset."
            })?;
        args["actorId"] = actor.into();
        args["mode"] = state["project"]["world"]["mode"].clone();
    }
    Ok(("_gpui_use_asset", args))
}

fn image_look(
    file: File,
    path: &str,
    before: Option<Visual>,
    three: bool,
) -> Result<Visual, String> {
    let dimensions = image::ImageFormat::from_path(path)
        .ok()
        .map(|format| {
            image::ImageReader::with_format(BufReader::new(file), format).into_dimensions()
        })
        .transpose()
        .map_err(|_| "Cannot read this image: check the file or use a PNG.")?;
    if let Some(Visual::Tilemap { mut tilemap }) = before {
        if let Some((w, h)) = dimensions
            && (!w.is_multiple_of(tilemap.sheet_columns) || !h.is_multiple_of(tilemap.sheet_rows))
        {
            return Err(
                "Tile grid mismatch: choose an image that fits the sheet rows and columns.".into(),
            );
        }
        tilemap.tileset = path.into();
        return Ok(Visual::Tilemap { tilemap });
    }
    if three {
        return Err(
            "Images need a 2D actor or a tilemap: select a tilemap or open a 2D scene.".into(),
        );
    }
    let mut size = match before {
        Some(Visual::Rect { size, .. } | Visual::Image { size, .. }) => size,
        Some(Visual::Circle { radius, .. }) => [radius * 2.; 2],
        _ => [80.; 2],
    };
    // Match Studio's image aspect ratio without changing the actor's height.
    if let Some((w, h)) = dimensions {
        size[0] = (size[1] * w as f32 / h as f32).min(100_000.);
    }
    Ok(Visual::Image {
        path: path.into(),
        size,
    })
}

fn model_look(path: &str, before: Option<Visual>, three: bool) -> Result<Visual, String> {
    if !three {
        return Err("Models need a 3D actor: open a 3D scene.".into());
    }
    let (scale, tint) = match before {
        Some(Visual::Tilemap { .. }) => {
            return Err("Cannot replace a tilemap: select a 3D actor.".into());
        }
        Some(Visual::Model { scale, tint, .. }) => (scale, tint),
        _ => ([1.; 3], "#FFFFFF".into()),
    };
    Ok(Visual::Model {
        path: path.into(),
        scale,
        tint,
        animation: String::new(),
    })
}

pub(crate) fn apply(backend: &Backend, mut args: Value) -> Result<Value, String> {
    let original = args
        .as_object_mut()
        .and_then(|m| m.remove("originalVisual"));
    let state = backend.dispatch("get_state", json!({}))?;
    let path = args["path"].as_str().ok_or("Select an asset first.")?;
    if command(&state, path)?.1 != args {
        return Err("Selection changed. Select the asset again.".into());
    }
    let root = state["project_path"]
        .as_str()
        .ok_or("Open a project first.")?;
    let (file, _) = thumbnails::open_media(Path::new(root), path)
        .map_err(|_| "Cannot open that project file. Refresh Assets.")?;
    match kind_of(path) {
        AssetKind::Text if path.ends_with(".sfx.json") => backend.dispatch(
            "add_sound_block",
            json!({"path":path,"actorId":args["actorId"]}),
        ),
        AssetKind::Prefab => backend.dispatch("instantiate_prefab", json!({"path":path})),
        kind @ (AssetKind::Image | AssetKind::Model) => {
            let project = &state["project"];
            let parts = project["actors"]
                .as_array()
                .and_then(|actors| actors.iter().find(|actor| actor["id"] == args["actorId"]))
                .and_then(|actor| actor["components"].as_array())
                .ok_or("Actor missing: select an actor in the current scene.")?;
            if parts.iter().any(|c| c["component"] == "Terrain") {
                return Err("Terrain has its own surface: select an actor without terrain.".into());
            }
            let look = parts
                .iter()
                .find(|c| c["component"] == "Look")
                .map(|c| &c["visual"]);
            if original.as_ref().is_some_and(|v| look != Some(v)) {
                return Err("Actor changed: apply the saved artwork from Assets.".into());
            }
            if look.is_some_and(|v| v["path"] == path || v["tilemap"]["tileset"] == path) {
                return Ok(Value::Null);
            }
            let before = look
                .cloned()
                .map(serde_json::from_value)
                .transpose()
                .map_err(|e| e.to_string())?;
            let three = args["mode"] == "ThreeD";
            let visual = if kind == AssetKind::Image {
                image_look(file, path, before, three)?
            } else {
                model_look(path, before, three)?
            };
            backend.dispatch(
                "set_actor_visual",
                json!({"actorId":args["actorId"],"visual":visual}),
            )
        }
        AssetKind::Material => backend.dispatch(
            "assign_material",
            json!({"path":path,"actorId":args["actorId"]}),
        ),
        AssetKind::Profile => backend.dispatch(
            "use_corridor_profile",
            json!({"profile":path,"actorId":args["actorId"]}),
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
        _ => Err("Unsupported asset: select a visual, prefab, screen or scene asset.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::{Backend, File, Path, Visual, apply, command, image_look, json, model_look};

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

    fn project() -> Option<Backend> {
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
            return None;
        };
        let backend = Backend::start(blockloom_app::AppHandle::new(|_| {}));
        let run = |cmd, args| backend.dispatch(cmd, args).unwrap();
        run(
            "create_project",
            json!({"name":"Tray","location":std::path::Path::new(&root)}),
        );
        Some(backend)
    }

    #[test]
    fn placing_selects_an_undoable_instance_and_rejects_a_stale_selection() {
        let Some(backend) = project() else { return };
        let run = |cmd, args| backend.dispatch(cmd, args).unwrap();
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

    #[test]
    fn assigning_art_checks_selection_and_dimension_and_undo_restores_the_look() {
        let Some(backend) = project() else { return };
        let run = |cmd, args| backend.dispatch(cmd, args).unwrap();
        let state = || run("get_state", json!({}));
        let root = state()["project_path"].as_str().unwrap().to_owned();
        let root = Path::new(&root);
        image::RgbaImage::new(4, 2)
            .save(root.join("Sprite.png"))
            .unwrap();
        std::fs::write(
            root.join("Part.obj"),
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
        )
        .unwrap();
        let actor = run("add_actor", json!({"shape":"Circle"}));
        let look = || {
            let state = state();
            let actor = state["project"]["actors"]
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a["id"] == actor)
                .unwrap();
            let part = actor["components"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["component"] == "Look")
                .unwrap();
            part["visual"].clone()
        };
        let image = command(&state(), "Sprite.png").unwrap().1;
        run("add_actor", json!({"shape":"Rect"}));
        assert!(apply(&backend, image.clone()).is_err());
        run("select_actor", json!({"actorId":actor}));
        let model = command(&state(), "Part.obj").unwrap().1;
        assert!(apply(&backend, model).is_err());
        let circle = look();
        let mut new_art = image.clone();
        new_art["originalVisual"] = json!({"shape":"Rect"});
        assert!(
            apply(&backend, new_art.clone())
                .unwrap_err()
                .contains("Actor changed")
        );
        assert_eq!(look(), circle);
        new_art["originalVisual"] = circle.clone();
        apply(&backend, new_art).unwrap();
        assert_eq!(
            look(),
            json!({"shape":"Image","path":"Sprite.png","size":[120.0,60.0]})
        );
        apply(&backend, image.clone()).unwrap();
        run("undo", json!({}));
        assert_eq!(look(), circle);
        run("set_mode", json!({"mode":"ThreeD"}));
        let sphere = look();
        assert!(apply(&backend, image).is_err());
        let image = command(&state(), "Sprite.png").unwrap().1;
        assert!(apply(&backend, image).unwrap_err().contains("2D actor"));
        let model = command(&state(), "Part.obj").unwrap().1;
        apply(&backend, model).unwrap();
        assert_eq!(look()["path"], "Part.obj");
        run("undo", json!({}));
        assert_eq!(look(), sphere);
        backend.shutdown();
    }

    #[test]
    fn changing_a_sheet_keeps_painted_tiles_and_checks_the_grid() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Tiles.png");
        image::RgbaImage::new(4, 2).save(&path).unwrap();
        let sheet = |columns| Visual::Tilemap {
            tilemap: blockloom_core::material::Tilemap {
                tiles: vec![1, 2],
                width: 2,
                height: 1,
                sheet_columns: columns,
                sheet_rows: 2,
                ..Default::default()
            },
        };
        let set = |columns| {
            image_look(
                File::open(&path).unwrap(),
                "Tiles.png",
                Some(sheet(columns)),
                true,
            )
        };
        assert!(set(3).is_err());
        let Visual::Tilemap { tilemap } = set(2).unwrap() else {
            panic!()
        };
        assert_eq!(tilemap.tileset, "Tiles.png");
        assert_eq!(tilemap.tiles, [1, 2]);
        assert!(model_look("Hero.glb", Some(sheet(2)), true).is_err());
    }

    #[test]
    fn replacing_a_model_keeps_its_transform_and_tint_but_resets_the_clip() {
        let old = Visual::Model {
            path: "Old.glb".into(),
            scale: [1., 2., 3.],
            tint: "#88ccdd".into(),
            animation: "Walk".into(),
        };
        let look = model_look("New.glb", Some(old), true).unwrap();
        assert_eq!(
            look,
            Visual::Model {
                path: "New.glb".into(),
                scale: [1., 2., 3.],
                tint: "#88ccdd".into(),
                animation: String::new(),
            }
        );
    }
}

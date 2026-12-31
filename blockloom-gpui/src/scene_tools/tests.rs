use super::model::Sheet;
use blockloom_app::{AppHandle, Backend};
use blockloom_core::{project::Project, scene::Mode};
use serde_json::{Value, json};

fn fixture(mode: Mode) -> Value {
    let mut project = json!(Project::starter("Test", mode));
    project["actors"] = json!([{"id":"a","name":"Player","components":[]}]);
    json!({"project":project,"selected_actor":"a"})
}

fn edit(sheet: &mut Sheet, path: &str, value: &str) {
    for (i, page) in sheet.pages.iter().enumerate() {
        if let Some(j) = page.fields.iter().position(|f| f.path == path) {
            sheet.drafts[i][j] = value.into();
            return;
        }
    }
    panic!("missing {path}")
}

#[test]
fn scene_controls_map_to_real_properties_and_validate_before_submission() {
    for mode in [Mode::ThreeD, Mode::TwoD] {
        let state = fixture(mode);
        for id in ["editor.terrain", "editor.material", "editor.lighting"] {
            let sheet = Sheet::new(id, &state).unwrap();
            for page in &sheet.pages {
                for f in &page.fields {
                    assert!(
                        sheet.prepared().pointer(&f.path).is_some(),
                        "{id} {}",
                        f.path
                    );
                }
            }
            sheet.check(&state).unwrap();
            assert_eq!(sheet.data().unwrap(), sheet.source);
        }
    }
    let state = fixture(Mode::ThreeD);
    for (id, key, bad) in [
        ("editor.material", "/material/metallic", "NaN"),
        ("editor.material", "/material/albedo_texture", "../secret"),
        ("editor.material", "/material/emissive", "#00000G"),
        ("editor.lighting", "/shadows/cascades", "1.5"),
        ("editor.lighting", "/ray_tracing/samples", "-1"),
        ("editor.terrain", "/terrain/resolution", "444"),
    ] {
        let mut sheet = Sheet::new(id, &state).unwrap();
        edit(&mut sheet, key, bad);
        assert!(sheet.data().is_err(), "{key} accepted {bad}");
    }
}

#[test]
fn drafts_preserve_other_material_properties_and_reject_stale_targets() {
    let mut state = fixture(Mode::ThreeD);
    let mut component = Sheet::new("editor.material", &state).unwrap().source;
    component["source"] = json!({"source":{"path":"assets/metal.blockmaterial"}});
    state["project"]["actors"][0]["components"] = json!([component]);
    let mut sheet = Sheet::new("editor.material", &state).unwrap();
    assert!(sheet.command(sheet.data().unwrap()).is_none());
    edit(&mut sheet, "/material/metallic", "0.5");
    let (name, args) = sheet.command(sheet.data().unwrap()).unwrap();
    assert_eq!(name, "set_actor_component");
    assert_eq!(args["component"]["source"], component["source"]);
    assert_eq!(args["component"]["material"]["metallic"], 0.5);
    state["project"]["actors"][0]["components"][0]["material"]["roughness"] = 0.2.into();
    assert!(sheet.check(&state).is_err());
    let mut state = fixture(Mode::TwoD);
    let sheet = Sheet::new("editor.lighting", &state).unwrap();
    state["project"]["world"]["mode"] = "ThreeD".into();
    assert!(sheet.check(&state).is_err());
}

#[test]
fn asset_actions_only_use_their_own_options_and_protect_pending_edits() {
    use super::operations::Operation::*;
    let mut state = fixture(Mode::ThreeD);
    state["project"]["world"]["lighting"]["asset"] = "assets/day.blocklighting".into();
    let mut sheet = Sheet::new("editor.lighting", &state).unwrap();
    let page = sheet
        .pages
        .iter()
        .position(|p| p.actions.contains(&LinkLighting))
        .unwrap();
    edit(&mut sheet, "/_tool/path", "../other.blocklighting");
    let data = sheet.data().unwrap();
    assert_eq!(data, sheet.source);
    assert!(sheet.operation(page, LinkLighting, data.clone()).is_err());
    let (cmd, args) = sheet.operation(page, UnlinkLighting, data).unwrap();
    assert_eq!(cmd, "set_scene_lighting_asset");
    assert_eq!(args["path"], "");
    edit(&mut sheet, "/illuminance", "9876");
    assert!(
        sheet
            .operation(page, UnlinkLighting, sheet.data().unwrap())
            .is_err()
    );
}

#[test]
fn apply_undo_and_reopen_surface_terrain_and_lighting() {
    const CHILD: &str = "BLOCKLOOM_TEST_SCENE_TOOLS";
    let Some(dir) = std::env::var_os(CHILD) else {
        let temp = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, temp.path())
            .env("HOME", temp.path())
            .env("BLOCKLOOM_DATA_DIR", temp.path())
            .status()
            .unwrap();
        assert!(status.success());
        return;
    };
    let root = std::path::Path::new(&dir);
    let backend = Backend::start(AppHandle::new(|_| {}));
    let run = |name: &str, args: Value| {
        backend
            .dispatch(name, args)
            .unwrap_or_else(|e| panic!("{name}: {e}"))
    };
    run(
        "create_project",
        json!({"name":"Surface","mode":"ThreeD","location":root}),
    );
    run("add_actor", json!({"name":"Island","shape":"Cuboid"}));
    let state = || run("get_state", json!({}));
    let selected = state()["selected_actor"].clone();
    assert!(selected.is_string());
    for (id, key, text, expected) in [
        (
            "editor.material",
            "/material/roughness",
            "0.25",
            json!(0.25),
        ),
        ("editor.terrain", "/terrain/resolution", "513", json!(513)),
        (
            "editor.terrain",
            "/terrain/layers/0/name",
            "Sand",
            json!("Sand"),
        ),
        ("editor.lighting", "/illuminance", "4321", json!(4321.0)),
    ] {
        let sheet = || Sheet::new(id, &state()).unwrap();
        let mut form = sheet();
        let before = form.source.pointer(key).unwrap().clone();
        edit(&mut form, key, text);
        form.check(&state()).unwrap();
        let (cmd, args) = form.command(form.data().unwrap()).unwrap();
        run(cmd, args);
        assert_eq!(sheet().source.pointer(key).unwrap(), &expected);
        run("undo", json!({}));
        assert_eq!(sheet().source.pointer(key).unwrap(), &before);
        run("redo", json!({}));
    }
    use super::operations::Operation::*;
    let apply = |id: &str, op, path: &str| {
        let mut form = Sheet::new(id, &state()).unwrap();
        let i = form
            .pages
            .iter()
            .position(|p| p.actions.contains(&op))
            .unwrap();
        if !path.is_empty() {
            edit(&mut form, "/_tool/path", path);
        }
        let (cmd, args) = form.operation(i, op, form.data().unwrap()).unwrap();
        run(cmd, args)
    };
    let material = apply("editor.material", SaveMaterial, "");
    let path = material.as_str().unwrap();
    assert!(root.join("Surface").join(path).is_file());
    apply("editor.material", UnlinkMaterial, "");
    apply("editor.material", LinkMaterial, path);
    let linked = || Sheet::new("editor.material", &state()).unwrap();
    let mut local = linked();
    edit(&mut local, "/material/metallic", "0.75");
    edit(&mut local, "/material/roughness", "0.5");
    let (cmd, args) = local.command(local.data().unwrap()).unwrap();
    run(cmd, args);
    let change = |op| {
        let form = linked();
        let page = form
            .pages
            .iter()
            .position(|p| p.actions.contains(&ApplyMaterial))
            .unwrap();
        form.operation(page, op, form.data().unwrap()).unwrap()
    };
    let (name, stale) = change(ApplyMaterial);
    let key = linked().source["source"]["overrides"]
        .as_array()
        .unwrap()
        .iter()
        .position(|v| v == "roughness")
        .unwrap();
    let (cmd, args) = change(RevertField(key));
    super::dispatch(&backend, cmd, args).unwrap();
    assert_eq!(linked().source["material"]["roughness"], 0.25);
    assert_eq!(linked().source["material"]["metallic"], 0.75);
    assert!(super::dispatch(&backend, name, stale).is_err());
    let file = || blockloom_core::material_asset::read(&root.join("Surface"), path).unwrap();
    assert_ne!(file().metallic, 0.75);
    let (cmd, args) = change(ApplyMaterial);
    let before = file();
    let mut changed = before.clone();
    changed.roughness = 0.9;
    blockloom_core::material_asset::write(&root.join("Surface"), path, &changed).unwrap();
    assert!(super::dispatch(&backend, cmd, args.clone()).is_err());
    assert_eq!(file().roughness, 0.9);
    blockloom_core::material_asset::write(&root.join("Surface"), path, &before).unwrap();
    super::dispatch(&backend, cmd, args).unwrap();
    assert_eq!(file().metallic, 0.75);
    assert!(
        linked().source["source"]["overrides"]
            .as_array()
            .is_none_or(Vec::is_empty)
    );

    let day = "assets/day.blocklighting";
    std::fs::write(
        root.join("Surface").join(day),
        serde_json::to_vec(&state()["project"]["world"]["lighting"]).unwrap(),
    )
    .unwrap();
    apply("editor.lighting", LinkLighting, day);
    assert_eq!(state()["project"]["world"]["lighting"]["asset"], day);
    apply("editor.lighting", UnlinkLighting, "");
    assert_ne!(state()["project"]["world"]["lighting"]["asset"], day);
    apply("editor.terrain", AddLayer, "");
    let terrain = || Sheet::new("editor.terrain", &state()).unwrap().source["terrain"].take();
    assert_eq!(terrain()["layers"].as_array().unwrap().len(), 2);
    let map = root.join("Surface/assets/map.png");
    let image = image::ImageBuffer::<image::Luma<u16>, Vec<u16>>::from_fn(9, 9, |x, _| {
        image::Luma([(x * 5000) as u16])
    });
    image.save(map).unwrap();
    let original = state();
    let bake = json!({
        "project":original["project_path"], "scene":original["project"]["active_scene"],
        "actor":selected, "source":"assets/map.png","strength":4.
    });
    let run_bake = |args| super::dispatch(&backend, "_gpui_bake_normal", args);
    let mut stale = bake.clone();
    stale["actor"] = "wrong".into();
    assert!(run_bake(stale).is_err());
    let reply = run_bake(bake).unwrap();
    let preview = super::normals::unpack(&reply).unwrap();
    assert_eq!(preview.width(), preview.height());
    let saved = reply["path"].clone();
    assert_eq!(saved, "assets/map_n.png");
    let mut surface = Sheet::new("editor.material", &state()).unwrap();
    edit(&mut surface, "/_tool/height_image", "assets/map.png");
    edit(&mut surface, "/_tool/bump", "unfinished");
    assert_eq!(surface.data().unwrap(), surface.source);
    edit(
        &mut surface,
        "/material/normal_texture",
        saved.as_str().unwrap(),
    );
    let (cmd, args) = surface.command(surface.data().unwrap()).unwrap();
    run(cmd, args);
    run("undo", json!({}));
    assert_ne!(
        Sheet::new("editor.material", &state()).unwrap().source["material"]["normal_texture"],
        saved
    );
    assert!(root.join("Surface/assets/map_n.png").is_file());
    run("redo", json!({}));
    apply("editor.terrain", Import, "assets/map.png");
    assert!(!terrain()["heights"].as_str().unwrap().is_empty());
    apply("editor.terrain", Thermal, "");
    run("save_project", json!({}));
    run("close_project", json!({}));
    run("open_project", json!({"path":root.join("Surface")}));
    let mut reopened = state();
    reopened["selected_actor"] = selected;
    assert_eq!(
        Sheet::new("editor.terrain", &reopened).unwrap().source["terrain"]["layers"][0]["name"],
        "Sand"
    );
    assert_eq!(
        Sheet::new("editor.material", &reopened).unwrap().source["material"]["roughness"],
        0.25
    );
    assert_eq!(
        Sheet::new("editor.material", &reopened).unwrap().source["material"]["normal_texture"],
        saved
    );
    assert_eq!(
        reopened["project"]["world"]["lighting"]["illuminance"],
        4321.
    );
}

#[test]
fn finish_edits_keep_base_and_reset_without_residue() {
    let mut state = fixture(Mode::ThreeD);
    let mut sheet = Sheet::new("editor.material", &state).unwrap();
    edit(&mut sheet, "/_finishes/0/keep", "true");
    edit(&mut sheet, "/_finishes/0/middle", "#aaaaef");
    let saved = sheet.data().unwrap();
    assert_eq!(saved["material"]["finishes"][0]["middle"], "#aaaaef");
    state["project"]["actors"][0]["components"] = json!([saved]);
    let mut reopened = Sheet::new("editor.material", &state).unwrap();
    edit(&mut reopened, "/_finishes/0/keep", "false");
    assert_eq!(reopened.data().unwrap(), sheet.source);
}

#[test]
fn finish_asset_workflow() {
    use super::operations::Operation::*;
    const CHILD: &str = "BLOCKLOOM_FINISH_TEST";
    let Some(dir) = std::env::var_os(CHILD) else {
        let temp = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, temp.path())
            .env("HOME", temp.path())
            .env("BLOCKLOOM_DATA_DIR", temp.path())
            .status()
            .unwrap();
        assert!(status.success());
        return;
    };
    let root = std::path::Path::new(&dir);
    let backend = Backend::start(AppHandle::new(|_| {}));
    let run = |name: &str, args: Value| {
        backend
            .dispatch(name, args)
            .unwrap_or_else(|e| panic!("{name}: {e}"))
    };
    run(
        "create_project",
        json!({"name":"Lustre","mode":"ThreeD","location":root}),
    );
    run("add_actor", json!({"name":"Pot","shape":"Sphere"}));
    let sheet = || Sheet::new("editor.material", &run("get_state", json!({}))).unwrap();
    let set = |path: &str, value: &str| {
        let mut s = sheet();
        edit(&mut s, path, value);
        let (name, args) = s.command(s.data().unwrap()).unwrap();
        run(name, args);
    };
    let action = |op, path: &str| {
        let mut s = sheet();
        let i = s
            .pages
            .iter()
            .position(|p| p.actions.contains(&op))
            .unwrap();
        if !path.is_empty() {
            edit(&mut s, "/_tool/path", path);
        }
        let (name, args) = s.operation(i, op, s.data().unwrap()).unwrap();
        if name == super::linked::COMMAND {
            super::linked::dispatch(&backend, args).unwrap()
        } else {
            run(name, args)
        }
    };
    set("/_finishes/0/keep", "true");
    let asset = action(SaveMaterial, "");
    let path = asset.as_str().unwrap();
    set("/material/roughness", "0.25");
    let folder = root.join("Lustre");
    let mut file = blockloom_core::material_asset::read(&folder, path).unwrap();
    file.finishes[0].high = "#8ccddd".into();
    blockloom_core::material_asset::write(&folder, path, &file).unwrap();
    action(ReloadMaterial, "");
    let high = || sheet().source["material"]["finishes"][0]["high"].clone();
    assert_eq!(high(), "#8ccddd");
    assert_eq!(sheet().source["material"]["roughness"], 0.25);
    run("add_actor", json!({"name":"Tile","shape":"Cuboid"}));
    set("/material/metallic", "0.75");
    action(CopyFinishes, path);
    assert_eq!(high(), "#8ccddd");
    assert_eq!(sheet().source["material"]["metallic"], 0.75);
    run("undo", json!({}));
    assert!(high().is_null());
    run("redo", json!({}));
    assert_eq!(high(), "#8ccddd");
    assert_ne!(action(SaveMaterial, ""), asset);
    let id = run("get_state", json!({}))["selected_actor"].clone();
    run("save_project", json!({}));
    run("close_project", json!({}));
    run("open_project", json!({"path":folder}));
    let mut state = run("get_state", json!({}));
    state["selected_actor"] = id;
    let cold = Sheet::new("editor.material", &state).unwrap();
    assert_eq!(cold.source["material"]["finishes"][0]["high"], "#8ccddd");
}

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
        reopened["project"]["world"]["lighting"]["illuminance"],
        4321.
    );
}

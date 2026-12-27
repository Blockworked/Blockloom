use super::model::{Page, commands, pages};
use blockloom_app::{AppHandle, Backend};
use blockloom_core::{project::Project, scene::Mode};
use serde_json::{Value, json};
use std::path::Path;

fn edit<'a>(forms: &'a mut [Page], group: &str, key: &str, text: &str) -> &'a Page {
    let page = forms
        .iter_mut()
        .find(|p| p.group == group && p.fields.iter().any(|f| f.key == key))
        .unwrap_or_else(|| panic!("missing setting: {group}/{key}"));
    page.fields.iter_mut().find(|f| f.key == key).unwrap().draft = text.into();
    page
}

#[test]
fn settings_pages_search_and_only_submit_the_changed_fields() {
    let mut project = json!(Project::starter("Draft", Mode::TwoD));
    let mut forms = pages(&project);
    assert!(
        forms
            .iter()
            .any(|p| p.group == "quality" && p.matches("quality scale"))
    );
    assert!(
        forms
            .iter()
            .any(|p| p.group == "world" && p.matches("gravity"))
    );
    assert!(
        forms
            .iter()
            .all(|p| commands(p, &project, Path::new(".")).unwrap().is_empty())
    );
    project["settings"]["sound"]["sfx_volume"] = json!(0.5);
    let sound = edit(&mut forms, "sound", "master_volume", "25");
    let cmds = commands(sound, &project, Path::new(".")).unwrap();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].1["mixer"]["master_volume"], 0.25);
    assert_eq!(cmds[0].1["mixer"]["sfx_volume"], 0.5);
    let android = edit(&mut forms, "android", "versionCode", "52");
    assert_eq!(
        commands(android, &project, Path::new(".")).unwrap()[0].1,
        json!({"versionCode":52})
    );
}

#[test]
fn invalid_numbers_paths_and_app_ids_are_rejected_before_dispatch() {
    let project = json!(Project::starter("Draft", Mode::ThreeD));
    for (group, key, input) in [
        ("world", "gravity", "1,2"),
        ("world", "background", "oops"),
        ("world", "fixed_rate", "NaN"),
        ("multiplayer", "max_guests", "0"),
        ("multiplayer", "port", "65536"),
        ("workbench", "max_writes_per_stroke", "0"),
        ("workbench", "max_writes_per_stroke", "4097"),
        ("workbench", "max_graph_nodes", "65"),
        ("workbench", "approved_tiles", "1, nope"),
        ("quality", "sharpness", "-1"),
        ("quality", "target_ms", "inf"),
        ("quality", "vr_refresh_hz", "120.5"),
        ("quality", "vr_refresh_hz", "361"),
        ("display", "paper_white_nits", "1100"),
        ("sound", "music_volume", "204"),
        ("android", "applicationId", "com.3d"),
        ("android", "versionCode", "1.5"),
        ("publishing", "icon", "../outside.png"),
    ] {
        let mut forms = pages(&project);
        let form = edit(&mut forms, group, key, input);
        assert!(
            commands(form, &project, Path::new(".")).is_err(),
            "accepted {group} {key} = {input}"
        );
    }
}

#[test]
fn settings_apply_undo_and_persist_in_a_disposable_project() {
    const CHILD: &str = "BLOCKLOOM_GPUI_PROJECT_SETTINGS_TEST";
    let Some(dir) = std::env::var_os(CHILD) else {
        let dir = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, dir.path())
            .env("HOME", dir.path())
            .env("BLOCKLOOM_DATA_DIR", dir.path())
            .status()
            .unwrap();
        assert!(status.success());
        assert!(blockloom_core::project::is_project_dir(
            &dir.path().join("Draft")
        ));
        return;
    };
    let root = Path::new(&dir);
    let path = root.join("Draft");
    let backend = Backend::start(AppHandle::new(|_| {}));
    let run = |cmd: &str, args: Value| {
        backend
            .dispatch(cmd, args)
            .unwrap_or_else(|e| panic!("{cmd}: {e}"))
    };
    run(
        "create_project",
        json!({"name":"Draft","mode":"TwoD","location":root}),
    );
    let current = || run("get_state", json!({}))["project"].take();
    let project = current();
    let mut forms = pages(&project);
    for (group, key, input) in [
        ("multiplayer", "enabled", "true"),
        ("multiplayer", "max_guests", "5"),
        ("workbench", "mode", "FixedBrush"),
        ("workbench", "policy", "OwnerFork"),
        ("workbench", "encounter_zones", "true"),
        ("workbench", "max_writes_per_stroke", "2048"),
        ("workbench", "approved_materials", "stone, brick"),
        ("workbench", "approved_tiles", "2, 4"),
        ("quality", "preset", "Low"),
        ("quality", "vr_mode", "Performance"),
        ("quality", "vr_refresh_hz", "120"),
        ("sound", "music_volume", "50"),
        ("android", "applicationId", "com.example.draft"),
        ("android", "headset", "true"),
        ("android", "roomSurfaces", "true"),
        ("display", "space", "Hdr10"),
        ("world", "gravity", "0, -320, 0"),
        ("world", "fixed_rate", "90"),
    ] {
        edit(&mut forms, group, key, input);
    }
    for page in forms {
        for (name, args) in commands(&page, &project, &path).unwrap() {
            run(name, args);
        }
    }
    assert_eq!(current()["world"]["gravity"][1], -320.);
    run("undo", json!({}));
    assert_eq!(current()["world"]["gravity"], project["world"]["gravity"]);
    run("redo", json!({}));
    let source = root.join("logo.png");
    image::RgbaImage::new(1, 1).save(&source).unwrap();
    let original = path.join("assets/logo.png");
    std::fs::write(&original, b"existing asset").unwrap();
    let mut settings = pages(&current());
    let page = edit(
        &mut settings,
        "publishing",
        "icon",
        source.to_str().unwrap(),
    );
    let mut imports = commands(page, &current(), &path).unwrap();
    let (name, args) = imports.pop().unwrap();
    assert_eq!(name, "import_project_icon");
    assert!(!path.join("assets/logo 2.png").exists());
    super::import_icon(&backend, args).unwrap();
    assert_eq!(std::fs::read(&original).unwrap(), b"existing asset");
    assert_eq!(
        std::fs::read(path.join("assets/logo 2.png")).unwrap(),
        std::fs::read(source).unwrap()
    );
    run("set_android_settings", json!({"versionCode": 7}));
    assert!(
        backend
            .dispatch(
                "set_android_settings",
                json!({"headset": false, "roomSurfaces": "no"})
            )
            .is_err()
    );
    run("close_project", json!({}));
    run("open_project", json!({"path":path}));
    let saved = current();
    assert_eq!(saved["icon"], "assets/logo 2.png");
    assert_eq!(saved["multiplayer"]["enabled"], true);
    assert_eq!(saved["multiplayer"]["max_guests"], 5);
    assert_eq!(saved["workbench"]["mode"], "FixedBrush");
    assert_eq!(saved["workbench"]["policy"], "OwnerFork");
    assert_eq!(saved["workbench"]["encounter_zones"], true);
    assert_eq!(saved["workbench"]["max_writes_per_stroke"], 2048);
    assert_eq!(
        saved["workbench"]["approved_materials"],
        json!(["stone", "brick"])
    );
    assert_eq!(saved["workbench"]["approved_tiles"], json!([2, 4]));
    assert_eq!(saved["settings"]["quality"]["preset"], "Low");
    assert_eq!(saved["settings"]["quality"]["vr_mode"], "Performance");
    assert_eq!(saved["settings"]["quality"]["vr_refresh_hz"], 120);
    assert_eq!(saved["android"]["version_code"], 7);
    assert_eq!(saved["android"]["headset"], true);
    assert_eq!(saved["android"]["room_surfaces"], true);
    assert_eq!(saved["settings"]["sound"]["music_volume"], 0.5);
    assert_eq!(saved["settings"]["display"]["space"], "Hdr10");
    assert_eq!(saved["android"]["application_id"], "com.example.draft");
    assert_eq!(saved["world"]["gravity"][1], -320.);
    assert_eq!(saved["world"]["fixed_rate"], 90.);
    run("set_android_settings", json!({"roomSurfaces": false}));
    assert_ne!(current()["android"]["room_surfaces"], true);
    assert_eq!(current()["android"]["headset"], true);
    run("undo", json!({}));
    assert_eq!(current()["android"]["room_surfaces"], true);
    backend.shutdown();
}

#[test]
fn the_systems_page_toggles_reorders_and_adds_in_one_apply() {
    let mut project = json!(Project::starter("Draft", Mode::TwoD));
    project["systems"] = json!([
        {"id": "waves", "path": "assets/scripts/systems/waves.rs"},
        {"id": "score", "path": "assets/scripts/systems/score.rs"}
    ]);
    let mut forms = pages(&project);
    assert!(
        forms
            .iter()
            .any(|p| p.group == "systems" && p.matches("run waves"))
    );
    edit(&mut forms, "systems", "system 0", "false");
    edit(&mut forms, "systems", "order", "score, waves");
    let page = edit(&mut forms, "systems", "new", "boss");
    let cmds = commands(page, &project, Path::new(".")).unwrap();
    assert_eq!(cmds.len(), 2);
    assert_eq!(cmds[0].0, "set_systems");
    assert_eq!(
        cmds[0].1["systems"],
        json!([
            {"id": "score", "path": "assets/scripts/systems/score.rs"},
            {"id": "waves", "path": "assets/scripts/systems/waves.rs", "enabled": false}
        ])
    );
    assert_eq!(cmds[1], ("create_system", json!({"id": "boss"})));

    // A new system in another language names it.
    let mut forms = pages(&project);
    edit(&mut forms, "systems", "new", "rules");
    let page = edit(&mut forms, "systems", "new language", "py");
    let cmds = commands(page, &project, Path::new(".")).unwrap();
    assert_eq!(
        cmds,
        [("create_system", json!({"id": "rules", "language": "py"}))]
    );

    for (key, text) in [
        ("order", "waves"),
        ("order", "waves, score, ghost"),
        ("new", "score"),
    ] {
        let mut forms = pages(&project);
        let page = edit(&mut forms, "systems", key, text);
        assert!(
            commands(page, &project, Path::new(".")).is_err(),
            "accepted {key} = {text}"
        );
    }
}

#[test]
fn soft_stepped_bank_drafts_only_the_dials_it_changes() {
    let mut project = json!(Project::starter("Draft", Mode::ThreeD));
    project["world"]["clouds"]["shape_volume"] = json!("assets/clouds/shape.vol");
    let mut forms = pages(&project);
    let page = forms
        .iter_mut()
        .find(|p| p.fields.iter().any(|f| f.key == "clouds.blockiness"))
        .expect("clouds page");
    assert!(super::model::cloud_preset(
        page,
        blockloom_core::clouds::Clouds::soft_stepped_bank()
    ));
    let draft = |key: &str| {
        page.fields
            .iter()
            .find(|f| f.key == key)
            .unwrap()
            .draft
            .clone()
    };
    assert_eq!(draft("clouds.blockiness"), "0.8");
    assert_eq!(draft("clouds.enabled"), "true");
    assert_eq!(draft("clouds.underside_tint"), "#8498B4");
    assert_eq!(draft("clouds.shape_volume"), "assets/clouds/shape.vol");
    let cmds = commands(page, &project, Path::new(".")).unwrap();
    assert!(!cmds.is_empty());
    assert!(super::model::cloud_preset(
        page,
        blockloom_core::clouds::Clouds::blocky_bank()
    ));
    let dials: Vec<_> = [
        "clouds.blockiness",
        "clouds.step_size",
        "clouds.edge_softness",
    ]
    .iter()
    .map(|key| {
        page.fields
            .iter()
            .find(|f| f.key == *key)
            .unwrap()
            .draft
            .clone()
    })
    .collect();
    assert_eq!(dials, ["1", "150", "0"]);
}

#[test]
fn lighting_picker_loads_a_real_asset_and_targets_the_open_scene() {
    let dir = tempfile::tempdir().unwrap();
    let project = json!(Project::starter("Test", Mode::ThreeD));
    let mut forms = pages(&project);
    let page = edit(&mut forms, "world", "lighting.asset", "Dusk.blocklighting");
    assert!(commands(page, &project, dir.path()).is_err());
    let file = dir.path().join("Dusk.blocklighting");
    std::fs::write(&file, "bad file").unwrap();
    assert!(commands(page, &project, dir.path()).is_err());
    std::fs::write(&file, "{}").unwrap();
    assert_eq!(
        commands(page, &project, dir.path()).unwrap(),
        vec![(
            "set_scene_lighting_asset",
            json!({"sceneId":project["active_scene"],"path":"Dusk.blocklighting"})
        )]
    );
    let page = edit(&mut forms, "world", "lighting.illuminance", "289");
    assert!(commands(page, &project, dir.path()).is_err());
}

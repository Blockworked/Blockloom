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
fn checkpoint_opt_in_is_explicit_and_bound_to_the_open_2d_project() {
    let folder = Path::new("rooms/test");
    let room = Project::starter("Lights", Mode::TwoD);
    let project = json!(blockloom_core::project::FrontendView {
        project: &room,
        actors: true
    });
    let mut forms = pages(&project);
    let enable = edit(&mut forms, "checkpoint_enable", "enable", "false");
    assert!(enable.matches("checkpoint forks"));
    assert!(commands(enable, &project, folder).unwrap().is_empty());
    let enable = edit(&mut forms, "checkpoint_enable", "enable", "true");
    assert_eq!(
        commands(enable, &project, folder).unwrap(),
        [(
            "enable_checkpoint_scene",
            json!({"path":folder,"projectId":room.id})
        )]
    );
    let mut changed = project.clone();
    changed["id"] = json!("another-project");
    assert!(commands(enable, &changed, folder).is_err());
    changed = project.clone();
    changed["world"]["mode"] = json!("ThreeD");
    assert!(commands(enable, &changed, folder).is_err());
    assert!(
        !pages(&changed)
            .iter()
            .any(|p| p.group == "checkpoint_enable")
    );
    changed = project.clone();
    changed["checkpoint"] = json!({"scenario":"Scene"});
    assert!(commands(enable, &changed, folder).is_err());
    let cancel = edit(&mut forms, "checkpoint_enable", "enable", "false");
    assert!(commands(cancel, &project, folder).unwrap().is_empty());
}

#[test]
fn checkpoint_scene_exposes_observation_permissions_without_travel_or_script() {
    let folder = Path::new("rooms/test");
    let spec = json!({"scenario":"Scene","archive":true,"import":true,
        "travel":false,"export_archive":false});
    let mut project = json!({"id":"lights", "checkpoint":spec});
    let mut forms = pages(&project);
    assert_eq!(forms.len(), 1);
    assert!(forms[0].matches("checkpoint dialogue"));
    assert!(!forms[0].fields.iter().any(|f| f.key == "travel"));
    let build = edit(&mut forms, "checkpoint", "export_archive", "true");
    let calls = commands(build, &project, folder).unwrap();
    assert_eq!(calls[0].0, "set_checkpoint_room");
    assert_eq!(calls[0].1["spec"]["export_archive"], true);
    assert_eq!(calls[0].1["spec"]["travel"], false);
    project["checkpoint"] = calls[0].1["spec"].clone();
    let mut forms = pages(&project);
    let deny = edit(&mut forms, "checkpoint", "archive", "false");
    assert!(!deny.visible("import") && !deny.visible("export_archive"));
    let calls = commands(deny, &project, folder).unwrap();
    assert_eq!(calls[0].1["spec"]["import"], false);
    assert_eq!(calls[0].1["spec"]["export_archive"], false);
}

#[test]
fn checkpoint_policy_requires_the_same_room_and_disables_dependent_access() {
    let folder = Path::new("rooms/test");
    let spec = json!({"scenario":"Supply","archive":true,"import":true,
        "travel":true,"export_archive":true});
    let room = blockloom_core::checkpoint_room::create(
        "Tide",
        serde_json::from_value(spec.clone()).unwrap(),
    )
    .unwrap();
    let project = json!(blockloom_core::project::FrontendView {
        project: &room,
        actors: false
    });
    let mut forms = pages(&project);
    assert_eq!(forms.len(), 2);
    assert!(forms[0].matches("supply archive"));
    assert!(commands(&forms[0], &project, folder).unwrap().is_empty());
    let form = edit(&mut forms, "checkpoint", "archive", "false");
    assert!(!form.visible("import"));
    assert!(!form.visible("export_archive"));
    let calls = commands(form, &project, folder).unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "set_checkpoint_room");
    assert_eq!(
        calls[0].1,
        json!({"path":folder,"expected":spec,"spec":{
            "scenario":"Supply","archive":false,"import":false,"travel":true,"export_archive":false
        }})
    );
    assert!(commands(form, &json!({}), folder).is_err());
    let mut changed = project.clone();
    changed["checkpoint"]["travel"] = json!(false);
    assert!(commands(form, &changed, folder).is_err());
    let form = edit(&mut forms, "checkpoint", "archive", "true");
    assert!(form.visible("import") && form.visible("export_archive"));
    assert!(commands(form, &project, folder).unwrap().is_empty());
}

#[test]
fn checkpoint_script_starts_with_one_example_and_detaches_without_a_file_delete() {
    let folder = Path::new("rooms/test");
    let mut room = blockloom_core::checkpoint_room::create("Bridge", Default::default()).unwrap();
    let project = json!(blockloom_core::project::FrontendView {
        project: &room,
        actors: true
    });
    let mut forms = pages(&project);
    let create = edit(&mut forms, "checkpoint_script", "script", "create");
    assert_eq!(
        commands(create, &project, folder).unwrap(),
        [("create_system", json!({"id":"controls"}))]
    );
    let attach = edit(&mut forms, "checkpoint_script", "script", "attach");
    let systems = json!([{"id":"controls","path":"assets/scripts/controls.rs"}]);
    assert_eq!(
        commands(attach, &project, folder).unwrap(),
        [("set_systems", json!({"systems":systems}))]
    );
    room.systems = serde_json::from_value(systems).unwrap();
    let linked = json!(blockloom_core::project::FrontendView {
        project: &room,
        actors: true
    });
    assert!(commands(attach, &linked, folder).is_err());
    let mut forms = pages(&linked);
    let create = edit(&mut forms, "checkpoint_script", "script", "create");
    assert!(commands(create, &linked, folder).is_err());
    let detach = edit(&mut forms, "checkpoint_script", "script", "detach");
    assert_eq!(
        commands(detach, &linked, folder).unwrap(),
        [("set_systems", json!({"systems":[]}))]
    );
    assert!(commands(detach, &project, folder).is_err());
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

fn multiplayer_form(page: &Page, project: &Value) -> Result<Value, String> {
    let commands = commands(page, project, Path::new("."))?;
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].0, "set_multiplayer");
    Ok(commands[0].1["settings"].clone())
}

#[test]
fn arena_profiles_are_explicit_and_preserve_custom_rules() {
    let mut game = Project::starter("Arena", Mode::TwoD);
    game.actors.clear();
    game.multiplayer.announce = true;
    game.multiplayer.port = 8467;
    let mut project = json!(game);
    let mut forms = pages(&project);
    let page = edit(&mut forms, "multiplayer", "enabled", "true");
    assert!(page.matches("deterministic rollback"));
    assert!(page.visible("announce") && !page.visible("target"));
    assert!(
        multiplayer_form(page, &project)
            .unwrap()
            .get("cohort")
            .is_none()
    );
    edit(&mut forms, "multiplayer", "port", "65536");
    let page = edit(&mut forms, "multiplayer", "profile", "Confirmed");
    assert!(!page.visible("announce") && page.visible("gate_period"));
    assert!(page.display_note().contains("confirmed ticks"));
    let mut confirmed = multiplayer_form(page, &project).unwrap();
    assert_eq!(confirmed["enabled"], true);
    assert_eq!(confirmed["port"], 8467);
    assert_eq!(confirmed["cohort"]["profile"], "Confirmed");
    let board = &mut confirmed["cohort"]["arena"];
    board["seed"] = json!(u64::MAX);
    board["rows"][1] = json!("#.*.....#....*..#");
    board["gate_period"] = json!(79);
    let original = board.clone();
    project["multiplayer"] = confirmed;
    let mut forms = pages(&project);
    edit(&mut forms, "multiplayer", "target", "12");
    edit(&mut forms, "multiplayer", "cooperative", "true");
    let page = edit(&mut forms, "multiplayer", "profile", "Rollback");
    assert!(page.display_note().contains("predicts local moves"));
    let rollback = multiplayer_form(page, &project).unwrap();
    assert_eq!(rollback["cohort"]["profile"], "Rollback");
    let updated = &rollback["cohort"]["arena"];
    for key in ["rows", "seed", "gate_period"] {
        assert_eq!(updated[key], original[key]);
    }
    assert_eq!(updated["target"], 12);
    assert_eq!(updated["cooperative"], true);
    project["multiplayer"] = rollback;
    assert!(
        multiplayer_form(page, &project)
            .unwrap_err()
            .contains("reopen")
    );

    let mut forms = pages(&project);
    edit(&mut forms, "multiplayer", "target", "invalid");
    let page = edit(&mut forms, "multiplayer", "profile", "Authoritative");
    assert!(page.display_note().contains("removes the saved arena"));
    let off = multiplayer_form(page, &project).unwrap();
    assert!(off.get("cohort").is_none());
    assert_eq!(off["enabled"], false);
    assert_eq!(off["announce"], true);
    assert_eq!(off["port"], 8467);
    let page = edit(&mut forms, "multiplayer", "enabled", "true");
    assert_eq!(multiplayer_form(page, &project).unwrap()["enabled"], true);
}

#[test]
fn sluice_needs_pads_and_is_inactive_outside_the_arena() {
    use super::model::multiplayer::Layout;
    let mut game = Project::starter("Sluice", Mode::TwoD);
    game.actors.clear();
    let project = json!(game);
    let mut forms = pages(&project);
    let page = edit(&mut forms, "multiplayer", "profile", "Confirmed");
    assert!(page.visible("sluice_ticks"));
    let page = edit(&mut forms, "multiplayer", "sluice_ticks", "18");
    assert!(
        multiplayer_form(page, &project)
            .unwrap_err()
            .contains("pads")
    );
    let page = forms.iter_mut().find(|p| p.group == "multiplayer").unwrap();
    page.draft_layout(Layout::Relay);
    let parsed = multiplayer_form(page, &project).unwrap();
    assert_eq!(parsed["cohort"]["arena"]["sluice_ticks"], 18);
    page.draft_layout(Layout::StarFerry);
    assert!(
        multiplayer_form(page, &project).unwrap()["cohort"]["arena"]
            .get("sluice_ticks")
            .is_none()
    );
    let page = edit(&mut forms, "multiplayer", "profile", "Authoritative");
    assert!(!page.visible("sluice_ticks"));
}

#[test]
fn arena_layout_presets_leave_custom_seed_score_and_gate_timing_intact() {
    use super::model::multiplayer::Layout;
    use blockloom_core::multiplayer::cohort::Arena;
    let mut game = Project::starter("Arena", Mode::TwoD);
    game.actors.clear();
    let mut project = json!(game);
    let mut forms = pages(&project);
    edit(&mut forms, "multiplayer", "profile", "Rollback");
    edit(&mut forms, "multiplayer", "seed", "18446744073709551615");
    let mut rows = Arena::default().rows;
    rows[1] = "#.*.....#....*..#".into();
    let text = format!("{}\r\n", rows.join("\r\n"));
    let page = edit(&mut forms, "multiplayer", "rows", &text);
    assert!(page.matches("relay pressure pad"));
    let settings = multiplayer_form(page, &project).unwrap();
    assert_eq!(settings["cohort"]["arena"]["seed"].as_u64(), Some(u64::MAX));
    assert_eq!(settings["cohort"]["arena"]["rows"], json!(rows));
    project["multiplayer"] = settings;

    let mut forms = pages(&project);
    edit(&mut forms, "multiplayer", "target", "8");
    edit(&mut forms, "multiplayer", "gate_period", "41");
    let page = forms
        .iter_mut()
        .find(|page| page.group == "multiplayer")
        .unwrap();
    let field = page
        .fields
        .iter()
        .find(|field| field.key == "rows")
        .unwrap();
    let blockstitch_view::controls::Control::Field(editor) = super::spec(field) else {
        panic!("Expected a text area")
    };
    assert!(editor.mono && editor.multiline && editor.no_wrap);
    assert_eq!(editor.text, rows.join("\n"));
    page.draft_layout(Layout::Relay);
    let relay = multiplayer_form(page, &project).unwrap();
    let board = &relay["cohort"]["arena"];
    assert_eq!(board["rows"], json!(Arena::relay().rows));
    assert_eq!(board["cooperative"], true);
    assert_eq!(board["seed"].as_u64(), Some(u64::MAX));
    assert_eq!(board["target"], 8);
    assert_eq!(board["gate_period"], 41);
    page.draft_layout(Layout::StarFerry);
    let original = multiplayer_form(page, &project).unwrap();
    assert_eq!(
        original["cohort"]["arena"]["rows"],
        json!(Arena::default().rows)
    );
    assert_eq!(original["cohort"]["arena"]["cooperative"], false);
    page.draft_layout(Layout::Restore);
    assert_eq!(
        multiplayer_form(page, &project).unwrap()["cohort"]["arena"]["rows"],
        json!(rows)
    );

    project["multiplayer"]["cohort"]["arena"]["seed"] = json!(42);
    assert!(
        multiplayer_form(page, &project)
            .unwrap_err()
            .contains("reopen")
    );
    project["multiplayer"]["cohort"]["arena"]["seed"] = json!(u64::MAX);
    project["multiplayer"]["cohort"]["arena"]["rows"] = json!(Arena::relay().rows);
    let page = edit(&mut forms, "multiplayer", "profile", "Authoritative");
    assert!(
        multiplayer_form(page, &project)
            .unwrap_err()
            .contains("reopen")
    );
}

#[test]
fn arena_layout_rejects_bad_input_only_when_the_fields_are_active() {
    use blockloom_core::multiplayer::cohort::Arena;
    let mut game = Project::starter("Arena", Mode::TwoD);
    game.actors.clear();
    let project = json!(game);
    let mut forms = pages(&project);
    edit(&mut forms, "multiplayer", "profile", "Confirmed");
    for value in ["", "-1", "1.2", "18446744073709551616"] {
        let page = edit(&mut forms, "multiplayer", "seed", value);
        assert!(
            multiplayer_form(page, &project)
                .unwrap_err()
                .contains("seed")
        );
    }
    let page = edit(&mut forms, "multiplayer", "seed", "0");
    assert_eq!(
        multiplayer_form(page, &project).unwrap()["cohort"]["arena"]["seed"],
        0
    );
    let valid = Arena::default().rows.join("\n");
    for layout in [
        String::new(),
        "#####\n".repeat(14),
        format!("{valid}#"),
        valid.replace('1', "."),
        valid.replace('*', "?"),
        Arena::relay().rows.join("\n").replace('+', "."),
    ] {
        let page = edit(&mut forms, "multiplayer", "rows", &layout);
        assert!(multiplayer_form(page, &project).is_err());
    }
    edit(&mut forms, "multiplayer", "seed", "-1");
    edit(&mut forms, "multiplayer", "profile", "Authoritative");
    let page = edit(&mut forms, "multiplayer", "enabled", "true");
    assert!(!page.visible("seed") && !page.visible("rows"));
    assert!(
        multiplayer_form(page, &project)
            .unwrap()
            .get("cohort")
            .is_none()
    );
}

#[test]
fn arena_settings_check_the_active_actors_and_limits_before_dispatch() {
    use blockloom_core::project::FrontendView;
    let mut game = Project::starter("Arena", Mode::TwoD);
    let snapshot = |game: &Project| {
        json!(FrontendView {
            project: game,
            actors: true
        })
    };
    let project = snapshot(&game);
    assert!(project["scenes"][0].get("actors").is_none());
    let mut forms = pages(&project);
    let page = edit(&mut forms, "multiplayer", "profile", "Confirmed");
    assert!(
        multiplayer_form(page, &project)
            .unwrap_err()
            .contains("actors")
    );
    game.actors.clear();
    game.world.fixed_rate = 90.;
    assert!(
        multiplayer_form(page, &snapshot(&game))
            .unwrap_err()
            .contains("60 Hz")
    );
    game.world.fixed_rate = 60.;
    let project = snapshot(&game);
    multiplayer_form(page, &project).unwrap();
    for (key, value) in [
        ("target", "0"),
        ("target", "21"),
        ("gate_period", "0"),
        ("gate_period", "601"),
        ("profile", "Universal"),
    ] {
        let mut forms = pages(&project);
        edit(&mut forms, "multiplayer", "profile", "Rollback");
        let page = edit(&mut forms, "multiplayer", key, value);
        assert!(multiplayer_form(page, &project).is_err(), "{key}={value}");
    }
}

#[test]
fn applying_multiple_pages_cannot_enable_an_incompatible_arena() {
    use super::model::multiplayer::check_batch;
    let mut game = Project::starter("Arena", Mode::TwoD);
    game.actors.clear();
    let project = json!(game);
    for (group, key, value) in [
        ("world", "fixed_rate", "120"),
        ("workbench", "mode", "FixedBrush"),
        ("systems", "new", "boss"),
    ] {
        let mut forms = pages(&project);
        let arena = edit(&mut forms, "multiplayer", "profile", "Confirmed");
        let mut batch = commands(arena, &project, Path::new(".")).unwrap();
        check_batch(&project, false, &batch).unwrap();
        assert!(check_batch(&project, true, &batch).is_err());
        let other = edit(&mut forms, group, key, value);
        let changes = commands(other, &project, Path::new(".")).unwrap();
        check_batch(&project, false, &changes).unwrap();
        batch.extend(changes);
        assert!(
            check_batch(&project, false, &batch).is_err(),
            "{group}/{key}"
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
    run("close_project", json!({}));

    let mut arena = Project::starter("Arena", Mode::TwoD);
    let path = blockloom_core::project::create_project(&arena, root).unwrap();
    run("open_project", json!({"path":path}));
    arena.actors.clear();
    let draft = json!(arena);
    let mut forms = pages(&draft);
    edit(&mut forms, "multiplayer", "profile", "Rollback");
    edit(&mut forms, "multiplayer", "seed", "18446744073709551615");
    forms
        .iter_mut()
        .find(|page| page.group == "multiplayer")
        .unwrap()
        .draft_layout(super::model::multiplayer::Layout::Relay);
    let page = edit(&mut forms, "multiplayer", "target", "9");
    let settings = multiplayer_form(page, &draft).unwrap();
    let request = json!({"settings":settings});
    // An outdated frontend snapshot must never let the backend replace a game's rules.
    assert!(
        backend
            .dispatch("set_multiplayer", request.clone())
            .is_err()
    );
    assert!(current()["multiplayer"].is_null());
    run("close_project", json!({}));
    blockloom_core::project::save_project(&arena, &path).unwrap();
    run("open_project", json!({"path":path}));
    let lock = path.join("plugins.lock");
    std::fs::write(&lock, b"{}").unwrap();
    assert!(
        backend
            .dispatch("set_multiplayer", request.clone())
            .unwrap_err()
            .contains("plugins.lock")
    );
    assert!(current()["multiplayer"].is_null());
    std::fs::remove_file(lock).unwrap();
    run("set_multiplayer", request);
    assert_eq!(current()["multiplayer"], settings);
    run("undo", json!({}));
    assert!(current()["multiplayer"].is_null());
    run("redo", json!({}));
    run("close_project", json!({}));
    run("open_project", json!({"path":path}));
    let reopened = current();
    assert_eq!(reopened["multiplayer"], settings);
    let mut forms = pages(&reopened);
    let page = edit(&mut forms, "multiplayer", "profile", "Authoritative");
    run(
        "set_multiplayer",
        json!({"settings":multiplayer_form(page, &reopened).unwrap()}),
    );
    assert!(current()["multiplayer"].is_null());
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

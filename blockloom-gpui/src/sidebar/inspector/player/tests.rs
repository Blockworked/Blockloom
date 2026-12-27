use super::{Choice, Kind, Part, PlayerPreset, Selection, choices, preview_text, profile_name};
use blockloom_app::{AppHandle, Backend};
use blockloom_core::{input::InputConfig, registry, scene::Mode};
use serde_json::json;

#[test]
fn profiles_filter_by_dimension_and_protect_existing_files() {
    let profiles = json!([
        {"name":"Alice","valid":true,"mode":"TwoD"},
        {"name":"Bob","valid":true,"mode":"ThreeD"},
        {"name":"Future","valid":true,"mode":"TwoD","version":u32::MAX},
        {"name":"Broken","valid":false}
    ]);
    let two = choices(false, &profiles);
    assert_eq!(two.len(), 3);
    assert_eq!(two[2], Choice::Profile("Alice".into()));
    let three = choices(true, &profiles);
    assert_eq!(three.len(), 4);
    assert_eq!(three[3], Choice::Profile("Bob".into()));
    for name in ["", "  ", "Alice", "bob", "Broken", "../name", "bad.player"] {
        assert!(profile_name(name, &profiles).is_err());
    }
    assert_eq!(profile_name("  Actor 2  ", &profiles).unwrap(), "Actor 2");
}

#[test]
fn only_visible_axes_change_and_registry_filters_dimension_specific_fields() {
    for kind in Kind::ALL {
        for mode in [Mode::TwoD, Mode::ThreeD] {
            let three = mode.is_3d();
            let mut original = json!(registry::default_component(kind.tag(), mode).unwrap());
            if kind == Kind::Controller {
                original["controller"]["center"] = json!([0.12345678, 3.25, 0.875]);
            }
            let part = Part::read(&original).unwrap();
            let form = part.form(three);
            let has = |key: &str| form.fields.iter().any(|f| f["name"] == key);
            assert!(!has("id"));
            let (key, value) = match kind {
                Kind::Controller => {
                    assert_eq!(has("/center/2"), three);
                    assert!(has("layer"));
                    ("/center/1", json!(2.5))
                }
                Kind::Motor => {
                    assert_eq!(has("space"), three);
                    assert_eq!(has("top_down"), !three);
                    let field =
                        |name: &str| form.fields.iter().find(|f| f["name"] == name).unwrap();
                    assert_eq!(field("player")["ui"]["option_labels"]["0"], "Player 1");
                    assert_eq!(field("player")["ui"]["option_labels"]["7"], "Player 8");
                    assert_eq!(
                        field("walk_speed")["ui"]["unit"],
                        if three { "m/s" } else { "px/s" }
                    );
                    assert_eq!(
                        field("jump_height")["ui"]["unit"],
                        if three { "m" } else { "px" }
                    );
                    assert_eq!(form.groups[2]["collapsed"], true);
                    ("walk_speed", json!(12))
                }
                Kind::Camera => {
                    assert_eq!(has("view"), three);
                    assert_eq!(has("distance"), three);
                    assert_eq!(has("fov"), three);
                    ("/offset/0", json!(15.0))
                }
                Kind::PlayerCamera => {
                    assert_eq!(has("look"), three);
                    assert_eq!(has("/dead_zone/1"), !three);
                    if three {
                        ("sensitivity", json!(0.2))
                    } else {
                        ("/dead_zone/0", json!(16))
                    }
                }
            };
            assert!(has(key), "{kind:?} needs {key}");
            let mut after = form.value.clone();
            after[key] = value.clone();
            let (_, args) = part.command("actor", &form.value, &after).unwrap();
            let spec = if args["component"].is_object() {
                &args["component"][kind.key()]
            } else {
                &args[kind.key()]
            };
            let mut expected = original[kind.key()].clone();
            if key.starts_with('/') {
                *expected.pointer_mut(key).unwrap() = value;
            } else {
                expected[key] = value;
            }
            assert_eq!(spec, &expected);
        }
    }
}

#[test]
fn setup_converts_only_with_consent_and_restores_every_part_with_undo() {
    const CHILD: &str = "BLOCKLOOM_GPUI_PLAYER_INSPECTOR_TEST";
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
        assert!(
            dir.path()
                .join("Stage/assets/profiles/Runner.profile.json")
                .is_file()
        );
        return;
    };
    let root = std::path::Path::new(&dir);
    let backend = Backend::start(AppHandle::new(|_| {}));
    let run = |(cmd, args): super::Command| {
        backend
            .dispatch(cmd, args)
            .unwrap_or_else(|e| panic!("{cmd}: {e}"))
    };
    let state = || run(("get_state", json!({})));
    let actor = || Selection::read(&state()).unwrap();
    let input = || {
        serde_json::from_value::<InputConfig>(state()["project"]["settings"]["input"].clone())
            .unwrap()
    };
    for (mode, name, shape, preset) in [
        ("TwoD", "Platformer", "Circle", PlayerPreset::Platformer2d),
        ("ThreeD", "Stage", "Cuboid", PlayerPreset::ThirdPerson3d),
    ] {
        let three = mode == "ThreeD";
        run((
            "create_project",
            json!({"name":name,"mode":mode,"location":root}),
        ));
        run(("add_actor", json!({"name":"Hero","shape":shape})));
        let id = actor().id;
        run(super::super::physics::add(&id, three, false));
        let before = actor();
        assert!(!before.player_additions().any(|k| k == Kind::Controller));
        let old_input = input();
        let preview = run((
            "preview_player_preset",
            json!({"actorId":id,"preset":preset.name()}),
        ));
        let choice = Choice::Preset(preset);
        assert!(preview_text(&choice, &preview).contains("controller"));
        assert!(choice.apply(&id, &preview, false).is_none());
        assert!(choice.apply("other", &preview, true).is_none());
        assert_eq!(actor(), before);
        run(choice.apply(&id, &preview, true).unwrap());
        let installed = actor();
        assert!(Kind::ALL.into_iter().all(|k| installed.has(k)));
        assert!(
            installed
                .physics
                .iter()
                .any(|part| matches!(part, Part::Rigidbody(r) if r["body_type"] == "Kinematic"))
        );
        assert!(input().find("Move").unwrap().composite.is_some());
        run(("undo", json!({})));
        assert_eq!(actor(), before);
        assert_eq!(input(), old_input);
        run(("redo", json!({})));
        assert_eq!(actor(), installed);

        let motor = installed
            .physics
            .iter()
            .find(|p| matches!(p, Part::Player(Kind::Motor, _)))
            .unwrap();
        let form = motor.form(three);
        let mut edited = form.value.clone();
        edited["walk_speed"] = json!(11.);
        run(motor.command(&id, &form.value, &edited).unwrap());
        run(("save_player_profile", json!({"actorId":id,"name":"Runner"})));
        let items = run(("list_player_profiles", json!({})));
        let profile = Choice::Profile("Runner".into());
        assert!(choices(three, &items).contains(&profile));

        run(("add_actor", json!({"name":"Other","shape":shape})));
        let second = actor().id;
        let preview = run((
            "preview_player_preset",
            json!({"actorId":second,"preset":preset.name()}),
        ));
        assert!(preview_text(&choice, &preview).contains("another actor"));
        run(profile.apply(&second, &preview, false).unwrap());
        let copy = actor();
        assert!(
            copy.physics
                .iter()
                .any(|p| matches!(p, Part::Player(Kind::Motor, m) if m["walk_speed"] == 11.0))
        );
        for kind in Kind::ALL.into_iter().rev() {
            run(kind.remove(&second));
            assert!(!actor().has(kind));
        }
        for kind in Kind::ALL {
            run(kind.add(&second, three));
            assert!(actor().has(kind));
        }
        let current = actor();
        let camera = current
            .physics
            .iter()
            .find(|p| matches!(p, Part::Player(Kind::PlayerCamera, _)))
            .unwrap();
        let form = camera.form(three);
        let mut edited = form.value.clone();
        edited["smoothing"] = json!(0.5);
        run(camera.command(&second, &form.value, &edited).unwrap());
        assert!(
            actor()
                .physics
                .iter()
                .any(|p| matches!(p, Part::Player(Kind::PlayerCamera, c) if c["smoothing"] == 0.5))
        );
        run(("close_project", json!({})));
    }
    backend.shutdown();
}

#[test]
fn top_down_hides_jump_controls_and_keeps_previous_jump_height() {
    let mut spec =
        json!(registry::default_component("CharacterMotor", Mode::TwoD).unwrap())["motor"].clone();
    spec["top_down"] = true.into();
    spec["jump_height"] = 72.into();
    let form = Kind::Motor.form(&spec, false);
    assert!(!form.fields.iter().any(|f| f["name"] == "jump_height"));
    assert!(!form.groups.iter().any(|g| g["label"] == "Jump timing"));
    let mut changed = form.value;
    changed["top_down"] = false.into();
    let form = Kind::Motor.form(&changed, false);
    assert!(form.fields.iter().any(|f| f["name"] == "jump_height"));
    assert_eq!(form.value["jump_height"], 72);
}

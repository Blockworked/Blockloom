use blockloom_core::{
    multiplayer::MultiplayerSettings,
    pack::GamePack,
    project::{self, Project},
    scene::Mode,
    wire,
};

#[test]
fn legacy_projects_remain_private_without_new_saved_fields() {
    let project = Project::starter("Private", Mode::TwoD);
    let json = serde_json::to_value(&project).unwrap();
    assert!(json.get("multiplayer").is_none());
    assert!(
        !serde_json::from_value::<Project>(json)
            .unwrap()
            .multiplayer
            .enabled
    );
    let file = serde_json::to_value(project::project_to_file(&project)).unwrap();
    assert!(file.get("multiplayer").is_none());
}

#[test]
fn opt_in_survives_wire_folder_and_pack_roundtrips() {
    let mut project = Project::starter("LAN", Mode::ThreeD);
    project.multiplayer = MultiplayerSettings {
        enabled: true,
        max_guests: 3,
        port: 7000,
        announce: true,
        hide_touch_menu: true,
        cohort: None,
        packed_content: None,
    };
    let restored: Project = wire::from_wire(wire::to_wire(&project).unwrap()).unwrap();
    assert_eq!(restored.multiplayer, project.multiplayer);
    let dir = std::env::temp_dir().join(format!("blockloom-multiplayer-{}", uuid::Uuid::new_v4()));
    project::save_project(&project, &dir).unwrap();
    assert_eq!(
        project::read_project_dir(&dir).unwrap().multiplayer,
        project.multiplayer
    );
    let pack = GamePack::new(project.clone());
    pack.write(&dir.join("game.pack")).unwrap();
    assert_eq!(
        GamePack::read(&dir.join("game.pack"))
            .unwrap()
            .project
            .multiplayer,
        project.multiplayer
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn native_packs_bind_original_files_and_lock_entries_across_targets() {
    use std::fs;
    let mut project = Project::starter("Co-op", Mode::TwoD);
    let dir = std::env::temp_dir().join(format!("loom-content-{}", uuid::Uuid::new_v4()));
    let mut solo = GamePack::new(project.clone());
    solo.bind_multiplayer(&dir).unwrap();
    assert_eq!(solo.pack, 1);
    assert!(solo.multiplayer_content.is_none());
    project.multiplayer.enabled = true;
    let lock = |path: &std::path::Path, hash: &str| {
        let json = serde_json::json!({"packages":[{"id":"sample","version":"1.0.0","hash":hash,"source":path}]});
        fs::write(path.join("plugins.lock"), json.to_string()).unwrap();
    };
    let make = |name: &str| {
        let root = dir.join(name);
        fs::create_dir_all(root.join("assets/scripts")).unwrap();
        fs::create_dir_all(root.join(".blockloom/build")).unwrap();
        fs::write(root.join(".blockloom/build/native.so"), name).unwrap();
        fs::write(root.join("assets/scripts/walk.rs"), "walk").unwrap();
        fs::write(root.join("assets/map.bin"), [0, 42]).unwrap();
        lock(&root, "package_a");
        root
    };
    let android = make("arm64-v8a");
    let desktop = make("desktop");
    let build = |root: &std::path::Path| {
        let mut pack = GamePack::new(project.clone());
        pack.bind_multiplayer(root).unwrap();
        GamePack::from_json(&serde_json::to_string(&pack).unwrap(), "test").unwrap()
    };
    let first = build(&android);
    assert_eq!(first.pack, 5);
    assert_eq!(first, build(&desktop));
    assert_eq!(
        first.project.multiplayer.packed_content,
        first.multiplayer_content
    );
    let mut json = serde_json::to_value(&first).unwrap();
    assert!(
        json["project"]["multiplayer"]
            .get("packed_content")
            .is_none()
    );
    json["multiplayer_content"] = serde_json::json!("bad");
    assert!(GamePack::from_json(&json.to_string(), "test").is_err());
    fs::write(desktop.join("assets/scripts/walk.rs"), "jump").unwrap();
    assert_ne!(
        first.multiplayer_content,
        build(&desktop).multiplayer_content
    );
    fs::write(desktop.join("assets/scripts/walk.rs"), "walk").unwrap();
    fs::write(desktop.join("assets/map.bin"), [0, 43]).unwrap();
    assert_ne!(
        first.multiplayer_content,
        build(&desktop).multiplayer_content
    );
    fs::write(desktop.join("assets/map.bin"), [0, 42]).unwrap();
    lock(&desktop, "package_b");
    assert_ne!(
        first.multiplayer_content,
        build(&desktop).multiplayer_content
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn malformed_limits_fail_in_every_document_shape() {
    for value in [
        serde_json::json!({"enabled":true,"max_guests":0}),
        serde_json::json!({"max_guests":17}),
        serde_json::json!({"max_guests":-1}),
        serde_json::json!({"max_guests":2.5}),
        serde_json::json!({"max_players":4}),
    ] {
        assert!(serde_json::from_value::<MultiplayerSettings>(value.clone()).is_err());
        let mut project = serde_json::to_value(Project::starter("Bad", Mode::TwoD)).unwrap();
        project["multiplayer"] = value.clone();
        assert!(serde_json::from_value::<Project>(project).is_err());
        let mut file = serde_json::to_value(project::project_to_file(&Project::starter(
            "Bad",
            Mode::TwoD,
        )))
        .unwrap();
        file["multiplayer"] = value;
        assert!(serde_json::from_value::<project::ProjectFile>(file).is_err());
    }
}

#[test]
fn dedicated_reporters_count_only_connected_players_and_use_remote_player_one_actions() {
    use blockloom_core::{
        input::ActionSense,
        sense::{self, Sensors},
        value::{Evaluated, Op, Value},
    };
    blockloom_core::init();
    let players = || {
        Value::op(Op::from_name("PlayerCount"), vec![])
            .eval()
            .unwrap()
    };
    let connected = || {
        Value::op(Op::from_name("PlayerConnected"), vec![Value::number(1.)])
            .eval()
            .unwrap()
    };
    let mut sensors = Sensors {
        dedicated: true,
        ..Default::default()
    };
    sensors.keys.insert("space".into());
    sense::publish(sensors.clone());
    assert_eq!(players(), Evaluated::Number(0.));
    assert_eq!(connected(), Evaluated::Bool(false));
    assert!(!sense::read(|s| s.player_key_down(1., "space")));
    sensors.guest_players = vec![1, 2];
    sensors.actions.insert(
        "Move".into(),
        ActionSense {
            vector: [1., 0.],
            ..Default::default()
        },
    );
    sense::publish(sensors);
    assert_eq!(players(), Evaluated::Number(2.));
    assert_eq!(connected(), Evaluated::Bool(true));
    assert!(sense::read(|s| s.player_key_down(1., "right arrow")));
    assert!(!sense::read(|s| s.player_key_down(1., "space")));
}

#[test]
fn arena_seats_reject_lan_guest_setup_without_changing_the_project() {
    use blockloom_core::multiplayer::{cohort, players};
    let mut project = Project::starter("Arena", Mode::TwoD);
    project.actors.clear();
    project.settings.input.add_player_actions();
    project.multiplayer.enabled = true;
    project.multiplayer.cohort = Some(cohort::Rules {
        profile: cohort::Profile::Confirmed,
        arena: cohort::Arena::default(),
    });
    let before = serde_json::to_value(&project).unwrap();
    let message = players::seats(&project.multiplayer, &project.settings.input, []).unwrap_err();
    assert!(message.contains("--cohort-host"));
    assert_eq!(players::add_actions(&mut project).unwrap_err(), message);
    assert_eq!(players::add_player(&mut project, 2).unwrap_err(), message);
    assert_eq!(serde_json::to_value(&project).unwrap(), before);
}

#[test]
fn guest_setup_preserves_primary_actor_camera_scripts_and_custom_bindings() {
    use blockloom_core::multiplayer::players;
    for (sample, mode) in [("top-down", Mode::TwoD), ("first-person", Mode::ThreeD)] {
        let mut project = blockloom_core::physics::sample::build(sample, "Room", mode).unwrap();
        let before = serde_json::to_value(&project).unwrap();
        assert!(players::add_player(&mut project, 2).is_err());
        assert_eq!(serde_json::to_value(&project).unwrap(), before);
        project.multiplayer.enabled = true;
        project.multiplayer.max_guests = 16;
        let camera = project.camera_actor().unwrap().id.clone();
        let source = project.actor(&camera).unwrap();
        let original = serde_json::to_value(source).unwrap();
        let mut existing = project.settings.input.player_copy("Move", 1).unwrap();
        existing.touch_label = "My custom movement".into();
        project.settings.input.actions.push(existing.clone());
        let count = project.actors.len();
        let id = players::add_player(&mut project, 2).unwrap();
        assert_eq!(project.actors.len(), count + 1);
        assert_eq!(
            serde_json::to_value(project.actor(&camera).unwrap()).unwrap(),
            original
        );
        assert_eq!(project.camera_actor().unwrap().id, camera);
        let guest = project.actor(&id).unwrap();
        let primary = project.actor(&camera).unwrap();
        assert!(guest.components.player_camera().is_none());
        let motor = guest.components.character_motor().unwrap();
        assert_eq!(motor.player, 1);
        assert_ne!(motor.id, primary.components.character_motor().unwrap().id);
        assert_ne!(
            guest.components.character_controller().unwrap().id,
            primary.components.character_controller().unwrap().id
        );
        assert_eq!(guest.graph.strands.len(), 3);
        assert_eq!(project.settings.input.find("Move P2"), Some(&existing));
        assert!(players::add_player(&mut project, 2).is_err());
        assert!(players::add_player(&mut project, 18).is_err());
        let last = players::add_player(&mut project, 17).unwrap();
        assert_eq!(
            project
                .actor(&last)
                .unwrap()
                .components
                .character_motor()
                .unwrap()
                .player,
            16
        );
        assert!(players::add_actions(&mut project).unwrap() > 0);
        assert_eq!(players::add_actions(&mut project).unwrap(), 0);
        assert!(
            players::seats(
                &project.multiplayer,
                &project.settings.input,
                std::iter::empty()
            )
            .unwrap()
            .iter()
            .all(|s| s.missing == 0)
        );
        assert_eq!(project.settings.input.find("Move P2"), Some(&existing));
    }
}

#[test]
fn guest_setup_rejects_conflicts_and_oversized_wire_input_before_mutation() {
    use blockloom_core::input::InputAction;
    use blockloom_core::multiplayer::players;
    let mut p = Project::starter("Inputs", Mode::TwoD);
    p.multiplayer.enabled = true;
    p.settings.input.add_player_actions();
    let mut conflict = p.settings.input.player_copy("Move", 2).unwrap();
    conflict.player = 1;
    p.settings.input.actions.push(conflict);
    let before = p.settings.input.clone();
    assert!(
        players::add_actions(&mut p)
            .unwrap_err()
            .contains("Move P3")
    );
    assert_eq!(before, p.settings.input);
    p.settings.input.actions.pop();
    p.settings
        .input
        .actions
        .push(InputAction::new(&"x".repeat(65), Vec::new()));
    assert!(players::check_inputs(&p.settings.input).is_err());
    p.settings.input.actions = (0..65)
        .map(|n| InputAction::new(&format!("Use {n}"), Vec::new()))
        .collect();
    assert!(players::check_inputs(&p.settings.input).is_err());
    p.settings.input.actions.pop();
    players::check_inputs(&p.settings.input).unwrap();
}

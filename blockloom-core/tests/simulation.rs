use blockloom_core::{
    change::diff,
    pack::GamePack,
    project::{Project, export_project, read_project, read_project_dir, save_project},
    scene::Mode,
    simulation::{Graph, Preset},
    wire,
};

#[test]
fn simulation_survives_edits_disk_and_export_without_changing_old_packs() {
    let old = Project::starter("Garden", Mode::TwoD);
    assert!(wire::to_wire(&old).unwrap().get("simulation").is_none());
    assert_eq!(GamePack::new(old.clone()).pack, 1);
    for preset in [Preset::Fireflies, Preset::Ink, Preset::Islands] {
        let mut project = old.clone();
        project.simulation = Some(Graph::preset(preset));
        let change = diff(&old, &project);
        assert!(change.touches_index());
        let mut copy = project.clone();
        change.apply(&mut copy, false);
        assert_eq!(copy, old);
        change.apply(&mut copy, true);
        assert_eq!(copy, project);
        let dir = tempfile::tempdir().unwrap();
        save_project(&project, dir.path()).unwrap();
        let saved = read_project_dir(dir.path()).unwrap();
        assert_eq!(saved.simulation, project.simulation);
        let mut pack = GamePack::new(saved);
        assert_eq!(pack.pack, 9);
        let decoded = GamePack::from_json(&serde_json::to_string(&pack).unwrap(), "test").unwrap();
        assert_eq!(decoded.project.simulation, project.simulation);
        let receipt = pack.simulation_revision.take().unwrap();
        assert!(GamePack::from_json(&serde_json::to_string(&pack).unwrap(), "test").is_err());
        pack.simulation_revision = Some(receipt);
        let mut changed = pack.clone();
        changed.project.simulation.as_mut().unwrap().gpu = false;
        assert!(changed.write(&dir.path().join("changed.pack")).is_err());
        pack.pack = 6;
        assert!(GamePack::from_json(&serde_json::to_string(&pack).unwrap(), "test").is_err());
    }
}

#[test]
fn unknown_simulation_profile_cannot_rewrite_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let mut project = Project::starter("Future", Mode::TwoD);
    project.simulation = Some(Graph::preset(Preset::Ink));
    save_project(&project, dir.path()).unwrap();
    let file = dir.path().join("project.blockloom");
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    value["systems"]["simulation"]["version"] = serde_json::json!(2);
    let bytes = serde_json::to_vec(&value).unwrap();
    std::fs::write(&file, &bytes).unwrap();
    assert!(
        read_project_dir(dir.path())
            .unwrap_err()
            .contains("Unknown simulation version")
    );
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
}

#[test]
fn simulation_storage_refuses_legacy_readers_without_changing_ordinary_system_lists() {
    #[derive(serde::Deserialize)]
    struct Legacy {
        systems: Vec<blockloom_core::systems::GameSystem>,
    }
    let dir = tempfile::tempdir().unwrap();
    let index = dir.path().join("project.blockloom");
    let export = dir.path().join("garden.blockloom");
    let mut project = Project::starter("Garden", Mode::TwoD);
    project
        .systems
        .push(blockloom_core::systems::GameSystem::new(
            "rain",
            "assets/scripts/rain.rs",
        ));
    save_project(&project, dir.path()).unwrap();
    export_project(&project, &export).unwrap();
    for path in [&index, &export] {
        let old = serde_json::from_slice::<Legacy>(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(old.systems, project.systems);
    }
    project.simulation = Some(Graph::preset(Preset::Fireflies));
    save_project(&project, dir.path()).unwrap();
    export_project(&project, &export).unwrap();
    let before = std::fs::read(&index).unwrap();
    for path in [&index, &export] {
        assert!(serde_json::from_slice::<Legacy>(&std::fs::read(path).unwrap()).is_err());
    }
    for saved in [
        read_project_dir(dir.path()).unwrap(),
        read_project(&export).unwrap(),
    ] {
        assert_eq!(saved.systems, project.systems);
        assert_eq!(saved.simulation, project.simulation);
    }
    project.simulation.as_mut().unwrap().nodes.clear();
    assert!(save_project(&project, dir.path()).is_err());
    assert_eq!(std::fs::read(&index).unwrap(), before);
}

#[test]
fn simulation_reader_refuses_unrelated_pack_formats_before_decoding() {
    for version in [0, blockloom_core::pack::PACK_VERSION + 1, u32::MAX] {
        let header = format!(r#"{{"pack":{version},"project":null}}"#);
        let error = GamePack::from_json(&header, "test").unwrap_err();
        assert!(
            error.contains(&format!("version {version} game pack")),
            "{error}"
        );
    }
}

#[test]
fn simulation_storage_enforces_node_limit_before_reading_the_tail() {
    use blockloom_core::project::StoredSystems;
    use blockloom_core::simulation::MAX_NODES;
    let node = serde_json::to_string(&Graph::preset(Preset::Islands).nodes[0]).unwrap();
    let prefix = r#"{"scripts":[],"simulation":{"nodes":["#;
    let oversized = format!("{prefix}{}!", format!("{node},").repeat(MAX_NODES + 1));
    let error = serde_json::from_str::<StoredSystems>(&oversized).unwrap_err();
    assert!(
        error
            .to_string()
            .contains(&format!("at most {MAX_NODES} items")),
        "{error}"
    );
}

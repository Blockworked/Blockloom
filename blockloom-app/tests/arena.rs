use blockloom_app::{AppHandle, Backend};
use blockloom_core::multiplayer::cohort::{Arena, Profile, Rules};
use blockloom_core::project::{Project, create_project, read_project_dir};
use blockloom_core::scene::Mode;
use serde_json::json;

#[test]
fn arena_edits_persist_and_rejected_changes_leave_no_undo_entry() {
    let root = tempfile::tempdir().unwrap();
    // This integration binary sets its private data path before starting the backend.
    unsafe {
        std::env::set_var("BLOCKLOOM_DATA_DIR", root.path().join("data"));
    }
    let mut project = Project::starter("Star ferry", Mode::TwoD);
    project.actors.clear();
    let dir = create_project(&project, &root.path().join("projects")).unwrap();
    let backend = Backend::start(AppHandle::new(|_| {}));
    let open = || {
        backend
            .dispatch("open_project", json!({"path":dir}))
            .unwrap();
    };
    let apply = |rules: &Rules| {
        backend.dispatch(
            "set_multiplayer",
            json!({"settings":{"enabled":true,"cohort":rules}}),
        )
    };
    let check = |rules: Option<&Rules>| {
        let state = backend.dispatch("get_state", json!({})).unwrap();
        assert_eq!(state["project"]["multiplayer"]["cohort"], json!(rules));
        let saved = read_project_dir(&dir).unwrap();
        assert_eq!(saved.multiplayer.cohort.as_ref(), rules);
        assert_eq!(saved.multiplayer.enabled, rules.is_some());
    };
    open();
    check(None);
    let rollback = Rules {
        profile: Profile::Rollback,
        arena: Arena::relay(),
    };
    apply(&rollback).unwrap();
    check(Some(&rollback));

    let mut invalid = rollback.clone();
    invalid.arena.gate_period = 0;
    assert!(apply(&invalid).unwrap_err().contains("gate interval"));
    check(Some(&rollback));

    let lock = dir.join("plugins.lock");
    std::fs::write(&lock, "{}").unwrap();
    let confirmed = Rules {
        profile: Profile::Confirmed,
        ..rollback.clone()
    };
    assert!(apply(&confirmed).unwrap_err().contains("plugins.lock"));
    check(Some(&rollback));
    std::fs::remove_file(lock).unwrap();

    backend.dispatch("undo", json!({})).unwrap();
    check(None);
    backend.dispatch("redo", json!({})).unwrap();
    check(Some(&rollback));
    apply(&confirmed).unwrap();
    open();
    check(Some(&confirmed));
}

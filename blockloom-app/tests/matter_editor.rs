use blockloom_app::{AppHandle, Backend};
use blockloom_core::living::LivingSpec;
use blockloom_core::matter::{Binding, FieldSpec};
use blockloom_core::multiplayer::cohort::{Arena, Profile, Rules};
use blockloom_core::project::{Actor, Project, create_project, read_project_dir};
use blockloom_core::scene::Mode;
use serde_json::json;

#[test]
fn material_edit_is_one_checked_project_change() {
    let root = tempfile::tempdir().unwrap();
    // This integration binary owns its home and project library.
    unsafe { std::env::set_var("BLOCKLOOM_DATA_DIR", root.path().join("data")) };
    let projects = root.path().join("projects");
    let mut project = Project::starter("Bank", Mode::ThreeD);
    let actor = project
        .active_scene_mut()
        .add_actor(Actor::blank("Lift", Mode::ThreeD));
    let dir = create_project(&project, &projects).unwrap();
    let backend = Backend::start(AppHandle::new(|_| {}));
    let open = || {
        backend
            .dispatch("open_project", json!({"path":dir}))
            .unwrap()
    };
    let saved = || read_project_dir(&dir).unwrap().living;
    let state = || backend.dispatch("get_state", json!({})).unwrap();
    open();
    assert!(state()["project"]["living"].is_null());
    let mut spec = FieldSpec::demo();
    spec.bindings.push(Binding {
        actor,
        cell: "right".into(),
        full: 10_000,
        travel_mm: [0, 1500, 0],
        ..Default::default()
    });
    let world: LivingSpec = serde_json::from_value(json!({
        "materials":spec, "enabled":true,
        "regions":[{"id":"yard","fields":{"valve":1,"dig":1,"heat":0,"return":0}}]
    }))
    .unwrap();
    let write = |args| backend.dispatch("set_living_world", args);
    let edit = json!({"path":dir,"world":world,"expected":project.living});
    let mut wrong = edit.clone();
    wrong["path"] = json!(projects);
    assert!(write(wrong).is_err());
    let mut other = edit.clone();
    other["world"]["materials"]["bindings"][0]["actor"] = json!("absent");
    let issues = backend
        .dispatch("check_living_world", json!({"world":other["world"]}))
        .unwrap();
    assert!(issues["problems"].to_string().contains("absent"));
    assert!(write(other).is_err());
    let mut missing_terrain = edit.clone();
    missing_terrain["world"]["materials"]["terrain_supports"] = json!(["missing-ground"]);
    assert!(
        write(missing_terrain)
            .unwrap_err()
            .contains("missing-ground")
    );
    let mut away = edit.clone();
    away["world"]["clock"]["away"] = json!(true);
    assert!(write(away).unwrap_err().contains("time away"));
    let mut too_fast = edit.clone();
    too_fast["world"]["clock"]["tick_millis"] = json!(1);
    let reason = write(too_fast).unwrap_err();
    assert!(
        reason.contains("fixed step") && reason.contains("17 ms"),
        "{reason}"
    );
    assert_eq!(saved(), project.living);
    write(edit.clone()).unwrap();
    assert_eq!(saved(), world);
    assert_eq!(state()["project"]["living"], json!(world));
    assert!(write(edit).is_err());

    let mut changed = json!({"path":dir,"world":world,"expected":world});
    changed["world"]["materials"]["cells"][0]["capacity"] = json!(1);
    assert!(write(changed).is_err());
    assert_eq!(saved(), world);
    backend.dispatch("undo", json!({})).unwrap();
    assert_eq!(saved(), project.living);
    assert!(state()["project"]["living"].is_null());
    backend.dispatch("redo", json!({})).unwrap();
    assert_eq!(saved(), world);
    open();
    assert_eq!(state()["project"]["living"], json!(world));

    // A world turned off keeps its recipe, including the actor id.
    let mut off = world.clone();
    off.enabled = false;
    write(json!({"world":off})).unwrap();
    open();
    assert_eq!(saved(), off);

    let mut arena = Project::starter("Separate", Mode::TwoD);
    arena.actors.clear();
    let other = create_project(&arena, &projects).unwrap();
    backend
        .dispatch("open_project", json!({"path":other}))
        .unwrap();
    let rules = Rules {
        profile: Profile::Rollback,
        arena: Arena::relay(),
    };
    backend
        .dispatch(
            "set_multiplayer",
            json!({"settings":{"enabled":true,"cohort":rules}}),
        )
        .unwrap();
    assert!(write(json!({"world":off})).unwrap_err().contains("Arenas"));
    assert!(read_project_dir(&other).unwrap().living.is_default());
    assert_eq!(saved(), off);
}

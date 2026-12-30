//! One Room owns both openings. Validate the proposed replacement before recording undo.
use super::{ActorComponent, AppState};
use blockloom_core::{
    change::Change,
    pack::{has_continuous_portals, validate_continuous_portals},
    project::{Actor, Scene},
    sync,
    tilemap::{ContinuousPortal, RoomDoorway3},
};
use std::sync::LazyLock;

pub(crate) fn new_revision() -> Option<String> {
    static ENABLED: LazyLock<bool> =
        LazyLock::new(|| std::env::var("BLOCKLOOM_PORTAL_LAB").as_deref() == Ok("1"));
    ENABLED.then(|| uuid::Uuid::new_v4().simple().to_string())
}

impl crate::Backend {
    /// Refuse extensions this form cannot round-trip.
    pub fn supports_portal_draft(link: &RoomDoorway3) -> bool {
        link.continuous.is_none_or(|spec| {
            spec == ContinuousPortal {
                rotation: spec.rotation,
                to_rotation: spec.to_rotation,
                motion: spec.motion,
                ..Default::default()
            }
        })
    }
}

fn source(scene: &Scene) -> Option<(&str, &str)> {
    scene.actors.iter().find_map(|actor| {
        let link = &actor.components.room()?.doorway_3d;
        link.continuous?;
        Some((actor.id.as_str(), link.to.as_str()))
    })
}

pub(super) fn guard_2d(s: &AppState, scene_id: Option<&str>) -> Result<(), String> {
    let Some(project) = s.project() else {
        return Ok(());
    };
    let scene = match scene_id {
        Some(id) => project.scene(id),
        None => Some(project.active_scene()),
    };
    if scene.is_some_and(super::cloth::has_surface) {
        return Err(
            "Curtains require 3D: remove the curtains before switching this scene to 2D".into(),
        );
    }
    if scene.and_then(source).is_some() {
        return Err(
            "Continuous portals require 3D: remove the pair before switching this scene to 2D"
                .into(),
        );
    }
    Ok(())
}

pub(super) fn guard_endpoint(s: &AppState, actor: &str) -> Result<(), String> {
    if s.project()
        .filter(|p| {
            p.actor(actor)
                .is_some_and(|a| a.components.room().is_some())
        })
        .and_then(|p| source(p))
        .is_some_and(|(a, b)| actor == a || actor == b)
    {
        return Err(
            "This room belongs to a continuous portal: remove the pair in its source Room first"
                .into(),
        );
    }
    Ok(())
}

// Undo may restore native physics even when the current scene has none.
pub(super) fn touches_native_physics(change: &Change) -> bool {
    let paired = |a: &Actor| {
        a.components.deformable_surface().is_some()
            || a.components
                .room()
                .is_some_and(|room| room.doorway_3d.continuous.is_some())
    };
    change.whole.as_ref().is_some_and(|swap| {
        has_continuous_portals(&swap.before)
            || has_continuous_portals(&swap.after)
            || swap
                .before
                .scenes
                .iter()
                .chain(&swap.after.scenes)
                .any(super::cloth::has_surface)
    }) || change.scenes.iter().any(|scene| {
        scene.actors.iter().any(|a| {
            a.before.as_deref().is_some_and(paired) || a.after.as_deref().is_some_and(paired)
        }) || scene
            .all_actors
            .as_ref()
            .is_some_and(|swap| swap.before.iter().chain(&swap.after).any(paired))
    })
}

pub(super) fn check_draft(
    s: &AppState,
    actor: &str,
    revision: Option<&str>,
    kind: &str,
) -> Result<(), String> {
    if s.running || s.paused {
        return Err(format!(
            "Playback is active: stop the game before editing the {kind}"
        ));
    }
    let open = s
        .open
        .as_ref()
        .ok_or("No project is open: open a project first")?;
    let actual =
        open.tracker.portal_revision.as_deref().ok_or(
            "Physics lab editing is disabled: launch a test copy with BLOCKLOOM_PORTAL_LAB=1",
        )?;
    if !open.owns_lock
        || open.attached
        || open.tracker.coedit.is_some()
        || sync::read_lock(&open.dir).is_none_or(|lock| lock.session != s.session_id)
    {
        return Err("This project is shared: edit a local test copy with exclusive access".into());
    }
    if revision != Some(actual)
        || s.actor_id().as_deref() != Some(actor)
        || open.tracker.shadow() != Some(&open.project)
        || sync::read_revision(&open.dir) != open.loaded_revision()
    {
        return Err(format!(
            "The {kind} draft is stale: reopen the actor and review the settings"
        ));
    }
    Ok(())
}

pub(super) fn check_component(
    s: &AppState,
    actor: &str,
    name: &str,
    component: &ActorComponent,
    revision: Option<&str>,
) -> Result<(), String> {
    let ActorComponent::Room { room } = component else {
        if matches!(name, "Room" | "Place" | "Parent" | "Body")
            || matches!(component.name(), "Place" | "Parent" | "Body")
        {
            guard_endpoint(s, actor)?;
        }
        return Ok(());
    };
    let open = s
        .open
        .as_ref()
        .ok_or("No project is open: open a project first")?;
    let project = &open.project;
    let pair = source(project);
    if pair.is_some_and(|(a, b)| actor == b && actor != a) {
        return guard_endpoint(s, actor);
    }
    let editing = room.doorway_3d.continuous.is_some()
        || pair.is_some_and(|(a, _)| a == actor)
        || revision.is_some();
    if !editing && (pair.is_none() || room.doorway_3d.to.is_empty()) {
        return Ok(());
    }
    if s.running || s.paused {
        return Err("Playback is active: stop the game before editing the portal".into());
    }
    if editing {
        check_draft(s, actor, revision, "portal")?;
        let mut original = project
            .actor(actor)
            .and_then(|a| a.components.room())
            .cloned()
            .ok_or("The portal room was removed: select a source Room in this scene")?;
        if name != "Room" {
            return Err(
                "The portal draft is stale: reopen the source Room and review both openings".into(),
            );
        }
        if !crate::Backend::supports_portal_draft(&original.doorway_3d)
            || !crate::Backend::supports_portal_draft(&room.doorway_3d)
        {
            return Err("Unsupported portal settings: use a version 1 pair".into());
        }
        original.doorway_3d = room.doorway_3d.clone();
        if room != &original {
            return Err(
                "Unexpected Room changes: edit only the doorway in the portal draft".into(),
            );
        }
        if room.doorway_3d.continuous.is_none() && room.doorway_3d != Default::default() {
            return Err("A continuous portal cannot be downgraded: remove the pair before creating a legacy doorway".into());
        }
    }
    let mut candidate = project.clone();
    let endpoint = candidate
        .actor_mut(actor)
        .ok_or("The room was removed: select a room in this scene")?;
    endpoint.components.insert(component.clone());
    validate_continuous_portals(&candidate)
}

#[cfg(test)]
mod tests {
    use crate::{AppHandle, Backend};
    use serde_json::{Value, json};

    #[test]
    fn stopped_portal_pair_is_atomic_and_rejects_stale_drafts() {
        const CHILD: &str = "BLOCKLOOM_PORTAL_EDITOR_TEST";
        let Some(root) = std::env::var_os(CHILD) else {
            for flag in ["0", "1"] {
                let tmp = tempfile::tempdir().unwrap();
                assert!(
                    std::process::Command::new(std::env::current_exe().unwrap())
                        .args(["--exact", std::thread::current().name().unwrap()])
                        .env(CHILD, tmp.path())
                        .env("HOME", tmp.path())
                        .env("BLOCKLOOM_DATA_DIR", tmp.path())
                        .env("BLOCKLOOM_PORTAL_LAB", flag)
                        .status()
                        .unwrap()
                        .success()
                );
            }
            return;
        };
        let backend = Backend::start(AppHandle::new(|_| {}));
        backend.save_when_idle(std::time::Duration::from_secs(60));
        let run = |cmd: &str, args: Value| backend.dispatch(cmd, args).unwrap();
        let state = || run("get_state", json!({}));
        run(
            "create_project",
            json!({"name":"Portals","mode":"ThreeD","sample":"doorways",
            "location":std::path::Path::new(&root)}),
        );
        let initial = state();
        let hall = initial["project"]["actors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["name"] == "Hall")
            .unwrap();
        let id = &hall["id"];
        run("select_actor", json!({"actorId":id}));
        let old = hall["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|part| part["component"] == "Room")
            .unwrap();
        let mut room = old.clone();
        room["room"]["doorway_3d"]["continuous"] = json!({
            "version":1, "rotation":[0.,0.,37.], "to_rotation":[12.,-9.,0.]
        });
        let target = &room["room"]["doorway_3d"]["to"];
        let change = || {
            json!({"actorId":id,"name":"Room","component":room,
            "portalRevision":state()["portal_revision"]})
        };
        let submit = |args| backend.dispatch("set_actor_component", args);
        let draft = change();
        assert!(
            backend
                .dispatch("add_actor_component", draft.clone())
                .is_err()
        );
        assert!(submit(json!({"actorId":id,"name":"Room","component":room})).is_err());
        if std::env::var("BLOCKLOOM_PORTAL_LAB").unwrap() != "1" {
            assert!(initial.get("portal_revision").is_none());
            assert!(submit(draft).unwrap_err().contains("disabled"));
            assert_eq!(state()["project"], initial["project"]);
            assert_eq!(state()["can_undo"], false);
            let mut legacy = old.clone();
            legacy["room"]["doorway_3d"]["size"] = json!([80., 2.]);
            submit(json!({"actorId":id,"name":"Room","component":legacy})).unwrap();
            assert_eq!(state()["can_undo"], true);
            run("undo", json!({}));
            assert_eq!(state()["project"], initial["project"]);
            backend.shutdown();
            return;
        }
        assert!(draft["portalRevision"].is_string());
        let mut invalid = draft.clone();
        invalid["component"]["room"]["doorway_3d"]["size"] = json!([60., 2.]);
        assert!(submit(invalid).unwrap_err().contains("outside"));
        for paused in [true, false] {
            {
                let mut s = backend.state.lock().unwrap();
                s.running = true;
                s.paused = paused;
            }
            assert!(submit(draft.clone()).unwrap_err().contains("stop"));
        }
        backend.state.lock().unwrap().running = false;
        assert_eq!(state()["can_undo"], false);
        assert_eq!(state()["project"], initial["project"]);

        // An undo returns the same document without making an old proposal current.
        run("rename_actor", json!({"actorId":target,"name":"Changed"}));
        run("undo", json!({}));
        assert_eq!(state()["project"], initial["project"]);
        assert!(submit(draft).unwrap_err().contains("stale"));
        assert_eq!(state()["can_redo"], true);
        let selected = change();
        run("select_actor", json!({"actorId":target}));
        run("select_actor", json!({"actorId":id}));
        assert!(submit(selected).unwrap_err().contains("stale"));
        let fresh = change();
        submit(fresh.clone()).unwrap();
        let applied = state();
        for (command, args) in [
            ("set_mode", json!({"mode":"TwoD"})),
            (
                "set_scene_component",
                json!({"component":{"component":"Dimension", "mode":"TwoD"}}),
            ),
            ("remove_scene_component", json!({"name":"Dimension"})),
        ] {
            assert!(
                backend
                    .dispatch(command, args)
                    .unwrap_err()
                    .contains("require 3D")
            );
        }
        backend.state.lock().unwrap().running = true;
        assert!(backend.dispatch("undo", json!({})).is_err());
        backend.state.lock().unwrap().running = false;
        assert!(submit(fresh).is_err());
        assert!(
            backend
                .dispatch("remove_actor", json!({"actorId":target}))
                .is_err()
        );
        assert!(
            backend
                .dispatch(
                    "remove_actor_component",
                    json!({"actorId":id,"name":"Room"})
                )
                .is_err()
        );
        assert!(submit(json!({"actorId":id,"name":"Room","component":old})).is_err());
        assert_eq!(state()["project"], applied["project"]);
        run("undo", json!({}));
        assert_eq!(state()["project"], initial["project"]);
        assert_eq!(state()["can_undo"], false);
        backend.state.lock().unwrap().paused = true;
        assert!(backend.dispatch("redo", json!({})).is_err());
        backend.state.lock().unwrap().paused = false;
        run("redo", json!({}));
        assert_eq!(state()["project"], applied["project"]);
        let pending = change();
        run("save_project", json!({}));
        run("close_project", json!({}));
        run("open_project", json!({"path":initial["project_path"]}));
        run("select_actor", json!({"actorId":id}));
        assert!(submit(pending).unwrap_err().contains("stale"));
        let reopened = state();
        let actual = reopened["project"]["actors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == *id)
            .unwrap()["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["component"] == "Room")
            .unwrap();
        assert_eq!(actual, &room);
        let mut moving = change();
        let motion = json!({
            "period":4., "velocity":[0.25,0.,0.], "to_velocity":[0.,-0.5,0.],
            "angular_velocity":[30.,0.,0.], "to_angular_velocity":[0.,-20.,0.]
        });
        moving["component"]["room"]["doorway_3d"]["continuous"]["motion"] = motion;
        for (key, value) in [
            ("period", json!(0.49)),
            ("period", json!(121.)),
            ("velocity", json!([12., 12., 0.])),
            ("to_angular_velocity", json!([128., 0., 128.])),
        ] {
            let mut invalid = moving.clone();
            invalid["component"]["room"]["doorway_3d"]["continuous"]["motion"][key] = value;
            assert!(submit(invalid).is_err());
        }
        assert_eq!(state()["can_undo"], false);
        assert_eq!(state()["project"], reopened["project"]);
        submit(moving).unwrap();
        let animated = state();
        assert_ne!(animated["project"], reopened["project"]);
        submit(change()).unwrap();
        assert_eq!(state()["project"], reopened["project"]);
        run("undo", json!({}));
        assert_eq!(state()["project"], animated["project"]);
        let mut remove = change();
        remove["component"]["room"]
            .as_object_mut()
            .unwrap()
            .remove("doorway_3d");
        submit(remove).unwrap();
        run("remove_actor", json!({"actorId":target}));
        backend.shutdown();
    }
}

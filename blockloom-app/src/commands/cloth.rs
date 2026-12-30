//! The rest shape, material and all pins are one stopped editor transaction.
use super::{ActorComponent, AppState, portals};
use blockloom_core::{
    pack::validate_native_physics,
    project::{Actor, Scene},
    scene::Placement,
};

pub(super) fn has_surface(scene: &Scene) -> bool {
    scene.actors.iter().any(is_curtain)
}

fn is_curtain(actor: &Actor) -> bool {
    actor.components.deformable_surface().is_some()
}

fn is_target(scene: &Scene, id: &str) -> bool {
    !id.is_empty()
        && scene.actors.iter().any(|actor| {
            actor
                .components
                .deformable_surface()
                .is_some_and(|s| s.target == id)
        })
}

fn stopped(s: &AppState) -> Result<(), String> {
    if s.running || s.paused {
        return Err(
            "Playback is active: stop the game before editing a curtain or its pins".into(),
        );
    }
    Ok(())
}

pub(super) fn guard_delete(s: &AppState, id: &str) -> Result<(), String> {
    if let Some(project) = s.project() {
        if is_target(project, id) {
            return Err(
                "A curtain is pinned to this actor: change its Pins target to World first".into(),
            );
        }
        if project.actor(id).is_some_and(is_curtain) {
            stopped(s)?;
        }
    }
    Ok(())
}

pub(super) fn guard_duplicate(s: &AppState, actor: &Actor) -> Result<(), String> {
    if is_curtain(actor) {
        stopped(s)?;
        let mut candidate = s.project().unwrap().clone();
        candidate.add_actor(actor.clone());
        validate_native_physics(&candidate)?;
    }
    Ok(())
}

pub(super) fn guard_rate(scene: &Scene, rate: f32) -> Result<(), String> {
    for actor in &scene.actors {
        if let Some(surface) = actor.components.deformable_surface() {
            if !(30.0..=120.0).contains(&rate) {
                return Err(
                    "Curtains need a fixed rate of 30 to 120 Hz: choose a rate in that range"
                        .into(),
                );
            }
            surface
                .interval_limit(rate.recip())
                .map_err(|message| format!("{}: {message}", actor.name))?;
        }
    }
    Ok(())
}

pub(super) fn guard_pose(
    s: &AppState,
    id: &str,
    placement: Option<Placement>,
) -> Result<(), String> {
    if s.project()
        .is_some_and(|p| p.actor(id).is_some_and(is_curtain) || is_target(p, id))
    {
        stopped(s)?;
        if placement.is_none_or(|p| {
            p.scale != 1.
                || p.stretch != [1.; 3]
                || !p.position.into_iter().chain(p.rotation).all(f32::is_finite)
        }) {
            return Err("Unsupported curtain transform: leave the curtain and its pin target unparented with scale and axis scale set to 1".into());
        }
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
    let changing = matches!(component, ActorComponent::DeformableSurface { .. });
    if !changing
        && !matches!(
            name,
            "DeformableSurface" | "Body" | "Room" | "Parent" | "Place" | "Joint"
        )
        && !matches!(
            component.name(),
            "DeformableSurface" | "Body" | "Room" | "Parent" | "Place" | "Joint"
        )
    {
        return Ok(());
    }
    let Some(project) = s.project() else {
        return Err("No project is open: open a project first".into());
    };
    let current = project.actor(actor);
    if changing {
        portals::check_draft(s, actor, revision, "curtain")?;
        if name != "DeformableSurface"
            || current.is_some_and(|a| a.components.contains("DeformableSurface") && !is_curtain(a))
        {
            return Err("Component name conflict: keep the curtain in its own component".into());
        }
    } else if current.is_some_and(is_curtain) {
        if name == "DeformableSurface" || component.name() == "DeformableSurface" {
            return Err(
                "A curtain cannot be replaced by another component: remove it first".into(),
            );
        }
        stopped(s)?;
    } else if (matches!(component.name(), "Place" | "Parent") && is_target(project, actor))
        || (matches!(component, ActorComponent::Room { room } if !room.doorway_3d.to.is_empty())
            && has_surface(project))
    {
        stopped(s)?;
    } else {
        return Ok(());
    }
    let mut candidate = project.clone();
    let actor = candidate
        .actor_mut(actor)
        .ok_or("Actor removed: select a curtain in this scene")?;
    actor.components.insert(component.clone());
    validate_native_physics(&candidate)
}

pub(super) fn check_remove(
    s: &AppState,
    actor: &str,
    name: &str,
    revision: Option<&str>,
) -> Result<(), String> {
    if name == "DeformableSurface" {
        portals::check_draft(s, actor, revision, "curtain")?;
        if !s
            .project()
            .and_then(|p| p.actor(actor))
            .is_some_and(is_curtain)
        {
            return Err("Curtain removed: select an actor with a curtain".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{AppHandle, Backend};
    use blockloom_core::physics::cloth::DeformableSurface;
    use serde_json::{Value, json};

    fn component(state: &Value, actor: &Value, tag: &str) -> Value {
        state["project"]["actors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == *actor)
            .unwrap()["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["component"] == tag)
            .cloned()
            .unwrap_or_default()
    }

    #[test]
    fn changing_the_tick_rate_cannot_exhaust_a_live_curtains_budget() {
        use blockloom_core::{components::ActorComponent, project::Project, scene::Mode};
        let mut p = Project::starter("Fine canvas", Mode::ThreeD);
        let mut spec = DeformableSurface {
            grid: [14; 2],
            size: [0.07; 2],
            ..Default::default()
        };
        spec.pins = spec.top();
        p.actors[0]
            .components
            .insert(ActorComponent::DeformableSurface { surface: spec });
        super::guard_rate(&p, 60.).unwrap();
        assert!(
            super::guard_rate(&p, 30.)
                .unwrap_err()
                .contains("event budget")
        );
    }

    #[test]
    fn curtain_drafts_are_stopped_atomic_and_preserve_the_look() {
        const CHILD: &str = "BLOCKLOOM_CLOTH_EDITOR_TEST";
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
            json!({"name":"Curtains","mode":"ThreeD","location":std::path::Path::new(&root)}),
        );
        let rail = run("add_actor", json!({"name":"Rail","shape":"Cuboid"}));
        let id = run("add_actor", json!({"name":"Canvas","shape":"Cuboid"}));
        run("save_project", json!({}));
        let path = state()["project_path"].clone();
        let reopen = || {
            run("close_project", json!({}));
            run("open_project", json!({"path":path}));
            run("select_actor", json!({"actorId":id}));
        };
        reopen();
        let initial = state();
        let look = component(&initial, &id, "Look");
        assert!(!look.is_null());
        let spec = DeformableSurface {
            target: rail.as_str().unwrap().to_owned(),
            pins: vec![0, 40, 90],
            wind: [0.3, 0., 2.],
            ..Default::default()
        };
        const TAG: &str = "DeformableSurface";
        let args = |actor: &Value| {
            json!({"actorId":actor,"name":TAG,"portalRevision":state()["portal_revision"],
            "component":{"component":TAG,"surface":spec}})
        };
        let submit = |args: Value| backend.dispatch("set_actor_component", args);
        let remove =
            || json!({"actorId":id,"name":TAG,"portalRevision":state()["portal_revision"]});
        let original = args(&id);
        assert!(
            backend
                .dispatch("add_actor_component", original.clone())
                .is_err()
        );
        if std::env::var("BLOCKLOOM_PORTAL_LAB").unwrap() != "1" {
            assert!(submit(original).unwrap_err().contains("disabled"));
            assert_eq!(state()["project"], initial["project"]);
            assert_eq!(state()["can_undo"], false);
            backend.shutdown();
            return;
        }
        for (key, value) in [
            ("pins", json!([1, 1])),
            ("pins", json!([100])),
            ("grid", json!([5, 6])),
            ("size", json!([0.01, 0.95])),
            ("target", id.clone()),
            ("target", json!("missing")),
            ("density", json!(-1.)),
            ("layer", json!(32)),
        ] {
            let mut bad = original.clone();
            bad["component"]["surface"][key] = value;
            assert!(submit(bad).is_err(), "{key}");
        }
        for paused in [true, false] {
            {
                let mut s = backend.state.lock().unwrap();
                s.running = true;
                s.paused = paused;
            }
            assert!(submit(original.clone()).unwrap_err().contains("stop"));
        }
        backend.state.lock().unwrap().running = false;
        run("select_actor", json!({"actorId":rail}));
        run("select_actor", json!({"actorId":id}));
        assert!(submit(original).unwrap_err().contains("stale"));
        assert_eq!(state()["project"], initial["project"]);
        assert_eq!(state()["can_undo"], false);
        let sent = args(&id);
        submit(sent.clone()).unwrap();
        let applied = state();
        assert_eq!(component(&applied, &id, TAG), sent["component"]);
        assert_eq!(component(&applied, &id, "Look"), look);
        assert!(submit(sent.clone()).is_err());
        let stale_remove = remove();
        for (command, args) in [
            ("set_mode", json!({"mode":"TwoD"})),
            ("set_fixed_rate", json!({"fixedRate":20.})),
            ("remove_actor", json!({"actorId":rail})),
            ("move_actor", json!({"actorId":id,"parent":rail})),
            (
                "set_actor_placement",
                json!({"actorId":id,"placement":{"scale":2.}}),
            ),
            (
                "set_actor_placement",
                json!({"actorId":rail,"placement":{"stretch":[1.,2.,1.]}}),
            ),
            (
                "set_actor_physics",
                json!({"actorId":id,"physics":blockloom_core::scene::Physics::default()}),
            ),
            ("remove_actor_component", json!({"actorId":id,"name":TAG})),
            (
                "set_actor_component",
                json!({"actorId":id,"name":TAG,"component":look}),
            ),
        ] {
            assert!(backend.dispatch(command, args).is_err(), "{command}");
        }
        assert_eq!(state()["project"], applied["project"]);
        backend.state.lock().unwrap().paused = true;
        assert!(backend.dispatch("undo", json!({})).is_err());
        assert!(
            backend
                .dispatch("remove_actor_component", stale_remove.clone())
                .is_err()
        );
        backend.state.lock().unwrap().paused = false;
        run("undo", json!({}));
        assert_eq!(state()["project"], initial["project"]);
        assert_eq!(state()["can_undo"], false);
        backend.state.lock().unwrap().running = true;
        assert!(backend.dispatch("redo", json!({})).is_err());
        backend.state.lock().unwrap().running = false;
        run("redo", json!({}));
        assert_eq!(state()["project"], applied["project"]);
        assert!(
            backend
                .dispatch("remove_actor_component", stale_remove)
                .is_err()
        );
        let copy = run("duplicate_actor", json!({"actorId":id}));
        let mut changed = args(&copy);
        changed["component"]["surface"]["grid"] = json!([6, 7]);
        changed["component"]["surface"]["pins"] = json!([0, 35]);
        submit(changed.clone()).unwrap();
        assert_eq!(component(&state(), &copy, TAG), changed["component"]);
        assert_eq!(component(&state(), &id, TAG), sent["component"]);
        run("undo", json!({}));
        assert_eq!(component(&state(), &copy, TAG), sent["component"]);
        run("remove_actor", json!({"actorId":copy}));
        run("save_project", json!({}));
        reopen();
        assert_eq!(component(&state(), &id, TAG), sent["component"]);
        assert_eq!(component(&state(), &id, "Look"), look);
        run("remove_actor_component", remove());
        assert!(component(&state(), &id, TAG).is_null());
        assert_eq!(component(&state(), &id, "Look"), look);
        run("undo", json!({}));
        assert_eq!(component(&state(), &id, TAG), sent["component"]);
        run("redo", json!({}));

        // A physics reset also changes the rate. Reject it before adding an undo step.
        run("set_fixed_rate", json!({"fixedRate":120.}));
        run("select_actor", json!({"actorId":id}));
        let before = state();
        let mut fine = args(&id);
        fine["component"]["surface"]["grid"] = json!([14, 14]);
        fine["component"]["surface"]["size"] = json!([0.03, 0.14]);
        submit(fine).unwrap();
        let live = state();
        for (command, options) in [
            ("set_fixed_rate", json!({"fixedRate":60.})),
            (
                "set_scene_component",
                json!({"component":{"component":"Physics","fixed_rate":60.,"gravity":[0.,0.,0.]}}),
            ),
            ("remove_scene_component", json!({"name":"Physics"})),
        ] {
            let reason = backend.dispatch(command, options).unwrap_err();
            assert!(reason.contains("event budget"), "{command}: {reason}");
            assert_eq!(state()["project"], live["project"]);
        }
        run("undo", json!({}));
        assert_eq!(state()["project"], before["project"]);
        run("remove_scene_component", json!({"name":"Physics"}));
        assert_eq!(state()["project"]["world"]["fixed_rate"], 60.);
        run("remove_actor", json!({"actorId":rail}));
        backend.shutdown();
    }
}

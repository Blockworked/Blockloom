//! Native Studio only. No remote command accepts a graph replacement.
use super::*;
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};

fn snapshot(s: &AppState) -> Result<Json, String> {
    if s.running || s.paused || s.interface_edit.is_some() || !s.invalid_field_buffers.is_empty() {
        return Err("Editor busy: stop Play and finish editing first".into());
    }
    let open = s.open.as_ref().ok_or("No project: open a project")?;
    layout::check_exclusive(s, open)?;
    if open.loaded_revision() == 0 && blockloom_core::sync::revision_path(&open.dir).exists() {
        return Err("Unreadable revision: save and reopen the project".into());
    }
    if open.dirty.load(std::sync::atomic::Ordering::SeqCst) || !open.tracker.unsaved.is_empty() {
        return Err("Unsaved edits: save before opening Skill Lab".into());
    }
    if !open.plugins.is_empty() {
        return Err("Plugin code cannot run in private practice: choose a stock project".into());
    }
    let p = &open.project;
    if p.multiplayer.enabled || p.multiplayer.cohort.is_some() {
        return Err("Shared simulation: use a single-player project".into());
    }
    let worker = s.actor_id().ok_or("No worker: select an actor")?;
    let mut disk = Sha256::new();
    for path in std::iter::once(project::project_file(&open.dir)).chain(
        p.scenes
            .iter()
            .map(|scene| open.dir.join(scene.asset_path())),
    ) {
        let bytes = std::fs::read(path)
            .map_err(|e| format!("Cannot read the saved scene: save again. {e}"))?;
        disk.update(Sha256::digest(bytes));
    }
    Ok(
        json!({"actor":worker,"project":p,"path":open.dir,"generation":open.tracker.generation,
        "revision":open.loaded_revision(),"disk":format!("{:x}",disk.finalize())}),
    )
}

impl Backend {
    pub fn skill_snapshot(&self) -> Result<Json, String> {
        let s = lock(&self.state)?;
        let base = snapshot(&s)?;
        let open = s.open.as_ref().unwrap();
        let saved = project::read_project_dir(&open.dir)?;
        let current = &open.project;
        if saved.scenes != current.scenes
            || saved.multiplayer != current.multiplayer
            || saved.physics != current.physics
            || saved.globals != current.globals
            || saved.simulation != current.simulation
            || saved.systems != current.systems
            || saved.living != current.living
            || saved.plugin_resources != current.plugin_resources
        {
            return Err(
                "Saved project differs from Studio: reopen the project before comparing".into(),
            );
        }
        Ok(base)
    }

    /// The UI sends only the reviewed worker or worker and stations from the frozen scene.
    pub fn skill_change(&self, base: &Json, actors: Vec<Actor>) -> Result<Json, String> {
        let mut s = lock(&self.state)?;
        if &snapshot(&s)? != base {
            return Err("Review expired: reopen Skill Lab and compare the current project".into());
        }
        let mut seen = std::collections::HashSet::new();
        if !matches!(actors.len(), 1 | 3)
            || !actors.iter().any(|a| base["actor"] == a.id)
            || actors
                .iter()
                .any(|a| !seen.insert(&a.id) || s.project().unwrap().actor(&a.id).is_none())
        {
            return Err("Missing actor: check the worker and bindings again".into());
        }
        push_undo(&mut s);
        for a in actors {
            let id = a.id.clone();
            *s.project_mut().unwrap().actor_mut(&id).unwrap() = a;
        }
        let saved = save_open(&mut s);
        sync_runtime(&mut s);
        emit(&self.app, &mut s);
        saved?;
        snapshot(&s)
    }
}

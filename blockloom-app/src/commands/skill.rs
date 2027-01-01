//! Native Studio only. No remote command accepts a graph replacement.
use super::*;
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};

// Blockstitch also buffers valid numeric spellings after the edit commits.
fn matches_number(text: &str, integer: bool, value: f64) -> bool {
    let text = text.trim();
    let parsed = if integer {
        text.parse::<i32>().ok().map(f64::from)
    } else {
        text.parse::<f64>().ok()
    };
    value.is_finite() && parsed == Some(value)
}

fn snapshot(s: &AppState) -> Result<Json, String> {
    if s.running || s.paused || s.interface_edit.is_some() {
        return Err("Editor busy: stop Play and finish editing first".into());
    }
    let open = s.open.as_ref().ok_or("No project: open a project")?;
    check_exclusive(s, open)?;
    if open.project.checkpoint.is_some() {
        return Err("Checkpoint room: use Code or Checkpoints".into());
    }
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
    for (location, text) in &s.invalid_field_buffers {
        let committed = p
            .scenes
            .iter()
            .flat_map(|scene| &scene.actors)
            .any(|actor| {
                matches!(actor.graph.value_at(location), Some(Value::Number { value })
                if matches_number(text, actor.graph.location_requires_integer(location), value))
            });
        if !committed {
            return Err(
                "Unfinished number: finish editing the block and save before comparing".into(),
            );
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_committed_numeric_spellings_are_safe_for_review() {
        assert!(matches_number("2.00", false, 2.));
        assert!(matches_number("02", true, 2.));
        assert!(!matches_number("2.0", true, 2.));
        assert!(!matches_number("-", false, 2.));
        assert!(!matches_number("1", false, 2.));
        assert!(!matches_number("inf", false, f64::INFINITY));
    }
}

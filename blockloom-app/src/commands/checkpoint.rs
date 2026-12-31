//! A checkpoint room runs only from the owner's saved project, in its own native player.

use super::{
    AppHandle, AppState, Backend, BuildRequest, LogLine, OpenProject, RuntimeHandle, SharedState,
    check_access, create_folder, emit, lock, push_undo, save_open,
};
use blockloom_core::{
    build,
    checkpoint_room::{self, Spec},
    project,
    systems::{self, GameSystem},
};
use std::{io::Write, path::Path, sync::atomic::Ordering};

pub(crate) fn spec(value: &serde_json::Value) -> Result<Spec, String> {
    let invalid =
        "Invalid room permissions: use an object with scenario and all four permission flags";
    let spec = serde_json::from_value::<Spec>(value.clone()).map_err(|_| invalid)?;
    if serde_json::to_value(&spec).as_ref().ok() != Some(value) {
        return Err(invalid.into());
    }
    Ok(spec)
}

pub(crate) fn create(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    location: Option<String>,
    spec: Spec,
    discard: bool,
) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("Missing project name: give the room a name".into());
    }
    let project = checkpoint_room::create(name.trim(), spec)?;
    create_folder(state, app, project, location, None, discard)
}

pub(crate) fn enable_scene(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    project_id: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let open = owner(&s)?;
    if !Path::new(&path).is_absolute()
        || open.dir.to_str() != Some(path.as_str())
        || open.project.id != project_id
        || open.saved_room.is_some()
        || open.project.checkpoint.is_some()
    {
        return Err("Different project: select the current ordinary 2D project".into());
    }
    if open.dirty.load(Ordering::SeqCst) || !open.tracker.unsaved.is_empty() {
        return Err("Unsaved changes: save the project before enabling checkpoints".into());
    }
    let (project, revision) =
        project::enable_checkpoint_scene(&open.project, &open.dir, open.loaded_revision(), || {
            owner(&s).map(drop)
        })?;
    let open = s.open.as_mut().unwrap();
    open.project = project;
    open.revision.store(revision, Ordering::SeqCst);
    open.save_due = None;
    super::loaded_from_disk(&mut s);
    s.interface_layout = None;
    s.interface_design = None;
    s.preview_port = None;
    s.selected_actor = s
        .actor_id()
        .or_else(|| s.project()?.actors.first().map(|a| a.id.clone()));
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn edit(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    expected: Spec,
    spec: Spec,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let open = owner(&s)?;
    if open.dir.to_string_lossy() != path || open.project.checkpoint.as_ref() != Some(&expected) {
        return Err("Checkpoint project changed: reopen the room settings".into());
    }
    let saved = project::read_project_dir(&open.dir)?;
    if saved.id != open.project.id || saved.checkpoint.as_ref() != Some(&expected) {
        return Err("Saved checkpoint permissions changed: reopen the project".into());
    }
    if expected.scenario != spec.scenario {
        return Err("Different room: create a new checkpoint project for that scenario".into());
    }
    if expected == spec {
        return Ok(());
    }
    let mut next = open.project.clone();
    next.checkpoint = Some(spec);
    checkpoint_room::validate(&next)?;
    push_undo(&mut s);
    *s.project_mut().unwrap() = next;
    let result = save_open(&mut s);
    emit(app, &mut s);
    result
}

pub(super) fn require_world(s: &AppState) -> Result<(), String> {
    if s.project().is_some_and(|p| p.checkpoint.is_some()) {
        return Err("Checkpoint room: use a regular project for these world controls".into());
    }
    Ok(())
}

// A block handler can be incomplete between drops. Validate its actor independently.
pub(super) fn check_scene<R>(
    s: &AppState,
    change: impl FnOnce(&mut project::Project) -> Result<R, String>,
) -> Result<(), String> {
    if s.project()
        .and_then(|p| p.checkpoint.as_ref())
        .is_none_or(|spec| spec.scenario != checkpoint_room::Scenario::Scene)
    {
        return Ok(());
    }
    let mut next = owner(s)?.project.clone();
    change(&mut next)?;
    checkpoint_room::scene::validate_actors(&next)
}

pub(super) fn check_components<R>(
    s: &AppState,
    id: &str,
    change: impl FnOnce(&mut blockloom_core::components::Components) -> Result<R, String>,
) -> Result<(), String> {
    check_scene(s, |project| {
        let actor = project
            .actor_mut(id)
            .ok_or("Missing actor: select a current scene actor")?;
        change(&mut actor.components)
    })
}

pub(super) fn check_folder(dir: &Path) -> Result<(), String> {
    use blockloom_plugin_host::lock::{LOCAL_FILE, LOCK_FILE, PLUGINS_FILE};
    for name in [LOCK_FILE, PLUGINS_FILE, LOCAL_FILE] {
        match dir.join(name).symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(format!(
                    "Cannot check {name} ({e}): check project permissions"
                ));
            }
            Ok(_) => {
                return Err(format!(
                    "Found {name}: use a checkpoint project without plugins"
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn owner(s: &AppState) -> Result<&OpenProject, String> {
    let open = s
        .open
        .as_ref()
        .ok_or("No project: open a checkpoint room")?;
    if s.running || s.paused || s.interface_edit.is_some() || !s.invalid_field_buffers.is_empty() {
        return Err("Checkpoint project is busy: stop Play and finish editing".into());
    }
    check_access(s, open)?;
    check_folder(&open.dir)?;
    if !open.plugins.is_empty() || !open.plugins.locked.is_empty() {
        return Err("Plugins are active: use a checkpoint project without plugins".into());
    }
    Ok(open)
}

pub(super) fn check_save(s: &AppState, open: &OpenProject) -> Result<(), String> {
    check_access(s, open)?;
    let saved = project::read_project_dir(&open.dir)?;
    if saved.id != open.project.id
        || saved.checkpoint != open.saved_room
        || saved.checkpoint.as_ref().map(|spec| spec.scenario)
            != open.project.checkpoint.as_ref().map(|spec| spec.scenario)
    {
        return Err(
            "Checkpoint identity or permissions changed: reopen the project before saving".into(),
        );
    }
    Ok(())
}

// Create only a new source. Attaching an existing file goes through set_systems.
pub(super) fn create_system(
    s: &mut AppState,
    app: &AppHandle,
    id: Option<String>,
    scenes: Option<Vec<String>>,
    language: blockloom_core::script::lang::Language,
) -> Result<GameSystem, String> {
    let open = owner(s)?;
    if !language.is_rust() || scenes.is_some_and(|scenes| !scenes.is_empty()) {
        return Err("Unsupported system: choose project-wide Rust controls".into());
    }
    let bindings = checkpoint_room::bindings(&open.project)?;
    let key = ('j'..='z')
        .chain('a'..='i')
        .find(|c| checkpoint_room::shortcut(*c) && !bindings.contains_key(&c.to_string()))
        .ok_or("No free key: remove one letter binding on Controls")?;
    let system = GameSystem::new(
        id.as_deref().unwrap_or("controls"),
        "assets/scripts/controls.rs",
    );
    let mut next = open.project.clone();
    next.systems.push(system.clone());
    checkpoint_room::validate(&next)?;
    systems::validate(&next).map_err(|errors| errors.join("; "))?;
    for name in ["assets", "assets/scripts"] {
        let dir = open.dir.join(name);
        match std::fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e)
                if e.kind() == std::io::ErrorKind::AlreadyExists
                    && dir.symlink_metadata().is_ok_and(|m| m.is_dir()) => {}
            Err(e) => {
                return Err(format!(
                    "Cannot create {name} ({e}): check the folder and remove links"
                ));
            }
        }
    }
    let source = format!(
        r#"use blockloom::*;

fn event(game: &System, event: &Event) {{
    if let Event::Key(key) = event {{
        if key == "{key}" {{ game.checkpoint_command("save"); }}
    }}
}}

blockloom::export_system!(event = event);
"#
    );
    let mut file = std::fs::File::create_new(open.dir.join(&system.path)).map_err(|e| {
        format!("Cannot create controls.rs ({e}): check permissions or attach the existing file")
    })?;
    file.write_all(source.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("Cannot save controls.rs ({e}): check the file and free space"))?;
    drop(file);
    checkpoint_room::prepare(&next, &open.dir)?;
    check_access(s, open)?;
    push_undo(s);
    *s.project_mut().unwrap() = next;
    let result = save_open(s);
    emit(app, s);
    result.map(|()| system)
}

pub(super) fn save_for_play(s: &mut AppState) -> Result<String, String> {
    let open = owner(s)?;
    checkpoint_room::validate(&open.project)?;
    if project::read_project_dir(&open.dir)?.checkpoint != open.project.checkpoint {
        return Err("Saved checkpoint permissions changed: review and reopen the project".into());
    }
    save_open(s)?;
    let open = owner(s)?;
    let saved = project::read_project_dir(&open.dir)?;
    if open.project != saved {
        return Err(
            "Checkpoint project changed on disk: review the saved project and reopen it".into(),
        );
    }
    let prepared = checkpoint_room::prepare(&saved, &open.dir)?;
    check_access(s, open)?;
    checkpoint_room::preview_receipt(
        &prepared,
        blockloom_core::sync::own_pid(),
        &s.session_id,
        open.loaded_revision(),
    )
}

pub(super) fn play(
    backend: &Backend,
    s: &mut AppState,
    app: &AppHandle,
    headset: bool,
) -> Result<(), String> {
    if headset {
        return Err("Checkpoint rooms need a desktop window: use Play without VR".into());
    }
    let receipt = save_for_play(s)?;
    let open = owner(s)?;
    s.runtime = Some(RuntimeHandle::checkpoint(
        backend.clone(),
        &open.dir,
        &open.project.id,
        open.loaded_revision(),
        &receipt,
    )?);
    s.status = None;
    s.interface_layout = None;
    s.interface_design = None;
    s.log.clear();
    s.running = true;
    emit(app, s);
    Ok(())
}

pub(super) fn targets() -> Result<Vec<build::TargetStatus>, String> {
    let target = build::host().ok_or("Unknown desktop: build on a supported desktop")?;
    let ready = build::player_for(target, &blockloom_protocol::runtime_path()).is_some();
    Ok(vec![build::TargetStatus {
        triple: target.triple.into(),
        label: target.label.into(),
        host: true,
        ready,
        note: if ready {
            "Offline checkpoint player on this desktop".into()
        } else {
            build::missing_player(target)
        },
        fast_ready: false,
        fast_note: "Key commands are checked before packaging".into(),
        hdr: false,
        hdr_note: "The checkpoint player uses SDR".into(),
        look2d_note: String::new(),
        download_mib: None,
    }])
}

// No native script compilation, plugin hooks, platform installs or editor save data.
pub(super) fn build_room(
    state: &SharedState,
    app: &AppHandle,
    request: BuildRequest,
) -> Result<build::Build, String> {
    let BuildRequest {
        project,
        dir,
        target,
        params,
        engine_player,
    } = request;
    let super::BuildPlayer::Checkpoint(receipt) = engine_player else {
        return Err("Missing checkpoint authorization: start the build again".into());
    };
    build::check_checkpoint_target(&project, target, params.dedicated)?;
    {
        let s = lock(state)?;
        let open = owner(&s)?;
        if open.dir != dir || open.project != project {
            return Err("Checkpoint project changed: start the build again".into());
        }
    }
    let player = build::player_for(target, &blockloom_protocol::runtime_path())
        .ok_or_else(|| build::missing_player(target))?;
    blockloom_core::build_control::step("Building the offline checkpoint room")?;
    let built = build::build(
        &project,
        &dir,
        target,
        &player,
        Path::new(&params.path),
        build::BuildOptions {
            checkpoint_receipt: Some(receipt),
            sdr_only: true,
            ..Default::default()
        },
    )?;
    let mut s = lock(state)?;
    s.push_log(LogLine::say(
        "Blockloom".into(),
        format!(
            "Built {} for {} in {}",
            project.name,
            target.label,
            built.dir.display()
        ),
    ));
    emit(app, &mut s);
    Ok(built)
}

#[cfg(test)]
mod tests;

//! Every command the editor can issue. Each one locks state, checkpoints undo
//! where an edit is undoable, changes the document, saves it, and publishes a
//! fresh snapshot - in that order, so the frontend never sees a half-applied
//! edit.

use crate::runtime::RuntimeHandle;
use crate::state::{
    AppState, EditSession, InstrPath, LogLine, OpenProject, SharedState, StateDto, SyncDto,
    ValueLocation, state_dto, sync_dto,
};
use crate::{AppHandle, Backend};
use blockloom_core::android;
use blockloom_core::assets;
use blockloom_core::blocks::{
    ActorGraph, BlockPiece, BlockShape, DictEntry, Fragment, Instruction, InstructionKind,
    ListItem, match_call_kind, normalize_block_color, resolve_dict_reporters,
    resolve_list_reporters,
};
use blockloom_core::build;
use blockloom_core::codegen;
use blockloom_core::components::{ActorComponent, Components};
use blockloom_core::export;
use blockloom_core::fog::Fog;
use blockloom_core::library;
use blockloom_core::lightning::Lightning;
use blockloom_core::material::GraphEffect;
use blockloom_core::nav::NavSettings;
use blockloom_core::pipeline;
use blockloom_core::project::{self, Actor, Project};
use blockloom_core::resources::{self, ResourceIndex};
use blockloom_core::scene::{
    Camera, DisplayOutput, Lighting, Mode, Physics, Placement, PostProcess, Visual,
};
use blockloom_core::scene_components::{SceneComponent, SceneComponents};
use blockloom_core::script;
use blockloom_core::script::lang;
use blockloom_core::sky::{Sky, SkyKind};
use blockloom_core::sound::SoundMixer;
use blockloom_core::sync;
use blockloom_core::sync::LockInfo;
use blockloom_core::value::{Evaluated, Value};
use blockloom_core::wind::Wind;
use blockstitch_core::editor::{
    Created, EditCommand, EditContext, EditError, EditOutcome, ValueDestination,
    apply_buffer_effects, prune_value_buffers,
};
use blockstitch_core::value::operator_kind;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::sync::atomic::Ordering;

mod adapter_check;
pub(crate) mod captures;
pub(crate) mod checkpoint;
mod cloth;
pub(crate) mod coedit;
pub(crate) mod corridors;
pub(crate) mod creature_kit;
pub(crate) mod creatures;
pub(crate) mod cutscenes;
pub(crate) mod dense;
pub(crate) mod environments;
pub(crate) mod layout;
pub(crate) mod machines;
pub(crate) mod materials;
pub(crate) mod physics;
pub(crate) mod plugins;
pub(crate) mod portals;
pub(crate) mod prefabs;
pub(crate) mod problems;
pub(crate) mod registry;
mod review;
pub(crate) mod screens;
pub(crate) mod sfx;
mod skill;
pub(crate) mod version_control;
pub(crate) mod worldgen;

type Guard<'a> = MutexGuard<'a, AppState>;

fn lock(state: &SharedState) -> Result<Guard<'_>, String> {
    state.lock().map_err(|e| e.to_string())
}

/// Makes the edit that follows one undo step.
fn push_undo(s: &mut AppState) {
    push_undo_for(s, None);
}

/// [`push_undo`] for an edit that coalesces with the keystrokes already in
/// progress at `session` - they all join one step.
fn push_undo_for(s: &mut AppState, session: Option<EditSession>) {
    if let Some(open) = &mut s.open {
        open.tracker.checkpoint(&open.project, session);
    }
}

/// Files whatever changed since the last commit: undo, unsaved files and
/// what the frontend is owed. Saves and snapshots call it, so a command
/// never has to.
fn commit(s: &mut AppState) {
    prefabs::mark_overrides(s);
    materials::mark_overrides(s);
    environments::mark_overrides(s);
    corridors::settle(s, blockloom_core::corridor::Look::Source);
    if let Some(open) = &mut s.open {
        open.tracker.commit(&open.project);
    }
}

/// Writes what changed since the last save to the project's folder, tracking
/// the new revision. A failed save marks the copy dirty, which is what makes
/// the next reload a conflict with a choice instead of a quiet overwrite.
fn save_open(s: &mut AppState) -> Result<(), String> {
    commit(s);
    if let Some(open) = &s.open
        && (open.saved_room.is_some() || open.project.checkpoint.is_some())
        && !open.tracker.unsaved.is_empty()
        && let Err(error) = checkpoint::check_save(s, open)
    {
        open.dirty.store(true, Ordering::SeqCst);
        s.open.as_mut().unwrap().save_due = None;
        return Err(error);
    }
    let session = s.session_id.clone();
    let Some(open) = &mut s.open else {
        return Ok(());
    };
    open.save_due = None;
    let unsaved = &open.tracker.unsaved;
    if unsaved.is_empty() {
        return Ok(());
    }
    let written = s.layout.before_save(open, &session).and_then(|()| {
        project::save_project_parts(
            &open.project,
            &open.dir,
            unsaved.everything || unsaved.index,
            |scene| unsaved.everything || unsaved.scenes.contains(&scene.id),
        )
    });
    match written {
        Ok(revision) => {
            if let Some(revision) = revision {
                open.revision.store(revision, Ordering::SeqCst);
            }
            open.saved_room = open.project.checkpoint.clone();
            open.tracker.unsaved = Default::default();
            open.dirty.store(false, Ordering::SeqCst);
            open.touched.store(sync::now_secs(), Ordering::SeqCst);
            sync::refresh_heartbeat(&open.dir, &session, "");
            Ok(())
        }
        Err(e) => {
            open.dirty.store(true, Ordering::SeqCst);
            Err(e)
        }
    }
}

/// Commits a document just read off disk: undoable like any edit, but
/// nothing about it is owed to the disk.
fn loaded_from_disk(s: &mut AppState) {
    // A preview can only serve the permission set it opened.
    if s.runtime.as_ref().is_some_and(RuntimeHandle::is_checkpoint)
        || s.project().is_some_and(|p| p.checkpoint.is_some())
    {
        s.runtime = None;
        s.running = false;
        s.paused = false;
        s.status = None;
    }
    s.layout.clear();
    commit(s);
    if let Some(open) = &mut s.open {
        // An ordinary edit must never undo a reader guard, including after a live reload.
        if open.saved_room.as_ref().map(|spec| spec.scenario)
            != open.project.checkpoint.as_ref().map(|spec| spec.scenario)
        {
            open.tracker.reset(&open.project);
        }
        open.saved_room = open.project.checkpoint.clone();
        open.tracker.portal_revision = portals::new_revision();
        open.tracker.unsaved = Default::default();
    }
}

/// Writes every file of the open project, whatever changed: an explicit Save.
fn save_everything(s: &mut AppState) -> Result<(), String> {
    commit(s);
    if let Some(open) = &mut s.open {
        open.tracker.unsaved.everything = true;
    }
    save_open(s)
}

/// [`save_open`] for an edit: failures are logged, not surfaced, since an
/// unwritable folder shouldn't stop the editor working. With a save delay
/// the edit is only marked owed, and [`save_if_due`] writes it once edits
/// go quiet (or `IDLE_SAVE_LONGEST` after the first, during a long drag).
fn auto_save(s: &mut AppState) {
    // Grouped block edits can leave an incomplete handler until the batch ends.
    if s.open
        .as_ref()
        .is_some_and(|open| open.project.checkpoint.is_some() && open.tracker.in_group())
    {
        commit(s);
        if let Some(open) = &s.open
            && !open.tracker.unsaved.is_empty()
        {
            open.dirty.store(true, Ordering::SeqCst);
        }
        return;
    }
    let Some(delay) = s.save_delay else {
        flush_save(s);
        return;
    };
    commit(s);
    let Some(open) = &mut s.open else {
        return;
    };
    if open.tracker.unsaved.is_empty() {
        return;
    }
    // Owed to the disk: a reload now would lose it, like a failed save.
    open.dirty.store(true, Ordering::SeqCst);
    let now = std::time::Instant::now();
    let first = open.save_due.map_or(now, |(_, first)| first);
    let due = (now + delay).min(first + IDLE_SAVE_LONGEST);
    open.save_due = Some((due, first));
}

/// Writes whatever edits are owed now: Play, Build and Close, and the idle
/// timer. Failures are logged.
fn flush_save(s: &mut AppState) {
    if let Err(e) = save_open(s) {
        tracing::warn!("Couldn't save the project: {e}");
    }
}

/// How often the idle saver looks, and the longest edits wait while they
/// keep coming.
pub(crate) const IDLE_SAVE_TICK: std::time::Duration = std::time::Duration::from_millis(250);
const IDLE_SAVE_LONGEST: std::time::Duration = std::time::Duration::from_secs(10);

/// Saves the owed edits once their deadline has passed.
pub(crate) fn save_if_due(state: &SharedState, app: &AppHandle) {
    let Ok(mut s) = state.lock() else {
        return;
    };
    let due = s
        .open
        .as_ref()
        .and_then(|open| open.save_due)
        .is_some_and(|(due, _)| std::time::Instant::now() >= due);
    if due {
        flush_save(&mut s);
        // The snapshot's dirty flag moved.
        emit(app, &mut s);
    }
}

/// Touches our owner lock's heartbeat, throttled so chatty commands (a key
/// press, a forwarded mouse move) don't rewrite the file each time. Runs on
/// every dispatch, so an idle-but-alive backend keeps looking alive.
pub(crate) fn note_activity(state: &SharedState) {
    let Ok(s) = state.lock() else {
        return;
    };
    let Some(open) = &s.open else {
        return;
    };
    if !open.owns_lock {
        return;
    }
    let now = sync::now_secs();
    if now.saturating_sub(open.touched.load(Ordering::SeqCst)) < sync::HEARTBEAT_TOUCH_EVERY_SECS {
        return;
    }
    if sync::refresh_heartbeat(&open.dir, &s.session_id, "") {
        open.touched.store(now, Ordering::SeqCst);
    }
}

/// Reloads the open project straight off disk when another side saved since
/// this backend last wrote or loaded. Every edit already hits disk on
/// landing, so an idle backend is never dirty and just follows along; a
/// dirty one keeps its unsaved work and reports the conflict instead. The
/// reload checkpoints first, so it stays undoable, and the undo history
/// itself is never merged - each side keeps its own.
pub(crate) fn poll_live_reload(backend: &Backend) {
    let mut s = match backend.state.lock() {
        Ok(s) => s,
        Err(_) => return,
    };
    let (dir, loaded, dirty) = match &s.open {
        Some(open) => (
            open.dir.clone(),
            open.loaded_revision(),
            open.dirty.load(Ordering::SeqCst),
        ),
        None => return,
    };
    if dirty {
        return;
    }
    let disk = sync::read_revision(&dir);
    if disk <= loaded {
        return;
    }
    let project = match project::read_project_dir(&dir) {
        Ok(project) => project,
        Err(e) => {
            tracing::warn!("Couldn't reload the project: {e}");
            return;
        }
    };
    push_undo(&mut s);
    if let Some(open) = s.open.as_mut() {
        open.project = project;
        open.revision.store(disk, Ordering::SeqCst);
    }
    loaded_from_disk(&mut s);
    // The other side may have changed packages as well as the document.
    plugins::reload(&mut s, false);
    sync_runtime(&mut s);
    emit(&backend.app, &mut s);
}

/// Regenerates the analysis project rust-analyzer opens: the root `Cargo.toml`
/// plus the `blockloom` crate under `.blockloom/ide/`. Analysis-only, so a
/// failure is a warning rather than a refused edit.
fn sync_ide(dir: &Path) {
    if let Err(e) = script::ide::sync_ide_project(dir) {
        tracing::warn!("Couldn't sync the script IDE project: {e}");
    }
}

/// Whether `path` is a script file or lives under the scripts folder, which is
/// when an asset change means the analysis project needs regenerating.
fn touches_scripts(path: &str) -> bool {
    let path = path.replace('\\', "/");
    path == script::SCRIPTS_DIR
        || path.starts_with(&format!("{}/", script::SCRIPTS_DIR))
        || (path.ends_with(".rs") && script::is_valid_path(&path))
}

fn emit(app: &AppHandle, s: &mut AppState) {
    commit(s);
    app.publish(s);
}

/// The open actor's canvas - what almost every canvas command edits.
fn graph_mut(s: &mut AppState) -> Option<&mut ActorGraph> {
    let id = s.actor_id()?;
    Some(&mut s.project_mut()?.actor_mut(&id)?.graph)
}

/// Runs one typed edit on the open actor's canvas. Only an accepted,
/// changing edit checkpoints the project and saves; buffers follow the
/// outcome either way.
fn run_edit(
    s: &mut AppState,
    command: EditCommand<InstructionKind>,
) -> Result<EditOutcome, EditError> {
    let missing = EditError::Missing("No actor is open: pick one in the actor list");
    let prepared = graph_mut(s)
        .ok_or(missing.clone())?
        .prepare_edit(command, &EditContext::default())?;
    if prepared.changes() {
        push_undo_for(s, prepared.coalesce().cloned());
    }
    let outcome = graph_mut(s).ok_or(missing)?.commit_edit(prepared);
    apply_buffer_effects(&mut s.invalid_field_buffers, &outcome.buffers);
    if outcome.changed {
        auto_save(s);
    }
    Ok(outcome)
}

/// The variable values a reporter or a dropped value block is evaluated
/// against: the open actor's own, over the project's globals.
fn env(s: &AppState) -> HashMap<String, Evaluated> {
    match (s.project(), s.actor_id()) {
        (Some(project), Some(actor)) => project.env_for(&actor),
        _ => HashMap::new(),
    }
}

/// The list contents a reporter preview reads: the open actor's own, over
/// the project's shared ones - the same shadowing rule a run uses.
fn lists_env(s: &AppState) -> HashMap<String, Vec<ListItem>> {
    match (s.project(), s.actor_id()) {
        (Some(project), Some(actor)) => {
            let mut merged: HashMap<String, Vec<ListItem>> = project
                .global_lists
                .iter()
                .map(|list| (list.name.clone(), list.items.clone()))
                .collect();
            merged.extend(
                project
                    .actor(&actor)
                    .map(|actor| actor.graph.list_values())
                    .unwrap_or_default(),
            );
            merged
        }
        _ => HashMap::new(),
    }
}

/// The dict contents a reporter preview reads: the open actor's own, over
/// the project's shared ones - the same shadowing rule a run uses.
fn dicts_env(s: &AppState) -> HashMap<String, Vec<DictEntry>> {
    match (s.project(), s.actor_id()) {
        (Some(project), Some(actor)) => {
            let mut merged: HashMap<String, Vec<DictEntry>> = project
                .global_dicts
                .iter()
                .map(|dict| (dict.name.clone(), dict.entries.clone()))
                .collect();
            merged.extend(
                project
                    .actor(&actor)
                    .map(|actor| actor.graph.dict_values())
                    .unwrap_or_default(),
            );
            merged
        }
        _ => HashMap::new(),
    }
}

// ─── State ─────────────────────────────────────────────────────────────────

pub(crate) fn get_state(state: &SharedState) -> Result<StateDto, String> {
    let s = lock(state)?;
    Ok(state_dto(&s))
}

/// Every block and value slot, as one JSON document an agent can author
/// against. No state: the vocabulary is the same in any project.
pub(crate) fn block_vocabulary() -> Result<serde_json::Value, String> {
    Ok(blockloom_core::vocabulary::block_vocabulary())
}

// ─── Projects ──────────────────────────────────────────────────────────────

/// Whether another app (the Hub) asked this editor to come to the front since
/// the last call. The request is a file in the open project's folder, so it
/// reaches whichever editor owns the project.
pub(crate) fn take_focus_request(state: &SharedState) -> Result<bool, String> {
    let s = lock(state)?;
    let Some(open) = &s.open else {
        return Ok(false);
    };
    if !open.owns_lock {
        return Ok(false);
    }
    let file = open.dir.join(".blockloom").join("focus.json");
    let Ok(text) = std::fs::read_to_string(&file) else {
        return Ok(false);
    };
    let _ = std::fs::remove_file(&file);
    let asked = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v["requested_at"].as_u64())
        .unwrap_or(0);
    Ok(sync::now_secs().saturating_sub(asked) < 15)
}

/// What one poll of the Hub's channel turned up.
#[derive(Debug, Default, serde::Serialize)]
pub(crate) struct HubPoll {
    /// The Hub asked this window to come to the front.
    pub focus: bool,
    /// A request to open or create a project, for the window to carry out and
    /// then answer with `hub_reply`.
    pub open: Option<blockloom_core::hub::Request>,
}

/// The editor's side of the Hub channel, once per poll: publish what is open
/// (so the Hub can tell an idle editor from a busy one), take a focus
/// request, and, while at the Dashboard, take a request to open a project.
/// A request that arrives while a project is open is refused, not queued.
pub(crate) fn hub_poll(state: &SharedState) -> Result<HubPoll, String> {
    let dir = blockloom_core::hub::editors_dir();
    let open_dir = lock(state)?.open.as_ref().map(|o| o.dir.clone());
    blockloom_core::hub::publish_presence(&dir, open_dir.as_deref());
    let mut poll = HubPoll {
        focus: take_focus_request(state)?,
        open: None,
    };
    if let Some(request) = blockloom_core::hub::take_request(&dir) {
        if open_dir.is_some() {
            blockloom_core::hub::publish_reply(
                &dir,
                &request.id,
                Err("That editor already has a project open.".to_string()),
            );
        } else {
            poll.open = Some(request);
        }
    }
    Ok(poll)
}

/// Answers a request `hub_poll` handed over.
pub(crate) fn hub_reply(id: &str, error: Option<String>) -> Result<(), String> {
    blockloom_core::hub::publish_reply(
        &blockloom_core::hub::editors_dir(),
        id,
        match error {
            Some(error) => Err(error),
            None => Ok(()),
        },
    );
    Ok(())
}

/// Re-reads the project list, so a project the Hub added (or another editor
/// forgot) shows up without a restart. Emits only when a card changed.
pub(crate) fn refresh_library(state: &SharedState, app: &AppHandle) -> Result<(), String> {
    let mut s = lock(state)?;
    let before = crate::state::library_dtos(&s);
    s.library = library::list();
    if crate::state::library_dtos(&s) != before {
        emit(app, &mut s);
    }
    Ok(())
}

/// What opening a folder decided about sharing it.
#[derive(serde::Serialize)]
pub(crate) struct OpenReport {
    /// Opened while a live owner held the folder: this copy shares the files
    /// and reloads their saves. Only one copy that way, no merge problem.
    pub(crate) attached: bool,
    /// Took the owner lock off a live backend explicitly (`force`).
    pub(crate) took_over: bool,
    /// Who owns the folder, when someone else got there first.
    pub(crate) owner: Option<LockInfo>,
    /// Why this open deserves a second thought, if it does.
    pub(crate) warning: Option<String>,
}

/// Starts the error a refused close carries, which the Dashboard looks for to
/// offer retry or discard.
pub(crate) const SAVE_FAILED: &str = "save-failed:";
/// Starts the error an open refused over the project's editor.
pub(crate) const WRONG_EDITOR: &str = "wrong-editor:";

fn check_access(s: &AppState, open: &OpenProject) -> Result<(), String> {
    check_exclusive(s, open)?;
    if open.loaded_revision() == 0 {
        return Err("The project changed on disk: review the changes and reopen it".into());
    }
    Ok(())
}

fn check_exclusive(s: &AppState, open: &OpenProject) -> Result<(), String> {
    let ours = sync::read_lock(&open.dir)
        .is_some_and(|l| l.session == s.session_id && l.pid == sync::own_pid());
    if !ours
        || !open.owns_lock
        || open.attached
        || open.tracker.coedit.is_some()
        || open.tracker.in_group()
    {
        return Err("Shared or busy project: finish the edit and reopen as the sole owner".into());
    }
    let revision = sync::read_revision(&open.dir);
    if open.project.checkpoint.is_some() && (open.loaded_revision() == 0 || revision == 0) {
        return Err(
            "Missing or unreadable checkpoint revision: restore .blockloom/revision.json or import the source as a new project".into(),
        );
    }
    if revision != open.loaded_revision() {
        return Err("The project changed on disk: review the changes and reopen it".into());
    }
    Ok(())
}

/// Our claim on a folder we are about to own.
fn owner_lock(session: &str) -> LockInfo {
    LockInfo {
        pid: sync::own_pid(),
        session: session.to_string(),
        heartbeat: sync::now_secs(),
        app: "blockloom".to_string(),
    }
}

/// Opens the project in `dir`, replacing whatever was open. The Dashboard's
/// cards and its "Open a folder" both land here. When a live backend owns the
/// folder this one attaches instead of forking a silent second copy - unless
/// `force` takes the lock off it explicitly, never silently. A project the Hub
/// bound to another editor is refused unless `other_editor` says to open it
/// here anyway (the document is copied aside first, and `rebind` makes this
/// editor the project's from then on); a failed save of the open project is
/// refused unless `discard`.
pub(crate) fn open_project(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    force: bool,
    other_editor: bool,
    discard: bool,
    rebind: bool,
) -> Result<OpenReport, String> {
    let dir = std::path::PathBuf::from(path);
    // Reopening the open project reads its folder, so owed edits go first.
    flush_save(&mut *lock(state)?);
    if let Some(why) = blockloom_core::hub::conflict(&dir) {
        if !other_editor {
            return Err(format!("{WRONG_EDITOR} {why}"));
        }
        // Opening is what may migrate the document, so keep the old one.
        blockloom_core::hub::backup_document(&dir)?;
    }
    layout::recover(&dir, &lock(state)?.session_id)?;
    let mut project = project::read_project_dir(&dir)?;
    // Booting a project loads its default scene, not wherever the last
    // editor left off.
    if project.checkpoint.is_none() {
        project.active_scene = project.boot_scene_id();
    }
    let disk_revision = sync::read_revision(&dir);
    let plugin_notice = if project.checkpoint.is_some() {
        checkpoint::check_folder(&dir)?;
        None
    } else {
        let session = lock(state)?.session_id.clone();
        if sync::live_owner(&dir, &session).is_none() {
            crate::commands::plugins::auto_sync(&dir).unwrap_or_else(|error| {
                Some(format!("Some plugins still need installing: {error}"))
            })
        } else {
            None
        }
    };
    let mut s = lock(state)?;
    let session = s.session_id.clone();
    close_open_project(&mut s, !discard)?;
    if rebind && let Err(e) = blockloom_core::hub::rebind(&dir) {
        tracing::warn!("Couldn't record the project's editor: {e}");
    }
    library::remember(&dir);
    let owner = sync::live_owner(&dir, &session);
    let (owns_lock, attached, took_over, warning) = match &owner {
        Some(live) if !force => (
            false,
            true,
            false,
            Some(format!(
                "That folder is open in another Blockloom (session {}), so this copy shares its files and follows its saves. Pass force=true to take it over, or drive the editor directly with blockloom-shell --attach.",
                live.session
            )),
        ),
        other => {
            let held = sync::write_lock(&dir, &owner_lock(&session)).is_ok();
            if !held {
                tracing::warn!("Couldn't write the owner lock for {}", dir.display());
            }
            (held, false, other.is_some(), None)
        }
    };
    s.interface_edit = None;
    s.workbench_rehearsal = None;
    s.workbench_status = None;
    s.open = Some(OpenProject::new(
        project,
        dir.clone(),
        disk_revision,
        owns_lock,
        attached,
    ));
    if (s.project()).is_some_and(|p| p.checkpoint.is_none()) {
        dense::refresh(&s.dense, &dir);
    }
    if let Some(message) = plugin_notice {
        s.push_log(LogLine::with_kind("info".into(), "Plugins".into(), message));
    }
    s.library = library::list();
    if let Some(dir) = s.project_dir().map(Path::to_path_buf)
        && s.project().is_some_and(|p| p.checkpoint.is_none())
    {
        sync_ide(&dir);
        if owns_lock && !attached {
            reindex(&dir);
            // A prefab edited outside the editor reaches its instances.
            let changed = s
                .open
                .as_mut()
                .map(|open| {
                    prefabs::sync_instances(&mut open.project, &dir, None)
                        + materials::sync_instances(&mut open.project, &dir, None)
                        + environments::sync_scenes(&mut open.project, &dir, None)
                })
                .unwrap_or(0);
            if corridors::refresh(&mut s) || changed > 0 {
                auto_save(&mut s);
            }
        }
        // Undo is empty on open, so grids nothing names can go. Another
        // owner's history might still name some.
        if owns_lock
            && !attached
            && let Some(project) = s.project()
        {
            let keep = blockloom_core::terrain::store::kept_names(project);
            if let Err(e) = blockloom_core::terrain::store::prune(&dir, &keep) {
                tracing::warn!("Couldn't tidy the terrain store: {e}");
            }
            corridors::tidy(project, &dir);
            captures::tidy(project, &dir);
        }
    }
    emit(app, &mut s);
    Ok(OpenReport {
        attached,
        took_over,
        owner,
        warning,
    })
}

/// Makes a project folder under `location` - named after the project, since
/// the app owns the folder name - and opens it.
pub(crate) fn create_project(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    location: Option<String>,
    mode: Mode,
    sample: Option<String>,
    discard: bool,
) -> Result<(), String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Give the project a name".to_string());
    }
    let project = match sample.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(sample) => blockloom_core::physics::sample::build(sample, &name, mode)?,
        None => Project::starter(name, mode),
    };
    create_folder(state, app, project, location, sample, discard)
}

fn create_folder(
    state: &SharedState,
    app: &AppHandle,
    project: Project,
    location: Option<String>,
    sample: Option<String>,
    discard: bool,
) -> Result<(), String> {
    let parent = location
        .map(|location| std::path::PathBuf::from(location.trim()))
        .filter(|location| !location.as_os_str().is_empty())
        .unwrap_or_else(project::default_projects_dir);
    // Some take seconds to draw, and nothing should wait for that.
    let files = (sample.as_deref().map(str::trim))
        .map_or_else(Vec::new, blockloom_core::physics::sample::files);
    let mut s = lock(state)?;
    // Before the folder exists, so a refused close leaves nothing behind.
    close_open_project(&mut s, !discard)?;
    let dir = project::create_project(&project, &parent)?;
    for (relative, bytes) in files {
        let file = dir.join(&relative);
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        std::fs::write(&file, bytes).map_err(|e| format!("{relative}: {e}"))?;
    }
    reindex(&dir);
    blockloom_core::hub::bind_new_project(&dir);
    let session = s.session_id.clone();
    library::remember(&dir);
    let revision = sync::read_revision(&dir);
    let owns_lock = sync::write_lock(&dir, &owner_lock(&session)).is_ok();
    s.interface_edit = None;
    s.workbench_rehearsal = None;
    s.workbench_status = None;
    s.open = Some(OpenProject::new(
        project,
        dir.clone(),
        revision,
        owns_lock,
        false,
    ));
    dense::refresh(&s.dense, &dir);
    // A sample's copies of its prefabs learn the ids the files just got.
    let linked = s.open.as_mut().map_or(0, |open| {
        prefabs::sync_instances(&mut open.project, &dir, None)
    });
    if corridors::refresh(&mut s) || linked > 0 {
        auto_save(&mut s);
    }
    s.library = library::list();
    if let Some(dir) = s.project_dir().map(Path::to_path_buf) {
        sync_ide(&dir);
    }
    emit(app, &mut s);
    drop(s);
    match sample.as_deref().map(str::trim) {
        Some(sample) if captures::samples::is_captured(sample) => {
            captures::samples::lay_out(state, app, sample)
        }
        _ => Ok(()),
    }
}

/// Saves the open project and goes back to the Dashboard. When the save fails
/// the project stays open, unless `discard` says to drop the unsaved work.
pub(crate) fn close_project(
    state: &SharedState,
    app: &AppHandle,
    discard: bool,
) -> Result<(), String> {
    let mut s = lock(state)?;
    close_open_project(&mut s, !discard)?;
    s.workbench_rehearsal = None;
    s.workbench_status = None;
    s.library = library::list();
    emit(app, &mut s);
    Ok(())
}

/// Drops a project from the Dashboard without touching the folder, so it can
/// be opened again later from wherever it is.
pub(crate) fn forget_project(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    discard: bool,
) -> Result<(), String> {
    let dir = std::path::PathBuf::from(path);
    let mut s = lock(state)?;
    if s.project_dir() == Some(dir.as_path()) {
        close_open_project(&mut s, !discard)?;
    }
    library::forget(&dir);
    s.library = library::list();
    emit(app, &mut s);
    Ok(())
}

/// Points a remembered project at the folder it now lives in, for an entry
/// whose folder went missing. Refuses a folder that isn't a project.
pub(crate) fn locate_project(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    folder: String,
) -> Result<(), String> {
    let (from, to) = (
        std::path::PathBuf::from(path),
        std::path::PathBuf::from(folder),
    );
    if !project::is_project_dir(&to) {
        return Err(format!("{} isn't a Blockloom project folder", to.display()));
    }
    let mut s = lock(state)?;
    library::moved(&from, &to);
    s.library = library::list();
    emit(app, &mut s);
    Ok(())
}

/// Deletes a project folder: into the OS trash, or for good with `permanent`.
/// Refuses a folder that isn't a project, so a stale entry can't take
/// something else with it.
pub(crate) fn delete_project(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    permanent: bool,
) -> Result<(), String> {
    let dir = std::path::PathBuf::from(path);
    let mut s = lock(state)?;
    // Another editor holding the folder is using it; never delete under it.
    if let Some(owner) = sync::live_owner(&dir, &s.session_id) {
        return Err(format!(
            "\"{}\" is open in another Blockloom (session {}). Close it there before deleting the project.",
            dir.display(),
            owner.session
        ));
    }
    // Discard rather than save: the folder is about to go.
    if s.project_dir() == Some(dir.as_path()) {
        close_open_project(&mut s, false)?;
    }
    if permanent {
        project::delete_project_dir(&dir)?;
    } else if dir.exists() {
        if !project::is_project_dir(&dir) {
            return Err(format!(
                "{} isn't a Blockloom project folder, so it wasn't deleted",
                dir.display()
            ));
        }
        blockloom_core::trash::move_to_trash(&dir)?;
    }
    library::forget(&dir);
    s.library = library::list();
    emit(app, &mut s);
    Ok(())
}

/// Renames the open project, and its folder with it.
pub(crate) fn set_project_name(
    state: &SharedState,
    app: &AppHandle,
    name: String,
) -> Result<(), String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Give the project a name".to_string());
    }
    let mut s = lock(state)?;
    if s.project().is_some_and(|p| p.checkpoint.is_some()) {
        checkpoint::owner(&s)?;
    }
    let Some(open) = &mut s.open else {
        return Ok(());
    };
    open.project.name = name.clone();
    let from = open.dir.clone();
    // Save first, so the rename moves a folder that already says the new name.
    // A failed save stops the rename rather than moving an unsaved project.
    if let Err(e) = save_open(&mut s) {
        return Err(format!(
            "{SAVE_FAILED} Couldn't save \"{name}\" to {}: {e}",
            from.display()
        ));
    }
    let Some(open) = &mut s.open else {
        return Ok(());
    };
    match project::rename_project_dir(&from, &name) {
        Ok(to) => {
            if to != from {
                library::moved(&from, &to);
                open.dir = to;
            }
        }
        // A folder that won't move isn't worth refusing the rename over - the
        // project is saved either way.
        Err(e) => tracing::warn!("Couldn't rename the project folder: {e}"),
    }
    s.library = library::list();
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn setup_guests(
    state: &SharedState,
    app: &AppHandle,
    player: Option<u8>,
) -> Result<serde_json::Value, String> {
    use blockloom_core::multiplayer::players;
    use serde_json::json;
    let mut s = lock(state)?;
    checkpoint::require_world(&s)?;
    if s.running {
        return Err("Game is running: stop playback before changing players".into());
    }
    let mut next = s
        .project()
        .cloned()
        .ok_or("No project: open a game first")?;
    let result = if let Some(player) = player {
        let actor = players::add_player(&mut next, player)?;
        json!({"actor":actor,"player":player})
    } else {
        let added = players::add_actions(&mut next)?;
        if added == 0 {
            return Ok(json!({"added":0}));
        }
        json!({"added":added})
    };
    push_undo(&mut s);
    *s.project_mut().unwrap() = next;
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(result)
}

pub(crate) fn set_multiplayer(
    state: &SharedState,
    app: &AppHandle,
    settings: blockloom_core::multiplayer::MultiplayerSettings,
) -> Result<(), String> {
    settings.validate()?;
    let mut s = lock(state)?;
    let project = s.project().ok_or("Open a project first")?;
    if project.checkpoint.is_some() && settings != project.multiplayer {
        return Err("Checkpoint rooms are offline: use an ordinary project for multiplayer".into());
    }
    if settings.enabled && project.scenes.iter().any(cloth::has_surface) {
        return Err(
            "Curtains need a single player: remove the curtains before enabling multiplayer".into(),
        );
    }
    if settings.enabled && blockloom_core::pack::has_continuous_portals(project) {
        return Err(
            "Continuous portals need a single player: remove the pair before enabling multiplayer"
                .into(),
        );
    }
    if project.multiplayer == settings {
        return Ok(());
    }
    if s.running && (project.multiplayer.cohort.is_some() || settings.cohort.is_some()) {
        return Err("Cannot change arena rules during Play: stop playback first".into());
    }
    if let Some(rules) = &settings.cohort {
        rules.validate_project(project)?;
        if project_dir(&s)?
            .join(blockloom_plugin_host::lock::LOCK_FILE)
            .try_exists()
            .map_err(|e| format!("Cannot check plugins.lock ({e}): check project permissions"))?
        {
            return Err("Arena plugins are unsupported: use a project without plugins.lock".into());
        }
    }
    push_undo(&mut s);
    s.project_mut().unwrap().multiplayer = settings;
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// Updates project-level opt-in Workbench policy. Never
/// triggers a mid-run `Patch`/`Load`; takes effect on the next run.
pub(crate) fn set_workbench(
    state: &SharedState,
    app: &AppHandle,
    settings: blockloom_core::workbench::WorkbenchSettings,
) -> Result<(), String> {
    settings.validate()?;
    let mut s = lock(state)?;
    if s.running {
        return Err(
            "Stop playback before changing Workbench settings: changes apply to the next run"
                .into(),
        );
    }
    let project = s.project().ok_or("Open a project first")?;
    if project.checkpoint.is_some() && settings != project.workbench {
        return Err(
            "Checkpoint rooms use saved cuts: use an ordinary project for Workbench".into(),
        );
    }
    if project.workbench == settings {
        return Ok(());
    }
    push_undo(&mut s);
    s.project_mut().unwrap().workbench = settings;
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// Forwards an opt-in Workbench or Encounter Zone rehearsal command to the
/// attached runtime.
pub(crate) fn workbench_command(
    state: &SharedState,
    command: blockloom_protocol::WorkbenchCommand,
) -> Result<(), String> {
    let mut s = lock(state)?;
    checkpoint::require_world(&s)?;
    let Some(runtime) = s.runtime.as_mut() else {
        return Err("Open the game view or press Play first: no game runtime is active".into());
    };
    if !runtime.send(&blockloom_protocol::EditorMessage::Workbench(command)) {
        s.runtime = None;
        s.running = false;
        s.paused = false;
        s.status = None;
        s.preview_port = None;
        return Err("Lost the connection to the game runtime: press Play to start it again".into());
    }
    Ok(())
}

/// Replaces the project's Systems list whole. The order given is the order
/// they run in, so a reorder is a set with the rows moved.
pub(crate) fn set_systems(
    state: &SharedState,
    app: &AppHandle,
    systems: Vec<blockloom_core::systems::GameSystem>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let project = s.project().ok_or("Open a project first")?;
    if project.systems == systems {
        return Ok(());
    }
    let mut checked = project.clone();
    checked.systems = systems.clone();
    if checked.checkpoint.is_some() {
        let open = checkpoint::owner(&s)?;
        blockloom_core::checkpoint_room::prepare(&checked, &open.dir)?;
    }
    blockloom_core::systems::validate(&checked).map_err(|problems| problems.join("; "))?;
    push_undo(&mut s);
    s.project_mut().unwrap().systems = systems;
    if checked.checkpoint.is_some() {
        let result = save_open(&mut s);
        emit(app, &mut s);
        return result;
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn check_simulation(
    state: &SharedState,
    graph: Option<blockloom_core::simulation::Graph>,
    preset: Option<blockloom_core::simulation::Preset>,
) -> Result<serde_json::Value, String> {
    use blockloom_core::simulation::Graph;
    use serde_json::json;

    let graph = match (graph, preset) {
        (Some(_), Some(_)) => {
            return Err("Two graphs supplied: choose a preset or a simulation".into());
        }
        (Some(graph), _) => graph,
        (_, Some(preset)) => Graph::preset(preset),
        _ => lock(state)?
            .project()
            .and_then(|p| p.simulation.clone())
            .ok_or("No simulation attached: supply a preset or a simulation".to_owned())?,
    };
    let plan = graph.compile()?;
    let frame = plan.reference(&plan.initial())?;
    let stages: Vec<_> = plan.stages.iter().map(|stage| json!({
        "node": stage.node,
        "reads": stage.inputs.iter().map(|&slot| plan.resource_ids[slot]).collect::<Vec<_>>(),
        "groups": stage.groups,
        "source": stage.kernel.source,
    })).collect();
    Ok(json!({
        "simulation": graph,
        "revision": plan.revision,
        "budget": plan.budget,
        "output": plan.shape,
        "stages": stages,
        "readbacks": plan.readbacks.iter().map(|&slot| plan.resource_ids[slot]).collect::<Vec<_>>(),
        "first_step_cpu": &frame.output[..frame.output.len().min(16)],
    }))
}

pub(crate) fn set_simulation(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    scene: String,
    expected: Option<blockloom_core::simulation::Graph>,
    simulation: Option<blockloom_core::simulation::Graph>,
) -> Result<(), String> {
    if let Some(graph) = &simulation {
        graph.compile()?;
    }
    let mut s = lock(state)?;
    let project = s
        .project()
        .ok_or("No project is open: open a project first")?;
    if project.checkpoint.is_some() {
        return Err("The checkpoint room owns its simulation: use an ordinary project for game systems and graphs".into());
    }
    if s.running {
        return Err("The game is running: stop it before changing the simulation".into());
    }
    if s.project_dir()
        .is_none_or(|dir| dir.to_string_lossy() != path)
        || project.active_scene != scene
        || project.simulation != expected
    {
        return Err("The project changed: reopen the simulation graph".into());
    }
    if simulation == expected {
        return Ok(());
    }
    push_undo(&mut s);
    s.project_mut().unwrap().simulation = simulation;
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// Replaces the project's living world whole. One that is off is only
/// written down, so it can be worked on in steps.
pub(crate) fn set_living_world(
    state: &SharedState,
    app: &AppHandle,
    world: blockloom_core::living::LivingSpec,
    expected: Option<(String, blockloom_core::living::LivingSpec)>,
) -> Result<LivingCheck, String> {
    let mut s = lock(state)?;
    let project = s
        .project()
        .ok_or("No project is open: open a project first")?;
    if let Some((path, old)) = expected
        && (s
            .project_dir()
            .is_none_or(|dir| dir.to_string_lossy() != path)
            || project.living != old)
    {
        return Err("The project changed: reopen Living world and check its settings".into());
    }
    if project.checkpoint.is_some() && project.living != world {
        return Err(
            "The checkpoint room owns its clock: create a Supply room for timed deliveries".into(),
        );
    }
    if project.living != world {
        if project.multiplayer.cohort.is_some() && !world.is_default() {
            return Err("Arenas cannot run a living world: choose Server authoritative".into());
        }
        if s.running && (world.materials.is_some() || project.living.materials.is_some()) {
            return Err("Materials are in use: stop Play before editing the world".into());
        }
    }
    let check = project_living_check(project, &world);
    if world.enabled && !check.problems.is_empty() {
        return Err(check.problems.join("; "));
    }
    if project.living == world {
        return Ok(check);
    }
    push_undo(&mut s);
    s.project_mut().unwrap().living = world;
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(check)
}

/// Follows the running living world, or stops: the whole of it, and one
/// region or person up close.
pub(crate) fn watch_living_world(
    state: &SharedState,
    app: &AppHandle,
    on: bool,
    region: String,
    person: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    s.living_watch = blockloom_protocol::LivingWatch {
        on,
        focus: blockloom_core::living::view::Focus { region, person },
    };
    app.publish(&mut s);
    Ok(())
}

/// Begins the running game's living world again. The old one is put aside
/// in the save's folder, not deleted.
pub(crate) fn restart_living_world(state: &SharedState) -> Result<(), String> {
    let mut s = lock(state)?;
    checkpoint::require_world(&s)?;
    if !s.project().ok_or("Open a project first")?.living.enabled {
        return Err("This project has no living world: turn it on first".to_string());
    }
    if !s.running {
        return Err("Press Play first: the world starts over in the running game".to_string());
    }
    let sent = s
        .runtime
        .as_mut()
        .is_some_and(|runtime| runtime.send(&blockloom_protocol::EditorMessage::RestartLiving));
    if sent {
        Ok(())
    } else {
        Err("The game isn't running: press Play first".to_string())
    }
}

/// What is wrong with a living world, and what only looks odd.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct LivingCheck {
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn check_living(world: &blockloom_core::living::LivingSpec) -> LivingCheck {
    let mut check = LivingCheck::default();
    for problem in blockloom_core::living::rules::check(world) {
        if problem.warning {
            check.warnings.push(problem.to_string());
        } else {
            check.problems.push(problem.to_string());
        }
    }
    check
}

fn project_living_check(
    project: &Project,
    world: &blockloom_core::living::LivingSpec,
) -> LivingCheck {
    let mut check = check_living(world);
    if let Some(field) = &world.materials {
        if let Err(issue) = field.validate_project(project)
            && !check.problems.iter().any(|p| p.ends_with(&issue))
        {
            check.problems.push(issue);
        }
        if let Err(issue) = field.validate_clock(project, &world.clock) {
            check.problems.push(issue);
        }
    }
    check
}

/// Checks a living world without changing the project: the one given, or
/// the project's own.
pub(crate) fn check_living_world(
    state: &SharedState,
    world: Option<blockloom_core::living::LivingSpec>,
) -> Result<LivingCheck, String> {
    let s = lock(state)?;
    let project = s.project().ok_or("Open a project first")?;
    Ok(project_living_check(
        project,
        world.as_ref().unwrap_or(&project.living),
    ))
}

/// Adds a system at the end of the list with a new file made from its
/// language's system starter (Rust unless `language` names another), and
/// answers the row it added.
pub(crate) fn create_system(
    state: &SharedState,
    app: &AppHandle,
    id: Option<String>,
    scenes: Option<Vec<String>>,
    language: Option<String>,
) -> Result<blockloom_core::systems::GameSystem, String> {
    use blockloom_core::systems as list;
    let language = script_language(language)?;
    let mut s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let project = s.project().ok_or("Open a project first")?;
    if project.checkpoint.is_some() {
        return checkpoint::create_system(&mut s, app, id, scenes, language);
    }
    let id = list::unused_id(project, id.as_deref().unwrap_or_default());
    let mut system = list::GameSystem::new(id.clone(), list::unused_path(&dir, &id, language));
    system.scenes = scenes.unwrap_or_default();
    let mut checked = project.clone();
    checked.systems.push(system.clone());
    list::validate(&checked).map_err(|problems| problems.join("; "))?;
    list::create_file(&dir, &system.path, &id)?;
    push_undo(&mut s);
    s.project_mut().unwrap().systems.push(system.clone());
    auto_save(&mut s);
    sync_ide(&dir);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(system)
}

pub(crate) fn set_project_icon(
    state: &SharedState,
    app: &AppHandle,
    path: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let normalized = if path.trim().is_empty() {
        String::new()
    } else {
        let path = assets::normalize(&path)
            .ok_or_else(|| format!("\"{path}\" isn't a path in this project"))?;
        if assets::kind_of(&path) != assets::AssetKind::Image {
            return Err("The game icon must be an image asset".to_string());
        }
        let file = assets::resolve(&project_dir(&s)?, &path)
            .ok_or_else(|| format!("\"{path}\" isn't a path in this project"))?;
        if !file.is_file() {
            return Err(format!("{} does not exist", file.display()));
        }
        path
    };
    if s.project()
        .is_some_and(|project| project.icon == normalized)
    {
        return Ok(());
    }
    push_undo(&mut s);
    if let Some(project) = s.project_mut() {
        project.icon = normalized;
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn save_open_project(state: &SharedState, app: &AppHandle) -> Result<u64, String> {
    let mut s = lock(state)?;
    save_everything(&mut s)?;
    emit(app, &mut s);
    Ok(s.open
        .as_ref()
        .map(|open| open.loaded_revision())
        .unwrap_or(0))
}

/// Suggested file name for the export dialog.
pub(crate) fn export_file_name(state: &SharedState) -> Result<String, String> {
    let s = lock(state)?;
    let name = s.project().map(|p| p.name.clone()).unwrap_or_default();
    let safe: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    Ok(format!("{safe}.{}", project::PROJECT_EXTENSION))
}

pub(crate) fn export_project(state: &SharedState, path: String) -> Result<(), String> {
    let destination = std::path::Path::new(&path);
    let zip = destination
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"));
    let mut s = lock(state)?;
    if s.project().is_none() {
        return Err("No project is open: open or create one on the Dashboard".into());
    }
    if s.project().is_some_and(|p| p.checkpoint.is_some()) {
        checkpoint::save_for_play(&mut s)?;
        if !zip && s.project().is_some_and(|p| !p.systems.is_empty()) {
            return Err("Input script needs its source file: export this project as a ZIP".into());
        }
    }
    if zip {
        let dir = s
            .project_dir()
            .ok_or("No project is open: open or create one on the Dashboard")?
            .to_path_buf();
        save_open(&mut s)?;
        return project::export_project_zip(&dir, destination);
    }
    let project = s
        .project()
        .ok_or("No project is open: open or create one on the Dashboard")?;
    project::export_project(project, destination)
}

/// Imports a project folder, `.zip` archive or `.blockloom` export into a
/// folder of its own under the default location, and opens it.
pub(crate) fn import_project(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    discard: bool,
) -> Result<(), String> {
    let source = std::path::Path::new(&path);
    let (project, dir) = project::import_project_to(source, &project::default_projects_dir())?;
    let plugin_notice = if project.checkpoint.is_some() {
        checkpoint::check_folder(&dir)?;
        None
    } else {
        crate::commands::plugins::auto_sync(&dir)
            .unwrap_or_else(|error| Some(format!("Some plugins still need installing: {error}")))
    };
    let mut s = match lock(state) {
        Ok(s) => s,
        Err(e) => {
            let _ = project::delete_project_dir(&dir);
            return Err(e);
        }
    };
    if let Err(e) = close_open_project(&mut s, !discard) {
        let _ = project::delete_project_dir(&dir);
        return Err(e);
    }
    blockloom_core::hub::bind_new_project(&dir);
    let session = s.session_id.clone();
    library::remember(&dir);
    let revision = sync::read_revision(&dir);
    let owns_lock = sync::write_lock(&dir, &owner_lock(&session)).is_ok();
    s.interface_edit = None;
    s.workbench_rehearsal = None;
    s.workbench_status = None;
    s.open = Some(OpenProject::new(project, dir, revision, owns_lock, false));
    if let Some(message) = plugin_notice {
        s.push_log(LogLine::with_kind("info".into(), "Plugins".into(), message));
    }
    s.library = library::list();
    if let Some(dir) = s.project_dir().map(Path::to_path_buf) {
        sync_ide(&dir);
    }
    emit(app, &mut s);
    Ok(())
}

/// What reloading the folder decided.
#[derive(serde::Serialize)]
pub(crate) struct ReloadReport {
    pub(crate) reloaded: bool,
    pub(crate) revision: u64,
}

/// Where the open project stands against its folder: revisions, staleness,
/// lock owner and attach mode. What agents poll instead of the document.
pub(crate) fn sync_status(state: &SharedState) -> Result<SyncDto, String> {
    let s = lock(state)?;
    Ok(sync_dto(&s))
}

/// Loads the open project back off disk. Idle backends reload on their own
/// before every command; this is the explicit form, and the conflict prompt:
/// when unsaved in-memory edits would be lost it refuses unless `take_theirs`
/// says to take the folder's side. Saving first keeps mine instead. Undo
/// history stays per side and is never merged - the reload checkpoints, so it
/// can itself be undone.
pub(crate) fn reload_project(
    state: &SharedState,
    app: &AppHandle,
    take_theirs: bool,
) -> Result<ReloadReport, String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let loaded = s
        .open
        .as_ref()
        .map(|open| open.loaded_revision())
        .unwrap_or(0);
    let dirty = s
        .open
        .as_ref()
        .is_some_and(|open| open.dirty.load(Ordering::SeqCst));
    let disk = sync::read_revision(&dir);
    if dirty && !take_theirs {
        return Err("This copy holds unsaved edits a reload would throw away. Run reload-project take_theirs=true to take the folder's side, or save-project to keep mine.".to_string());
    }
    if disk == loaded && !dirty {
        return Ok(ReloadReport {
            reloaded: false,
            revision: loaded,
        });
    }
    let project = project::read_project_dir(&dir)?;
    push_undo(&mut s);
    if let Some(open) = s.open.as_mut() {
        open.project = project;
        open.revision.store(disk, Ordering::SeqCst);
        open.dirty.store(false, Ordering::SeqCst);
    }
    loaded_from_disk(&mut s);
    if corridors::refresh(&mut s) {
        auto_save(&mut s);
    }
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(ReloadReport {
        reloaded: true,
        revision: disk,
    })
}

/// Takes the open folder's owner lock explicitly, so headless edits stop
/// deferring to whoever held it. The loud form of what `open_project`
/// refuses to do silently.
pub(crate) fn take_over_lock(state: &SharedState, app: &AppHandle) -> Result<LockInfo, String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let info = owner_lock(&s.session_id);
    sync::write_lock(&dir, &info)?;
    s.layout.clear();
    if let Some(open) = s.open.as_mut() {
        open.owns_lock = true;
        open.attached = false;
    }
    emit(app, &mut s);
    Ok(info)
}

/// Lets go of whatever is open, leaving the editor on the Dashboard. The game
/// window and the run log belong to the project, so they go too. `save` is
/// false only when the user chose to discard, or the project is on its way to
/// being deleted. A save that fails leaves the project open and says so, so
/// work is never dropped without a decision. Releases our owner lock, but
/// only when it is still ours.
fn close_open_project(s: &mut AppState, save: bool) -> Result<(), String> {
    if save && let Err(e) = save_open(s) {
        let name = s.project().map(|p| p.name.clone()).unwrap_or_default();
        let folder = s
            .project_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_default();
        return Err(format!(
            "{SAVE_FAILED} Couldn't save \"{name}\" to {folder}: {e}"
        ));
    }
    s.runtime = None;
    s.layout.clear();
    s.creature_kit_review = None;
    s.interface_design = None;
    s.interface_layout = None;
    if let Some(open) = &s.open
        && open.owns_lock
    {
        sync::release_lock(&open.dir, &s.session_id);
    }
    s.interface_edit = None;
    s.open = None;
    s.selected_actor = None;
    s.invalid_field_buffers.clear();
    s.running = false;
    s.paused = false;
    s.status = None;
    s.preview_enabled = s.embedded.is_some();
    s.preview_headless = false;
    s.preview_port = None;
    s.log.clear();
    Ok(())
}

// ─── The world ─────────────────────────────────────────────────────────────

/// Switches a project between 2D and 3D. Gravity follows the mode unless the
/// project set its own, and a running world is restarted, since the two
/// dimensions are different processes.
pub(crate) fn set_mode(
    _backend: &Backend,
    state: &SharedState,
    app: &AppHandle,
    mode: Mode,
) -> Result<(), String> {
    let mut s = lock(state)?;
    if s.project().is_none_or(|project| project.world.mode == mode) {
        return Ok(());
    }
    checkpoint::require_world(&s)?;
    if mode == Mode::TwoD {
        portals::guard_2d(&s, None)?;
    }
    push_undo(&mut s);
    {
        let Some(project) = s.project_mut() else {
            return Ok(());
        };
        project.switch_mode(mode);
    }
    auto_save(&mut s);
    // Both pipelines live side by side now, so a dimension change is just a
    // reload: the runtime swaps live under the next rebuild.
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

// ─── Scenes ────────────────────────────────────────────────────────────────
// Each scene has its own actors and `World` settings (including dimension),
// so v1 supports mixed 2D/3D scenes. All five are one undo step each; the
// whole project snapshot is what `push_undo` checkpoints.

pub(crate) fn add_scene(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    mode: Option<Mode>,
) -> Result<String, String> {
    let mut s = lock(state)?;
    checkpoint::require_world(&s)?;
    push_undo(&mut s);
    let Some(project) = s.project_mut() else {
        return Err("No project is open: open or create one on the Dashboard".to_string());
    };
    let id = project.add_scene(&name, mode);
    s.selected_actor = None;
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(id)
}

pub(crate) fn duplicate_scene(
    state: &SharedState,
    app: &AppHandle,
    scene_id: String,
) -> Result<String, String> {
    let mut s = lock(state)?;
    checkpoint::require_world(&s)?;
    push_undo(&mut s);
    let Some(project) = s.project_mut() else {
        return Err("No project is open: open or create one on the Dashboard".to_string());
    };
    let id = project.duplicate_scene(&scene_id)?;
    s.selected_actor = None;
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(id)
}

pub(crate) fn rename_scene(
    state: &SharedState,
    app: &AppHandle,
    scene_id: String,
    name: String,
) -> Result<String, String> {
    let mut s = lock(state)?;
    checkpoint::require_world(&s)?;
    push_undo(&mut s);
    let Some(project) = s.project_mut() else {
        return Err("No project is open: open or create one on the Dashboard".to_string());
    };
    let old_path = project
        .scene(&scene_id)
        .map(|scene| scene.asset_path())
        .ok_or("That scene isn't in this project: pick one from the scene list".to_string())?;
    let renamed = project.rename_scene(&scene_id, &name)?;
    let new_path = project
        .scene(&scene_id)
        .map(|scene| scene.asset_path())
        .unwrap_or(old_path.clone());
    // The file follows the name, so the tray never shows a stale twin.
    if new_path != old_path
        && let Some(dir) = s.project_dir().map(Path::to_path_buf)
    {
        let from = dir.join(&old_path);
        let to = dir.join(&new_path);
        if from.is_file() {
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            std::fs::rename(&from, &to)
                .map_err(|e| format!("{} -> {}: {e}", from.display(), to.display()))?;
        }
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(renamed)
}

pub(crate) fn remove_scene(
    state: &SharedState,
    app: &AppHandle,
    scene_id: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    checkpoint::require_world(&s)?;
    push_undo(&mut s);
    let path = {
        let Some(project) = s.project_mut() else {
            return Err("No project is open: open or create one on the Dashboard".to_string());
        };
        let path = project
            .scene(&scene_id)
            .map(|scene| scene.asset_path())
            .ok_or("That scene isn't in this project: pick one from the scene list".to_string())?;
        project.remove_scene(&scene_id)?;
        path
    };
    s.selected_actor = None;
    // The scene asset goes with it; anything else on disk is left alone, so
    // a staged import never vanishes on save.
    if let Some(dir) = s.project_dir().map(Path::to_path_buf) {
        let file = dir.join(&path);
        if file.is_file() {
            std::fs::remove_file(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        }
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// Sets the boot scene: what a fresh open - and a built game - loads. The
/// editor keeps editing wherever it is.
pub(crate) fn set_default_scene(
    state: &SharedState,
    app: &AppHandle,
    scene_id: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let Some(project) = s.project_mut() else {
        return Err("No project is open: open or create one on the Dashboard".to_string());
    };
    project.set_default_scene(&scene_id)?;
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// Makes `scene_id` the edited scene. Actor selection is per scene, so it
/// clears. Across dimensions the runtime swaps its dim2/dim3 pipeline live
/// (see `world::rebuild_world`), so no fresh process is needed.
pub(crate) fn set_active_scene(
    _backend: &Backend,
    state: &SharedState,
    app: &AppHandle,
    scene_id: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    if s.project().is_some_and(|p| p.active_scene == scene_id) {
        return Ok(());
    }
    push_undo(&mut s);
    {
        let Some(project) = s.project_mut() else {
            return Ok(());
        };
        project.set_active_scene(&scene_id)?;
    }
    s.selected_actor = Some(String::new());
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

// ─── Scene assets and components ─────────────────────────────────────────
// A scene is its own `.blockscene` asset; its settings are components on the
// scene the way `Place` is a component on an actor. The `set_*` world
// commands above keep editing the active scene field by field; these speak
// components, so the inspector can show lighting, sky, fog, wind, post and
// physics the way it shows an actor's parts.

/// Lists a scene's settings as components, active scene when `scene_id` is
/// empty. What the inspector draws for the scene itself.
pub(crate) fn scene_components(
    state: &SharedState,
    scene_id: Option<String>,
) -> Result<Vec<SceneComponent>, String> {
    let s = lock(state)?;
    let Some(project) = s.project() else {
        return Err("No project is open: open or create one on the Dashboard".to_string());
    };
    let scene = match scene_id.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => project
            .scene(id)
            .ok_or("That scene isn't in this project: pick one from the scene list".to_string())?,
        None => project.active_scene(),
    };
    Ok(SceneComponents::from_world(&scene.world).0)
}

/// Sets one scene component, replacing the one of the same name. Answers its
/// name. Even a `Dimension` change is just a reload now: both pipelines live
/// side by side and the runtime swaps live.
pub(crate) fn set_scene_component(
    _backend: &Backend,
    state: &SharedState,
    app: &AppHandle,
    scene_id: Option<String>,
    component: SceneComponent,
) -> Result<String, String> {
    let mut component = component;
    match &mut component {
        SceneComponent::Quality { settings } => settings.normalize(),
        SceneComponent::Physics { fixed_rate, .. } => *fixed_rate = fixed_rate.clamp(1.0, 1000.0),
        SceneComponent::Background { color } => {
            *color = normalize_block_color(color).ok_or("Choose a valid color")?;
        }
        SceneComponent::Lighting { lighting } => *lighting = sanitize_lighting(lighting.clone())?,
        SceneComponent::Navigation { settings } => validate_navigation(settings)?,
        SceneComponent::Sky { sky } => {
            sky.normalize();
            for (name, color) in sky.colors_mut() {
                *color =
                    normalize_block_color(color).ok_or(format!("Choose a valid {name} color"))?;
            }
        }
        SceneComponent::Fog { fog } => {
            fog.normalize();
            for (name, color) in fog.colors_mut() {
                *color =
                    normalize_block_color(color).ok_or(format!("Choose a valid {name} color"))?;
            }
        }
        SceneComponent::Clouds { clouds } => clouds.normalize(),
        SceneComponent::CloudLayers { layers } => blockloom_core::cloud_layers::normalize(layers),
        SceneComponent::Lightning { lightning } => {
            lightning.normalize();
            lightning.color =
                normalize_block_color(&lightning.color).ok_or("Choose a valid lightning color")?;
        }
        SceneComponent::Wind { wind } => wind.normalize(),
        SceneComponent::Director { director } => director.normalize(),
        SceneComponent::Vfx { settings } => settings.normalize(),
        SceneComponent::Post { post } => post.normalize(),
        SceneComponent::Display { display } => display.normalize(),
        SceneComponent::Sound { mixer } => {
            mixer.master_volume = blockloom_core::sound::clamp_gain(mixer.master_volume);
            mixer.music_volume = blockloom_core::sound::clamp_gain(mixer.music_volume);
            mixer.sfx_volume = blockloom_core::sound::clamp_gain(mixer.sfx_volume);
        }
        _ => {}
    }
    let mut s = lock(state)?;
    checkpoint::require_world(&s)?;
    let target = {
        let project = s
            .project()
            .ok_or("No project is open: open or create one on the Dashboard".to_string())?;
        match scene_id.clone().filter(|id| !id.is_empty()) {
            Some(id) => {
                if project.scene(&id).is_none() {
                    return Err(
                        "That scene isn't in this project: pick one from the scene list"
                            .to_string(),
                    );
                }
                id
            }
            None => project.active_scene.clone(),
        }
    };
    if matches!(component, SceneComponent::Dimension { mode: Mode::TwoD }) {
        portals::guard_2d(&s, Some(&target))?;
    }
    if let SceneComponent::Physics { fixed_rate, .. } = &component
        && let Some(scene) = s.project().and_then(|p| p.scene(&target))
    {
        cloth::guard_rate(scene, *fixed_rate)?;
    }
    if let SceneComponent::Soundscape { soundscape } = &mut component
        && let Some(scene) = s.project().and_then(|p| p.scene(&target))
    {
        blockloom_core::hearing::validate(&soundscape.hearing, scene.world.mode.is_3d())?;
        soundscape.normalize();
        if let Some(score) = &soundscape.score {
            score.validate()?;
        }
    }
    let old_mode = s.project().map(|p| p.world.mode);
    push_undo(&mut s);
    let name = component.name().to_string();
    let new_mode = {
        let Some(project) = s.project_mut() else {
            return Err("No project is open: open or create one on the Dashboard".to_string());
        };
        let Some(i) = project.scenes.iter().position(|s| s.id == target) else {
            return Err(
                "That scene isn't in this project: pick one from the scene list".to_string(),
            );
        };
        let scene = &mut project.scenes[i];
        if let SceneComponent::Dimension { mode } = component {
            scene.switch_mode(mode);
        } else if component.is_game_setting() {
            // Quality, input, sound and display hold for the whole game now.
            let mut legacy = blockloom_core::scene::World::default();
            SceneComponents(vec![component]).apply_to_world(&mut legacy);
            legacy.take_legacy().adopt_into(&mut project.settings);
        } else {
            SceneComponents(vec![component]).apply_to_world(&mut scene.world);
        }
        scene.world.mode
    };
    auto_save(&mut s);
    {
        let _ = (old_mode, new_mode);
        sync_runtime(&mut s);
    }
    emit(app, &mut s);
    Ok(name)
}

/// Drops one scene component; reads of it fall back to its default. Removing
/// `Dimension` returns the scene to 2D, rebuilding the runtime when it is
/// the active scene.
pub(crate) fn remove_scene_component(
    state: &SharedState,
    app: &AppHandle,
    scene_id: Option<String>,
    name: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    checkpoint::require_world(&s)?;
    let target = {
        let project = s
            .project()
            .ok_or("No project is open: open or create one on the Dashboard".to_string())?;
        match scene_id.clone().filter(|id| !id.is_empty()) {
            Some(id) => {
                if project.scene(&id).is_none() {
                    return Err(
                        "That scene isn't in this project: pick one from the scene list"
                            .to_string(),
                    );
                }
                id
            }
            None => project.active_scene.clone(),
        }
    };
    if name == "Dimension" {
        portals::guard_2d(&s, Some(&target))?;
    }
    if name == "Physics"
        && let Some(scene) = s.project().and_then(|p| p.scene(&target))
    {
        cloth::guard_rate(scene, blockloom_core::scene::DEFAULT_FIXED_RATE)?;
    }
    let _old_mode = s.project().map(|p| p.world.mode);
    let _is_active = s.project().is_some_and(|p| p.active_scene == target);
    push_undo(&mut s);
    let _new_mode = {
        let Some(project) = s.project_mut() else {
            return Err("No project is open: open or create one on the Dashboard".to_string());
        };
        let Some(scene) = project.scene_mut(&target) else {
            return Err(
                "That scene isn't in this project: pick one from the scene list".to_string(),
            );
        };
        let mut components = SceneComponents::from_world(&scene.world);
        if !components.remove(&name) {
            return Err(format!("This scene has no \"{name}\" component"));
        }
        scene.world = components.to_world();
        scene.world.mode
    };
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// Brings a `.blockscene` file from anywhere on disk into this project: it is
/// read, given a fresh id when one collides, and made active - the next save
/// writes it under `assets/scenes/`. `path` may be absolute or
/// project-relative, so a file staged in `assets/scenes/` imports by naming
/// it. What sharing a scene as a file means.
pub(crate) fn import_scene(
    state: &SharedState,
    app: &AppHandle,
    path: String,
) -> Result<String, String> {
    let mut s = lock(state)?;
    checkpoint::require_world(&s)?;
    let dir = project_dir(&s)?;
    // Project-relative first, so a staged file imports by its tray path.
    let source: std::path::PathBuf = blockloom_core::assets::normalize(&path)
        .and_then(|relative| blockloom_core::assets::resolve(&dir, &relative))
        .filter(|full| full.is_file())
        .unwrap_or_else(|| Path::new(&path).to_path_buf());
    let mut scene =
        project::read_scene_file(&source).map_err(|e| format!("{}: {e}", source.display()))?;
    push_undo(&mut s);
    let Some(project) = s.project_mut() else {
        return Err("No project is open: open or create one on the Dashboard".to_string());
    };
    // Fresh ids keep cross-scene references from leaking between the copy
    // and whatever project it came from.
    if project.scene(&scene.id).is_some() {
        use std::collections::HashMap;
        scene.id = uuid::Uuid::new_v4().simple().to_string();
        let mut remap = HashMap::new();
        for actor in &mut scene.actors {
            let next = uuid::Uuid::new_v4().simple().to_string();
            remap.insert(actor.id.clone(), next.clone());
            actor.id = next;
        }
        for actor in &mut scene.actors {
            if let Some(parent) = actor.parent()
                && let Some(next) = remap.get(parent).cloned()
            {
                actor.components.set_parent(&next);
            }
        }
    }
    scene.name = project.unique_scene_name(&scene.name);
    scene.path = project.unused_scene_path(&scene.name);
    let id = scene.id.clone();
    let dest_relative = scene.asset_path();
    project.scenes.push(scene);
    project.resolve_lighting_assets(&dir);
    project.active_scene = id.clone();
    s.selected_actor = None;
    // A staged file under a different name served its turn; the save below
    // writes the name-based asset, so remove the staging copy.
    if let Ok(relative) = source
        .strip_prefix(&dir)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        && relative != dest_relative
        && source.is_file()
    {
        let _ = std::fs::remove_file(&source);
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(id)
}

pub(crate) fn set_background(
    state: &SharedState,
    app: &AppHandle,
    color: String,
) -> Result<(), String> {
    let color = normalize_block_color(&color).ok_or("Choose a valid color")?;
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.background = color;
        Ok(world)
    })
}

pub(crate) fn set_gravity(
    state: &SharedState,
    app: &AppHandle,
    gravity: [f32; 3],
) -> Result<(), String> {
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.gravity = gravity;
        Ok(world)
    })
}

pub(crate) fn set_fixed_rate(
    state: &SharedState,
    app: &AppHandle,
    fixed_rate: f32,
) -> Result<(), String> {
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.fixed_rate = fixed_rate.clamp(1.0, 1000.0);
        Ok(world)
    })
}

fn validate_navigation(navigation: &NavSettings) -> Result<(), String> {
    if navigation.links.len() > 16 || navigation.areas.len() > 8 {
        return Err("Too many navigation links or areas".into());
    }
    if !(0.0..=1e6).contains(&navigation.agent_radius) {
        return Err("The walker radius must be a number from 0 up".into());
    }
    let valid_point = |point: [f32; 2]| point.into_iter().all(f32::is_finite);
    if navigation.areas.iter().any(|a| {
        !valid_point(a.center) || !valid_point(a.size) || !a.cost.is_finite() || a.cost < 0.0
    }) || navigation
        .links
        .iter()
        .any(|l| !valid_point(l.from) || !valid_point(l.to) || !l.cost.is_finite() || l.cost < 0.0)
    {
        return Err("Navigation coordinates and costs must be finite and costs nonnegative".into());
    }
    Ok(())
}

pub(crate) fn set_navigation(
    state: &SharedState,
    app: &AppHandle,
    navigation: NavSettings,
) -> Result<(), String> {
    validate_navigation(&navigation)?;
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.navigation = navigation;
        Ok(world)
    })
}

pub(crate) fn set_camera(
    state: &SharedState,
    app: &AppHandle,
    camera: Camera,
) -> Result<(), String> {
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.camera = camera;
        Ok(world)
    })
}

pub(crate) fn read_lighting_asset(state: &SharedState, path: String) -> Result<Lighting, String> {
    let s = lock(state)?;
    assets::read_lighting(&project_dir(&s)?, &path)
}

pub(crate) fn write_lighting_asset(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    lighting: Lighting,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let lighting = sanitize_lighting(lighting)?;
    assets::write_lighting(&dir, &path, &lighting)?;
    if let Some(project) = s.project_mut() {
        project.resolve_lighting_assets(&dir);
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn set_scene_lighting_asset(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    scene_id: Option<String>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    checkpoint::require_world(&s)?;
    let target = scene_id.filter(|id| !id.is_empty()).unwrap_or_else(|| {
        s.project()
            .map(|p| p.active_scene.clone())
            .unwrap_or_default()
    });
    let current = s
        .project()
        .and_then(|p| p.scene(&target))
        .ok_or("That scene isn't in this project: pick one from the scene list")?;
    let mut lighting = if path.is_empty() {
        current.world.lighting.clone()
    } else {
        assets::read_lighting(&project_dir(&s)?, &path)?
    };
    lighting.asset = assets::normalize(&path).ok_or("Invalid asset path")?;
    push_undo(&mut s);
    s.project_mut()
        .and_then(|p| p.scene_mut(&target))
        .ok_or("That scene isn't in this project: pick one from the scene list")?
        .world
        .lighting = lighting;
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

fn sanitize_lighting(lighting: Lighting) -> Result<Lighting, String> {
    let light_color =
        normalize_block_color(&lighting.light_color).ok_or("Choose a valid light color")?;
    let ambient_color =
        normalize_block_color(&lighting.ambient_color).ok_or("Choose a valid ambient color")?;
    Ok(Lighting {
        light_color,
        ambient_color,
        illuminance: lighting.illuminance.clamp(0.0, 200_000.0),
        ambient_brightness: lighting.ambient_brightness.clamp(0.0, 1000.0),
        shadow_map_size: lighting.shadow_map_size.clamp(512, 8192),
        shadow_bias: lighting.shadow_bias.clamp(0.0, 0.5),
        sky: String::new(),
        shadows: lighting.shadows.clone().sanitized(),
        ray_tracing: lighting.ray_tracing.clone().sanitized(),
        sun_cookie: lighting.sun_cookie.trim().replace('\\', "/"),
        sun_cookie_size: if lighting.sun_cookie_size.is_finite() {
            lighting.sun_cookie_size.clamp(0.01, 100_000.0)
        } else {
            20.0
        },
        ..lighting
    })
}

pub(crate) fn set_lighting(
    state: &SharedState,
    app: &AppHandle,
    lighting: Lighting,
) -> Result<(), String> {
    let sanitized = sanitize_lighting(lighting.clone())?;
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        // A sky path here is the old spelling of an HDRI sky.
        if !lighting.sky.trim().is_empty() {
            let sky = &mut world.sky;
            sky.kind = SkyKind::Hdri;
            sky.hdri.path = lighting.sky.clone();
            sky.hdri.brightness = lighting.sky_brightness;
            sky.normalize();
        }
        world.lighting = sanitized;
        // Editing inline settings detaches them from the shared asset.
        world.lighting.asset.clear();
        Ok(world)
    })
}

/// Sets the 3D sky: its kind, the sun's position, each kind's settings and
/// what it lights. Edited on the scene's Sky component.
pub(crate) fn set_sky(state: &SharedState, app: &AppHandle, sky: Sky) -> Result<(), String> {
    let mut sky = sky;
    sky.normalize();
    for (name, color) in sky.colors_mut() {
        *color = normalize_block_color(color).ok_or(format!("Choose a valid {name} color"))?;
    }
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.sky = sky;
        Ok(world)
    })
}

/// Sets the air: height fog, volumetric fog and aerial perspective. What
/// the project settings dialog's Fog section edits.
pub(crate) fn set_fog(state: &SharedState, app: &AppHandle, fog: Fog) -> Result<(), String> {
    let mut fog = fog;
    fog.normalize();
    for (name, color) in fog.colors_mut() {
        *color = normalize_block_color(color).ok_or(format!("Choose a valid {name} color"))?;
    }
    registry::write_world(state, app, None, |world| {
        Ok(blockloom_core::scene::World {
            fog,
            ..world.clone()
        })
    })
}

pub(crate) fn set_clouds(
    state: &SharedState,
    app: &AppHandle,
    clouds: blockloom_core::clouds::Clouds,
) -> Result<(), String> {
    let mut clouds = clouds;
    clouds.normalize();
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.clouds = clouds;
        Ok(world)
    })
}

pub(crate) fn set_lighting_2d(
    state: &SharedState,
    app: &AppHandle,
    lighting: blockloom_core::light2d::Lighting2d,
) -> Result<(), String> {
    let mut lighting = lighting;
    lighting.normalize();
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.lighting2d = lighting;
        Ok(world)
    })
}

pub(crate) fn set_post_2d(
    state: &SharedState,
    app: &AppHandle,
    post: blockloom_core::post2d::Post2d,
) -> Result<(), String> {
    let mut post = post;
    post.normalize();
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.post2d = post;
        Ok(world)
    })
}

pub(crate) fn set_camera_2d(
    state: &SharedState,
    app: &AppHandle,
    camera: blockloom_core::camera2d::Camera2dSettings,
) -> Result<(), String> {
    let mut camera = camera;
    camera.normalize();
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.camera2d = camera;
        Ok(world)
    })
}

pub(crate) fn set_cloud_layers(
    state: &SharedState,
    app: &AppHandle,
    layers: Vec<blockloom_core::cloud_layers::CloudLayer>,
) -> Result<(), String> {
    let mut layers = layers;
    blockloom_core::cloud_layers::normalize(&mut layers);
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.cloud_layers = layers;
        Ok(world)
    })
}

/// Paints a stroke into a cloud layer's coverage file and points the layer
/// at it, bumping its revision so the runtime rereads it.
pub(crate) fn paint_cloud_layer(
    state: &SharedState,
    app: &AppHandle,
    layer: usize,
    brush: blockloom_core::cloud_layers::Brush,
    points: Vec<[f32; 2]>,
) -> Result<String, String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let current = s
        .project()
        .ok_or("No project is open: open or create one on the Dashboard")?
        .world
        .cloud_layers
        .get(layer)
        .cloned()
        .ok_or_else(|| format!("There is no cloud layer {}", layer + 1))?;
    let path = blockloom_core::cloud_layers::paint_file(&dir, &current, layer, &brush, &points)?;
    let _ = pipeline::note_imported(&dir, &path, "cloud layer coverage");
    push_undo(&mut s);
    if let Some(l) = s
        .project_mut()
        .and_then(|p| p.world.cloud_layers.get_mut(layer))
    {
        l.coverage_texture = path.clone();
        l.revision = l.revision.wrapping_add(1);
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(path)
}

/// Bakes the clouds' shape and erosion noise from the cloud seed into volume
/// assets and points the clouds at them, so they can be edited or replaced.
pub(crate) fn bake_cloud_noise(
    state: &SharedState,
    app: &AppHandle,
) -> Result<Vec<String>, String> {
    use blockloom_core::clouds::{CloudNoise, noise_strip};
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let seed = s
        .project()
        .ok_or("No project is open: open or create one on the Dashboard")?
        .world
        .wind
        .clouds
        .seed;
    let mut written = Vec::new();
    for kind in [CloudNoise::Shape, CloudNoise::Detail] {
        let path = kind.asset_path().to_string();
        let full = assets::resolve(&dir, &path)
            .ok_or_else(|| format!("\"{path}\" isn't a path in this project"))?;
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        noise_strip(kind, kind.size(), seed)
            .save(&full)
            .map_err(|e| format!("{}: {e}", full.display()))?;
        // A PNG reads as a texture by its extension; this one is a volume.
        let _ = pipeline::set_role(&dir, &path, Some(pipeline::ImportRole::Volume));
        let _ = pipeline::note_imported(&dir, &path, "cloud noise");
        written.push(path);
    }
    push_undo(&mut s);
    if let Some(project) = s.project_mut() {
        project.world.clouds.shape_volume = written[0].clone();
        project.world.clouds.detail_volume = written[1].clone();
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(written)
}

/// Sets how lightning looks and sounds, and the storm that throws it.
pub(crate) fn set_lightning(
    state: &SharedState,
    app: &AppHandle,
    lightning: Lightning,
) -> Result<(), String> {
    let mut lightning = lightning;
    lightning.normalize();
    lightning.color = normalize_block_color(&lightning.color)
        .ok_or("Choose a valid lightning color".to_string())?;
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.lightning = lightning;
        Ok(world)
    })
}

/// Sets the wind: direction, speed, gusts, the profile near the ground, the
/// storm dial and how the clouds ride it.
pub(crate) fn set_wind(state: &SharedState, app: &AppHandle, wind: Wind) -> Result<(), String> {
    let mut wind = wind;
    wind.normalize();
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.wind = wind;
        Ok(world)
    })
}

/// Sets the time-of-day and weather director: the 24h clock, its curve
/// tracks and the project's weather presets. Disabled by default, so old
/// projects keep exactly the look they shipped.
pub(crate) fn set_director(
    state: &SharedState,
    app: &AppHandle,
    director: blockloom_core::director::Director,
) -> Result<(), String> {
    let mut director = director;
    director.normalize();
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.director = director;
        Ok(world)
    })
}

/// Replaces the director with one of its keyframe presets
/// (dawn, noon, dusk or midnight): a sun track through that moment plus
/// matching exposure, fog and cloud tracks. Answers the preset's name.
pub(crate) fn apply_director_preset(
    state: &SharedState,
    app: &AppHandle,
    preset: String,
) -> Result<String, String> {
    let director = blockloom_core::director::Director::keyframe_preset(&preset)
        .ok_or_else(|| "Pick dawn, noon, dusk or midnight".to_string())?;
    let name = preset.trim().to_string();
    set_director(state, app, director)?;
    Ok(name)
}

/// Copies a weather preset - a project one, or a built-in like Storm - to a
/// project preset under a new name, replacing the project preset of that
/// name when one exists. What the preset gallery's Save copy button writes
/// through; answers the saved name.
pub(crate) fn save_director_preset(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    from: String,
) -> Result<String, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Name the preset first".to_string());
    }
    let s = lock(state)?;
    let director = s
        .project()
        .map(|project| project.world.director.clone())
        .ok_or_else(|| "No project is open: open or create one on the Dashboard".to_string())?;
    let mut preset = director
        .preset(&from)
        .ok_or_else(|| format!("There's no weather called \"{}\"", from.trim()))?;
    preset.name = name.clone();
    preset.normalize();
    let mut next: Vec<blockloom_core::director::WeatherPreset> = director
        .presets
        .iter()
        .filter(|p| !p.name.eq_ignore_ascii_case(&name))
        .cloned()
        .collect();
    if next.len() >= 32 {
        return Err("A project holds at most 32 presets".to_string());
    }
    next.push(preset);
    drop(s);
    let mut full = director;
    full.presets = next;
    set_director(state, app, full)?;
    Ok(name)
}

/// Writes one localized string: the text `key` reads in `language`. A blank
/// text removes the language's entry instead. Answers whether the table
/// changed; a refused edit leaves no undo step.
pub(crate) fn set_locale(
    state: &SharedState,
    app: &AppHandle,
    key: String,
    language: String,
    text: String,
) -> Result<bool, String> {
    // Preview on a copy first: a refused edit leaves no undo step.
    let mut next = {
        let s = lock(state)?;
        s.project()
            .ok_or_else(|| "No project is open: open or create one on the Dashboard".to_string())?
            .localization
            .clone()
    };
    if !next.set(&key, &language, &text) {
        return Ok(false);
    }
    let mut s = lock(state)?;
    push_undo(&mut s);
    if let Some(project) = s.project_mut() {
        project.localization = next;
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(true)
}

/// Forgets one text key in every language. Answers whether one was there; a
/// refused edit leaves no undo step.
pub(crate) fn remove_locale(
    state: &SharedState,
    app: &AppHandle,
    key: String,
) -> Result<bool, String> {
    let mut next = {
        let s = lock(state)?;
        s.project()
            .ok_or_else(|| "No project is open: open or create one on the Dashboard".to_string())?
            .localization
            .clone()
    };
    if !next.remove_key(&key) {
        return Ok(false);
    }
    let mut s = lock(state)?;
    push_undo(&mut s);
    if let Some(project) = s.project_mut() {
        project.localization = next;
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(true)
}

/// Forgets one language everywhere, plus as the default when it was.
/// Answers how many keys changed.
pub(crate) fn remove_language(
    state: &SharedState,
    app: &AppHandle,
    language: String,
) -> Result<usize, String> {
    let mut next = {
        let s = lock(state)?;
        s.project()
            .ok_or_else(|| "No project is open: open or create one on the Dashboard".to_string())?
            .localization
            .clone()
    };
    let changed = next.remove_language(&language);
    if changed == 0 {
        return Ok(0);
    }
    let mut s = lock(state)?;
    push_undo(&mut s);
    if let Some(project) = s.project_mut() {
        project.localization = next;
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(changed)
}

/// Sets the language a fresh run speaks. Empty reads as English. Answers
/// the normalized tag.
pub(crate) fn set_default_language(
    state: &SharedState,
    app: &AppHandle,
    language: String,
) -> Result<String, String> {
    use blockloom_core::locale::{DEFAULT_LANGUAGE, Localization};
    let mut s = lock(state)?;
    push_undo(&mut s);
    if let Some(project) = s.project_mut() {
        let tag = Localization::normalize_language(&language);
        project.localization.default_language = tag.clone();
        auto_save(&mut s);
        sync_runtime(&mut s);
        emit(app, &mut s);
        return Ok(if tag.is_empty() {
            DEFAULT_LANGUAGE.to_string()
        } else {
            tag
        });
    }
    Err("No project is open: open or create one on the Dashboard".to_string())
}

/// Every language with at least one string, plus the default first. What a
/// language dropdown lists.
pub(crate) fn list_locales(state: &SharedState) -> Result<Vec<String>, String> {
    let s = lock(state)?;
    s.project()
        .map(|project| project.localization.languages())
        .ok_or_else(|| "No project is open: open or create one on the Dashboard".to_string())
}

/// Every save slot with a file on disk for the open project, default first.
/// A slot name doubles as a profile name.
pub(crate) fn save_slots(state: &SharedState) -> Result<Vec<String>, String> {
    let s = lock(state)?;
    s.project()
        .map(|project| blockloom_core::save::list_slots(&project.id))
        .ok_or_else(|| "No project is open: open or create one on the Dashboard".to_string())
}

/// Deletes one save slot's file for the open project without touching the
/// live run. Answers whether a file was there. Save files live outside the
/// document, so this files no undo step.
pub(crate) fn delete_save_slot(state: &SharedState, slot: String) -> Result<bool, String> {
    let s = lock(state)?;
    let Some(project) = s.project() else {
        return Err("No project is open: open or create one on the Dashboard".to_string());
    };
    blockloom_core::save::delete_slot(&project.id, &slot)
}

/// Sets the project's particle budget and whether emitters stay on the CPU.
pub(crate) fn set_vfx(
    state: &SharedState,
    app: &AppHandle,
    vfx: blockloom_core::vfx::VfxSettings,
) -> Result<(), String> {
    let mut vfx = vfx;
    vfx.normalize();
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.vfx = vfx;
        Ok(world)
    })
}

/// Saves the shared rendering budgets and frame-time feedback settings.
pub(crate) fn set_quality(
    state: &SharedState,
    app: &AppHandle,
    mut quality: blockloom_core::quality::Settings,
) -> Result<(), String> {
    quality.normalize();
    registry::write_settings_with(state, app, |settings| {
        let mut settings = settings.clone();
        settings.quality = quality;
        Ok(settings)
    })
}

/// Sets the post-process on the world camera: the whole chain from exposure
/// to grain. What the project settings dialog edits; the runtime seeds
/// its camera components from it on every rebuild.
pub(crate) fn set_post_process(
    state: &SharedState,
    app: &AppHandle,
    post: PostProcess,
) -> Result<(), String> {
    let mut post = post;
    post.normalize();
    registry::write_world(state, app, None, |world| {
        let mut world = world.clone();
        world.post = post;
        Ok(world)
    })
}

/// Sets the output signal, peak brightness and paper white. Takes effect
/// where the display offers HDR; SDR everywhere else.
pub(crate) fn set_display_output(
    state: &SharedState,
    app: &AppHandle,
    display: DisplayOutput,
) -> Result<(), String> {
    let mut display = display;
    display.normalize();
    registry::write_settings_with(state, app, |settings| {
        let mut settings = settings.clone();
        settings.display = display;
        Ok(settings)
    })
}

/// Sets the saved mix: one gain per bus, in linear 0-2. What the project
/// settings dialog edits, and what a rebuilt world reseeds its live gains
/// from. Clamped like a live write, so a stored mix can never blow out.
pub(crate) fn set_sound_mixer(
    state: &SharedState,
    app: &AppHandle,
    mixer: SoundMixer,
) -> Result<(), String> {
    registry::write_settings_with(state, app, |settings| {
        let mut settings = settings.clone();
        settings.sound = SoundMixer {
            master_volume: blockloom_core::sound::clamp_gain(mixer.master_volume),
            music_volume: blockloom_core::sound::clamp_gain(mixer.music_volume),
            sfx_volume: blockloom_core::sound::clamp_gain(mixer.sfx_volume),
        };
        Ok(settings)
    })
}

/// Sets the saved soundscape: weather loops, ducking and the underwater
/// muffle. Normalized like a load, so a stored rule can never be unplayable.
pub(crate) fn set_soundscape(
    state: &SharedState,
    app: &AppHandle,
    mut soundscape: blockloom_core::soundscape::Soundscape,
) -> Result<(), String> {
    registry::write_world(state, app, None, |world| {
        blockloom_core::hearing::validate(&soundscape.hearing, world.mode.is_3d())?;
        soundscape.normalize();
        if let Some(score) = &soundscape.score {
            score.validate()?;
        }
        let mut world = world.clone();
        world.soundscape = soundscape;
        Ok(world)
    })
}

// ─── Actors ────────────────────────────────────────────────────────────────

pub(crate) fn select_actor(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    if s.selected_actor.as_ref() != Some(&actor_id)
        && let Some(open) = &mut s.open
    {
        open.tracker.portal_revision = portals::new_revision();
    }
    s.selected_actor = Some(actor_id);
    s.end_session();
    send_selection(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// A scene view drag landed: writes where the actor now stands, as one undo
/// step. A child placed in its parent's frame gets its offset written too,
/// since that, not its `Place`, is what puts it there.
pub(crate) fn place_from_view(
    s: &mut AppState,
    actor_id: &str,
    placement: Placement,
    offset: Option<[f32; 3]>,
    volume: Option<blockloom_protocol::VolumeBounds>,
) {
    if s.running || s.project().and_then(|p| p.actor(actor_id)).is_none() {
        return;
    }
    if let Err(error) = portals::guard_endpoint(s, actor_id)
        .and_then(|_| cloth::guard_pose(s, actor_id, Some(placement)))
    {
        s.push_log(LogLine::with_kind(
            "error".into(),
            "Placement".into(),
            error,
        ));
        runtime_stale(s);
        sync_runtime(s);
        return;
    }
    push_undo(s);
    // Drags land on float noise; the inspector shouldn't show it.
    let tidy = |value: f32, step: f32| (value / step).round() * step;
    let placement = Placement {
        position: placement.position.map(|v| tidy(v, 1e-4)),
        rotation: placement.rotation.map(|v| tidy(v, 1e-3)),
        scale: tidy(placement.scale, 1e-4),
        stretch: placement.stretch.map(|v| tidy(v, 1e-4)),
    };
    if let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(actor_id)) {
        actor.components.set_placement(placement);
        if let Some(offset) = offset {
            actor
                .components
                .set_parent_offset(Some(offset.map(|v| tidy(v, 1e-4))));
        }
        if let Some(bounds) = volume
            && let Some(mut spec) = actor.components.volume().cloned()
        {
            spec.half_extents = bounds.half_extents.map(|v| tidy(v, 1e-4));
            spec.radius = tidy(bounds.radius, 1e-4);
            spec.blend_distance = tidy(bounds.blend_distance, 1e-4);
            actor
                .components
                .insert(ActorComponent::Volume { volume: spec });
        }
    }
    s.selected_actor = Some(actor_id.to_string());
    auto_save(s);
    sync_runtime(s);
}

/// A path in `folder` for a new file named after `name` that nothing has yet.
fn new_asset_path(dir: &Path, folder: &str, name: &str, extension: &str) -> String {
    let stem: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stem = match stem.trim() {
        "" => "Untitled",
        stem => stem,
    };
    (1..)
        .map(|n| match n {
            1 => format!("{folder}/{stem}.{extension}"),
            n => format!("{folder}/{stem} {n}.{extension}"),
        })
        .find(|path| !dir.join(path).exists())
        .expect("an unused name always exists")
}

/// Adds an actor with a default look for `shape` - see [`default_visual`].
pub(crate) fn add_actor(
    state: &SharedState,
    app: &AppHandle,
    shape: String,
    name: Option<String>,
) -> Result<String, String> {
    let mut s = lock(state)?;
    let visual = default_visual(&shape).ok_or_else(|| format!("Unknown shape \"{shape}\""))?;
    let name = name.unwrap_or_else(|| shape_label(&shape).to_string());
    let actor = Actor::new(name, visual);
    checkpoint::check_scene(&s, |p| Ok(p.add_actor(actor.clone())))?;
    push_undo(&mut s);
    let id = s
        .project_mut()
        .ok_or("No project is open: open or create one on the Dashboard")?
        .add_actor(actor);
    s.selected_actor = Some(id.clone());
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(id)
}

pub(crate) fn duplicate_actor(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
) -> Result<String, String> {
    let mut s = lock(state)?;
    portals::guard_endpoint(&s, &actor_id)?;
    let Some(project) = s.project() else {
        return Err("No project is open: open or create one on the Dashboard".to_string());
    };
    let mut copy = project
        .actor(&actor_id)
        .cloned()
        .ok_or("That actor isn't in this scene: pick one from the actor list")?;
    copy.id = uuid::Uuid::new_v4().simple().to_string();
    // Fresh ids for everything on the canvas, so the copy's blocks are its own.
    for strand in copy.graph.strands_mut() {
        strand.id = uuid::Uuid::new_v4().simple().to_string();
        for instruction in &mut strand.instructions {
            instruction.walk_mut(&mut |ins| {
                ins.id = uuid::Uuid::new_v4().simple().to_string();
            });
        }
    }
    copy.graph.comments.clear();
    // There is one camera, so the copy doesn't get to keep it.
    copy.components.remove("Camera");
    // A copy's colliders and body are its own, not shared with the original.
    copy.refresh_physics_ids();
    copy.refresh_zone_ids();
    cloth::guard_duplicate(&s, &copy)?;
    checkpoint::check_scene(&s, |p| Ok(p.add_actor(copy.clone())))?;
    push_undo(&mut s);
    let id = s.project_mut().unwrap().add_actor(copy);
    s.selected_actor = Some(id.clone());
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(id)
}

pub(crate) fn remove_actor(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    portals::guard_endpoint(&s, &actor_id)?;
    cloth::guard_delete(&s, &actor_id)?;
    checkpoint::check_scene(&s, |p| Ok(p.remove_actor(&actor_id)))?;
    push_undo(&mut s);
    if let Some(project) = s.project_mut() {
        project.remove_actor(&actor_id);
    }
    if s.selected_actor.as_deref() == Some(actor_id.as_str()) {
        s.selected_actor = None;
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// Moves an actor within the list and optionally under another one: `parent`
/// is the id it hangs off afterwards (empty for the top level) and `before`
/// the level-mate it lands in front of (empty for the end of the level).
/// Resolves to whether anything changed. Loops and strangers are refused.
pub(crate) fn move_actor(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    parent: String,
    before: String,
) -> Result<bool, String> {
    let mut s = lock(state)?;
    if !parent.is_empty() {
        portals::guard_endpoint(&s, &actor_id)?;
        cloth::guard_pose(&s, &actor_id, None)?;
    }
    checkpoint::check_scene(&s, |p| p.move_actor(&actor_id, &parent, &before))?;
    push_undo(&mut s);
    let moved = match s.project_mut() {
        Some(project) => project.move_actor(&actor_id, &parent, &before)?,
        None => return Err("No project is open: open or create one on the Dashboard".to_string()),
    };
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(moved)
}

pub(crate) fn rename_actor(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    name: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    checkpoint::check_scene(&s, |p| p.rename_actor(&actor_id, &name))?;
    push_undo_for(
        &mut s,
        Some(EditSession::Comment {
            comment_id: format!("actor-name:{actor_id}"),
        }),
    );
    let result = match s.project_mut() {
        Some(project) => project.rename_actor(&actor_id, &name).map(|_| ()),
        None => Ok(()),
    };
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    result
}

pub(crate) fn set_actor_visual(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    visual: Visual,
) -> Result<(), String> {
    let mut s = lock(state)?;
    checkpoint::check_components(&s, &actor_id, |c| {
        c.set_visual(visual.clone());
        Ok(())
    })?;
    push_undo(&mut s);
    if let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(&actor_id)) {
        actor.components.set_visual(visual);
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn set_actor_placement(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    placement: Placement,
) -> Result<(), String> {
    let mut s = lock(state)?;
    portals::guard_endpoint(&s, &actor_id)?;
    cloth::guard_pose(&s, &actor_id, Some(placement))?;
    checkpoint::check_components(&s, &actor_id, |c| {
        c.set_placement(placement);
        Ok(())
    })?;
    push_undo_for(
        &mut s,
        Some(EditSession::Comment {
            comment_id: format!("actor-placement:{actor_id}"),
        }),
    );
    if let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(&actor_id)) {
        actor.components.set_placement(placement);
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn set_actor_physics(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    physics: Physics,
) -> Result<(), String> {
    let mut s = lock(state)?;
    checkpoint::require_world(&s)?;
    portals::guard_endpoint(&s, &actor_id)?;
    cloth::check_component(
        &s,
        &actor_id,
        "Body",
        &ActorComponent::Body { physics },
        None,
    )?;
    push_undo(&mut s);
    if let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(&actor_id)) {
        actor.components.set_physics(physics);
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn set_actor_visible(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    visible: bool,
) -> Result<(), String> {
    let mut s = lock(state)?;
    checkpoint::check_components(&s, &actor_id, |c| {
        c.set_visible(visible);
        Ok(())
    })?;
    push_undo(&mut s);
    if let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(&actor_id)) {
        actor.components.set_visible(visible);
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

// ─── Components ────────────────────────────────────────────────────────────

/// Adds a component to an actor, or replaces the one of the same name. A
/// custom component is given a name nothing else on the actor is using.
pub(crate) fn add_actor_component(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    mut component: ActorComponent,
) -> Result<String, String> {
    physics::refuse_generic(&component)?;
    check_player_camera(&component)?;
    if let ActorComponent::SoundZone { zone } = &mut component {
        zone.normalize();
    }
    let mut s = lock(state)?;
    check_parent(s.project(), &actor_id, &component)?;
    cloth::check_component(&s, &actor_id, component.name(), &component, None)?;
    portals::check_component(&s, &actor_id, component.name(), &component, None)?;
    checkpoint::check_components(&s, &actor_id, |c| Ok(c.insert(component.clone())))?;
    push_undo(&mut s);
    let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(&actor_id)) else {
        return Err("That actor isn't in this scene: pick one from the actor list".to_string());
    };
    if let ActorComponent::Custom { name, .. } = &mut component {
        *name = actor.components.unique_custom_name(name);
    }
    let name = component.name().to_string();
    actor.components.insert(component);
    if name == "Camera" {
        s.project_mut()
            .expect("checked above")
            .claim_camera(&actor_id);
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(name)
}

/// Replaces a component in place, keyed by the name it already has - what
/// every field in the inspector writes through.
/// Gives a model actor an Animation component with a clip and a state for
/// every animation its glTF file holds, keeping whatever the actor's animator
/// already names. Answers how many clips it added.
pub(crate) fn animate_from_model(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
) -> Result<usize, String> {
    let mut s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let actor = s
        .project()
        .and_then(|p| p.actor(&actor_id))
        .ok_or("That actor isn't in this scene: pick one from the actor list")?;
    let Some(blockloom_core::scene::Visual::Model { path, .. }) = actor.visual() else {
        return Err(format!("{} doesn't look like a model", actor.name));
    };
    let file = blockloom_core::assets::resolve(&dir, path)
        .ok_or_else(|| format!("{path} isn't in the project's assets"))?;
    let info = pipeline::inspect_model_file(&file)?;
    if info.clips.is_empty() {
        return Err(format!("{path} has no animations"));
    }
    let mut spec = actor
        .components
        .animation()
        .cloned()
        .unwrap_or_else(|| serde_json::from_str("{}").expect("an empty animation spec parses"));
    let motor = actor
        .components
        .character_motor()
        .cloned()
        .unwrap_or_else(|| {
            blockloom_core::physics::motor::CharacterMotorSpec::for_mode(
                blockloom_core::scene::Mode::ThreeD,
            )
        });
    let added = spec.add_model_clips(&info.clips)
        + usize::from(spec.add_locomotion(motor.walk_speed, motor.sprint_speed));
    // With feet named for IK, steps keep pace with the ground.
    if let Ok(glb) = std::fs::read(&file) {
        spec.measure_ik_strides(&glb);
    }
    push_undo(&mut s);
    let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(&actor_id)) else {
        return Err("That actor isn't in this scene: pick one from the actor list".to_string());
    };
    actor
        .components
        .insert(ActorComponent::Animation { animation: spec });
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(added)
}

/// Names the body parts of a model actor that its Animation component has no
/// bone for yet, from the bones' own names. Answers how many it named, the
/// parts as they stand now, and a line for each name the model doesn't have.
pub(crate) fn name_body_parts(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
) -> Result<serde_json::Value, String> {
    let mut s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let actor = s
        .project()
        .and_then(|p| p.actor(&actor_id))
        .ok_or("That actor isn't in this scene: pick one from the actor list")?;
    let Some(blockloom_core::scene::Visual::Model { path, scale, .. }) = actor.visual() else {
        return Err(format!(
            "{} has no model: give it a Model shape first",
            actor.name
        ));
    };
    let file = blockloom_core::assets::resolve(&dir, path)
        .ok_or_else(|| format!("{path} isn't in the project's assets: choose the model again"))?;
    let bytes = std::fs::read(&file)
        .map_err(|e| format!("Can't read {path} ({e}): choose the model again"))?;
    let model = blockloom_core::skeleton::Skeleton::read(&bytes)?;
    let mut spec = actor.components.animation().cloned().unwrap_or_default();
    let mut ik = spec.ik.clone().unwrap_or_default();
    let had_feet = !ik.feet.is_empty();
    let named = model.name_parts(&mut ik);
    if !had_feet
        && ik.foot_height == 0.0
        && let Some(foot) = ik.feet.first().and_then(|foot| model.find(foot))
    {
        ik.foot_height = model.sole(foot) * scale[1] * actor.placement().scale3()[1];
    }
    ik.normalize();
    let problems = model.check(&ik);
    let parts: serde_json::Map<_, _> = ik
        .named_parts()
        .into_iter()
        .filter(|(part, _)| *part != "foot")
        .map(|(part, bone)| (part.to_string(), bone.into()))
        .chain((!ik.feet.is_empty()).then(|| ("feet".to_string(), serde_json::json!(ik.feet))))
        .collect();
    if named > 0 {
        spec.ik = Some(ik);
        spec.measure_ik_strides(&bytes);
        push_undo(&mut s);
        let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(&actor_id)) else {
            return Err("That actor isn't in this scene: pick one from the actor list".to_string());
        };
        actor
            .components
            .insert(ActorComponent::Animation { animation: spec });
        auto_save(&mut s);
        sync_runtime(&mut s);
        emit(app, &mut s);
    }
    Ok(serde_json::json!({ "named": named, "parts": parts, "problems": problems }))
}

/// A structure change needs its own undo step. Only a single distance
/// field can vary within a tree while editing a number.
fn component_edit_session(
    project: Option<&Project>,
    actor_id: &str,
    name: &str,
    component: &ActorComponent,
) -> Option<EditSession> {
    use blockloom_core::ai::BehaviorNode::{Selector, Sequence, TargetNear};

    let mut comment_id = format!("actor-component:{actor_id}:{name}");
    if let ActorComponent::Brain { brain } = component {
        let mut old = &project?.actor(actor_id)?.components.brain()?.tree;
        let mut new = &brain.tree;
        if old != new {
            loop {
                match (old, new) {
                    (TargetNear { .. }, TargetNear { .. }) => {
                        comment_id.push_str("/distance");
                        break;
                    }
                    (Selector { children: a }, Selector { children: b })
                    | (Sequence { children: a }, Sequence { children: b })
                        if a.len() == b.len() =>
                    {
                        let mut changed = a.iter().zip(b).enumerate().filter(|(_, (a, b))| a != b);
                        let (index, pair) = changed.next()?;
                        if changed.next().is_some() {
                            return None;
                        }
                        comment_id.push_str(&format!("/{index}"));
                        (old, new) = pair;
                    }
                    _ => return None,
                }
            }
        }
    }
    Some(EditSession::Comment { comment_id })
}

pub(crate) fn set_actor_component(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    name: String,
    mut component: ActorComponent,
    separate_undo: bool,
    portal_revision: Option<String>,
) -> Result<(), String> {
    physics::refuse_generic(&component)?;
    check_player_camera(&component)?;
    if let ActorComponent::SoundZone { zone } = &mut component {
        zone.normalize();
    }
    if let ActorComponent::Animation { animation } = &mut component {
        for space in animation.states.iter_mut().filter_map(|s| s.blend.as_mut()) {
            if !space.normalize_gait_sounds() {
                return Err(format!(
                    "Invalid footsteps: use up to {} unique IDs, project audio files and phases from 0 to below 1",
                    blockloom_core::animation::MAX_GAIT_SOUNDS
                ));
            }
        }
    }
    let mut s = lock(state)?;
    check_parent(s.project(), &actor_id, &component)?;
    if let ActorComponent::Material { material, .. } = &mut component {
        material.normalize();
    }
    if let ActorComponent::Terrain { terrain } = &mut component {
        terrain.normalize();
    }
    if let ActorComponent::Water { water } = &mut component {
        water.normalize();
    }
    if let ActorComponent::Buoyancy { buoyancy } = &mut component {
        buoyancy.normalize();
    }
    if let ActorComponent::JobSpot { job_spot } = &mut component {
        job_spot.normalize();
    }
    if let ActorComponent::Passage { passage } = &mut component {
        passage.normalize();
    }
    if let ActorComponent::Pathfinder { pathfinder } = &mut component {
        pathfinder.normalize();
    }
    if let ActorComponent::Crossing { crossing } = &mut component {
        crossing.normalize();
    }
    if let ActorComponent::MovingDeck { moving_deck } = &mut component {
        moving_deck.normalize();
    }
    if let ActorComponent::DeckStop { deck_stop } = &mut component {
        deck_stop.normalize();
    }
    if let ActorComponent::Grabbable { grabbable } = &mut component {
        grabbable.normalize();
    }
    if let ActorComponent::VrPlayer { vr_player } = &mut component {
        vr_player.normalize();
    }
    if let ActorComponent::VrSticks { vr_sticks } = &mut component {
        vr_sticks.normalize();
    }
    if let ActorComponent::VrWorn { vr_worn } = &mut component {
        vr_worn.normalize();
    }
    // Inspector actions commit complete edits. Typing into a live field still coalesces.
    cloth::check_component(&s, &actor_id, &name, &component, portal_revision.as_deref())?;
    portals::check_component(&s, &actor_id, &name, &component, portal_revision.as_deref())?;
    checkpoint::check_components(&s, &actor_id, |c| {
        rename_or_replace(c, &name, component.clone())
    })?;
    let session = if separate_undo || portal_revision.is_some() {
        None
    } else {
        component_edit_session(s.project(), &actor_id, &name, &component)
    };
    push_undo_for(&mut s, session);
    let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(&actor_id)) else {
        return Err("That actor isn't in this scene: pick one from the actor list".to_string());
    };
    let result = rename_or_replace(&mut actor.components, &name, component);
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    result
}

/// A player camera with a nonsense setting is refused with the field named.
fn check_player_camera(component: &ActorComponent) -> Result<(), String> {
    let ActorComponent::PlayerCamera { player_camera } = component else {
        return Ok(());
    };
    let problems = player_camera.validate();
    if problems.is_empty() {
        return Ok(());
    }
    Err(problems
        .iter()
        .map(|(field, why)| format!("{field}: {why}"))
        .collect::<Vec<_>>()
        .join("; "))
}

/// A `Parent` has to name another actor that isn't already hanging off this
/// one. `apply_parenting` walks the chain once a step from the roots down,
/// and a loop has no root to start at.
fn check_parent(
    project: Option<&Project>,
    actor_id: &str,
    component: &ActorComponent,
) -> Result<(), String> {
    let ActorComponent::Parent { parent, .. } = component else {
        return Ok(());
    };
    if parent.is_empty() {
        return Ok(());
    }
    let Some(project) = project else {
        return Ok(());
    };
    if parent == actor_id {
        return Err("An actor can't hang off itself".to_string());
    }
    let Some(other) = project.actor(parent) else {
        return Err("No such actor to hang off: pick a parent from the actor list".to_string());
    };
    let parents: HashMap<String, String> = project
        .actors
        .iter()
        .filter_map(|actor| Some((actor.id.clone(), actor.parent()?.to_string())))
        .collect();
    if project::reaches(&parents, parent, actor_id) {
        return Err(format!(
            "\"{}\" already hangs off this actor, so it can't be its parent",
            other.name
        ));
    }
    Ok(())
}

/// Writes `component` over the one called `name`. A custom component that
/// came back under a different name has been renamed, so it takes the old
/// one's place in the list rather than being appended. A script names its
/// old path as `name` when an actor runs several, so one card edits one
/// slot instead of appending another.
fn rename_or_replace(
    components: &mut Components,
    name: &str,
    component: ActorComponent,
) -> Result<(), String> {
    if let ActorComponent::Script { path: new_path } = &component {
        if name != "Script" {
            let Some(index) = components.0.iter().position(|slot| match slot {
                ActorComponent::Script { path } => path == name,
                _ => false,
            }) else {
                return Err(format!("No script \"{name}\" to change"));
            };
            if new_path != name && components.scripts().any(|other| other == new_path) {
                return Err(format!("This actor already runs {new_path}"));
            }
            components.0[index] = component;
            return Ok(());
        }
        // Legacy `name == "Script"`: one script means a path change for that
        // slot; several means an append, since the caller didn't say which.
        if components.count("Script") == 1
            && let Some(index) = components
                .0
                .iter()
                .position(|slot| matches!(slot, ActorComponent::Script { .. }))
        {
            components.0[index] = component;
            return Ok(());
        }
        components.insert(component);
        return Ok(());
    }
    if component.name() == name {
        components.insert(component);
        return Ok(());
    }
    if components.contains(component.name()) {
        return Err(format!(
            "This actor already has a \"{}\" component",
            component.name()
        ));
    }
    let Some(index) = components.0.iter().position(|slot| slot.name() == name) else {
        return Err(format!("No \"{name}\" component to change"));
    };
    components.0[index] = component;
    Ok(())
}

pub(crate) fn remove_actor_component(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    name: String,
    portal_revision: Option<String>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    cloth::check_remove(&s, &actor_id, &name, portal_revision.as_deref())?;
    checkpoint::check_components(&s, &actor_id, |c| Ok(c.remove(&name)))?;
    if matches!(name.as_str(), "Room" | "Place" | "Parent" | "Body") {
        portals::guard_endpoint(&s, &actor_id)?;
    }
    push_undo(&mut s);
    if let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(&actor_id)) {
        actor.components.remove(&name);
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// The look a freshly added actor gets. 2D sizes are in pixels and 3D ones in
/// metres, which is why the numbers are so different.
fn default_visual(shape: &str) -> Option<Visual> {
    Some(match shape {
        "Rect" => Visual::Rect {
            color: "#4C97FF".to_string(),
            size: [60.0, 60.0],
        },
        "Circle" => Visual::Circle {
            color: "#FFAB19".to_string(),
            radius: 30.0,
        },
        "Image" => Visual::Image {
            path: String::new(),
            size: [80.0, 80.0],
        },
        "Cuboid" => Visual::Cuboid {
            color: "#4C97FF".to_string(),
            size: [1.0, 1.0, 1.0],
        },
        "Sphere" => Visual::Sphere {
            color: "#FFAB19".to_string(),
            radius: 0.5,
        },
        "Capsule" => Visual::Capsule {
            color: "#40BF4A".to_string(),
            radius: 0.4,
            height: 1.0,
        },
        "Plane" => Visual::Plane {
            color: "#3E4A5B".to_string(),
            size: [20.0, 20.0],
        },
        "Model" => Visual::Model {
            path: String::new(),
            tint: "#4C97FF".to_string(),
            scale: [1.0, 1.0, 1.0],
            animation: String::new(),
        },
        "Tilemap" => Visual::Tilemap {
            tilemap: blockloom_core::material::Tilemap::default(),
        },
        _ => return None,
    })
}

fn shape_label(shape: &str) -> &str {
    match shape {
        "Rect" => "Square",
        "Circle" => "Ball",
        "Image" => "Sprite",
        "Cuboid" => "Box",
        "Sphere" => "Ball",
        "Capsule" => "Body",
        "Plane" => "Ground",
        "Model" => "Model",
        "Tilemap" => "Tiles",
        other => other,
    }
}

// ─── Running ───────────────────────────────────────────────────────────────

/// Play: brings up a runtime for this project's dimension if there isn't one,
/// hands it the project, and starts it. `headset` plays it in VR.
pub(crate) fn run_project(
    backend: &Backend,
    state: &SharedState,
    app: &AppHandle,
    headset: bool,
) -> Result<(), String> {
    {
        let mut s = lock(state)?;
        if s.project().is_some_and(|p| p.checkpoint.is_some()) {
            return checkpoint::play(backend, &mut s, app, headset);
        }
    }
    plugins::refresh_imports(state, app);
    let mut s = lock(state)?;
    if s.project().is_some_and(|p| p.checkpoint.is_some()) {
        return Err("Project changed during import: press Play again".into());
    }
    if corridors::refresh(&mut s) {
        auto_save(&mut s);
    }
    let Some(project) = s.project().cloned() else {
        return Err("No project is open: open or create one on the Dashboard".to_string());
    };
    if headset && !project.world.mode.is_3d() {
        return Err("VR plays 3D scenes: switch the project to 3D, or press Play".to_string());
    }
    blockloom_core::pack::validate_continuous_portal_target(&project, !headset)?;
    // Missing plugin data is a report, not a game that quietly does less.
    plugins::preflight_run(&s)?;
    let checked_player =
        adapter_check::validate(&s, build::host().map_or("unknown", |t| t.triple))?;
    physics::preflight(&project, s.project_dir(), "Play")?;
    flush_save(&mut s);
    // Built before the world is handed over, so a script that won't compile
    // shows its errors in the log instead of silently doing nothing.
    let _ = build_scripts(&mut s);
    let dir = s
        .project_dir()
        .map(|dir| dir.to_string_lossy().into_owned());
    // The plugin code this run hosts in its world.
    let loadout = plugins::loadout(&s);

    let wrong_kind = s
        .runtime
        .as_ref()
        .is_some_and(|runtime| runtime.mode != project.world.mode || runtime.headset != headset);
    if wrong_kind {
        s.runtime = None;
        s.headset = None;
    }
    if s.runtime.is_none() {
        s.block_run = Default::default();
        s.runtime = Some(RuntimeHandle::spawn(
            project.world.mode,
            backend.clone(),
            s.embedded.clone(),
            match checked_player {
                Some(player) => Some(player),
                None => project_runtime_for(&s)?,
            },
            isolate_runtime(&s),
            headset,
        )?);
        greet(&mut s);
    }

    // Before Start, so a failure in the first tick is heard too.
    s.block_run.failed.clear();
    s.send_block_watch();
    let Some(runtime) = s.runtime.as_mut() else {
        return Err("The game isn't running: press Play first".to_string());
    };
    let alive = runtime.send(&blockloom_protocol::EditorMessage::Load {
        project: Box::new(project),
        dir,
    }) && runtime.send(&blockloom_protocol::EditorMessage::Plugins { loadout })
        && runtime.send(&blockloom_protocol::EditorMessage::Start);
    // A run can switch scenes in the world's copy.
    runtime_stale(&mut s);
    if !alive {
        s.runtime = None;
        return Err(
            "Lost the connection to the game runtime: press Play to start it again".to_string(),
        );
    }
    // The sidecar belongs to the process, so a fresh runtime re-enables it.
    if s.preview_enabled {
        let headless = s.preview_headless;
        let runtime = s.runtime.as_mut().expect("checked above");
        if !runtime.send(&blockloom_protocol::EditorMessage::Preview {
            enabled: true,
            headless,
        }) {
            s.preview_port = None;
        }
    }
    s.interface_design = None;
    s.interface_layout = None;
    s.log.clear();
    s.running = true;
    s.paused = false;
    if let Some(open) = &mut s.open {
        open.tracker.portal_revision = portals::new_revision();
    }
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn stop_project(
    backend: &Backend,
    state: &SharedState,
    app: &AppHandle,
) -> Result<(), String> {
    let mut s = lock(state)?;
    s.interface_design = None;
    s.interface_layout = None;
    if let Some(runtime) = s.runtime.as_mut()
        && !runtime.send(&blockloom_protocol::EditorMessage::Stop)
    {
        s.runtime = None;
    }
    s.running = false;
    s.paused = false;
    // Taking the headset off again brings back the world the editor edits.
    let headset = s.runtime.as_ref().is_some_and(|runtime| runtime.headset);
    if headset {
        s.runtime = None;
        s.headset = None;
    }
    emit(app, &mut s);
    drop(s);
    if headset {
        open_world(backend, state, app)?;
    }
    Ok(())
}

pub(crate) fn lan_command(
    state: &SharedState,
    message: blockloom_protocol::EditorMessage,
) -> Result<(), String> {
    let mut s = lock(state)?;
    checkpoint::require_world(&s)?;
    if !s.running {
        return Err("Start the project before using LAN controls".into());
    }
    let runtime = s.runtime.as_mut().ok_or("No game runtime is connected")?;
    if !runtime.send(&message) {
        return Err("Lost the connection to the game runtime: press Play to start it again".into());
    }
    Ok(())
}

pub(crate) fn session_status(
    state: &SharedState,
) -> Result<blockloom_protocol::LanSessionStatus, String> {
    let s = lock(state)?;
    Ok(s.runtime
        .as_ref()
        .and(s.lan_session.clone())
        .unwrap_or_default())
}

pub(crate) fn pause_project(
    state: &SharedState,
    app: &AppHandle,
    paused: bool,
) -> Result<(), String> {
    let mut s = lock(state)?;
    checkpoint::require_world(&s)?;
    if let Some(runtime) = s.runtime.as_mut()
        && !runtime.send(&blockloom_protocol::EditorMessage::Pause { paused })
    {
        s.runtime = None;
        s.running = false;
        s.paused = false;
        s.status = None;
        emit(app, &mut s);
        return Err(
            "Lost the connection to the game runtime: press Play to start it again".to_string(),
        );
    }
    s.paused = paused && s.running;
    emit(app, &mut s);
    Ok(())
}

/// Brings up a world for the scene view to edit: the project loaded but not
/// started. Does nothing while one is already up for this dimension.
pub(crate) fn open_world(
    backend: &Backend,
    state: &SharedState,
    app: &AppHandle,
) -> Result<(), String> {
    let mut s = lock(state)?;
    commit(&mut s);
    let Some(project) = s.project().cloned() else {
        return Err("No project is open: open or create one on the Dashboard".to_string());
    };
    if project.checkpoint.is_some() {
        return Ok(());
    }
    if s.runtime
        .as_ref()
        .is_some_and(|runtime| runtime.mode == project.world.mode)
    {
        return Ok(());
    }
    s.runtime = None;
    s.runtime = Some(RuntimeHandle::spawn(
        project.world.mode,
        backend.clone(),
        s.embedded.clone(),
        project_runtime_for(&s)?,
        isolate_runtime(&s),
        false,
    )?);
    let dir = s
        .project_dir()
        .map(|dir| dir.to_string_lossy().into_owned());
    let loadout = plugins::loadout(&s);
    let alive = greet(&mut s)
        && s.runtime.as_mut().is_some_and(|runtime| {
            runtime.send(&blockloom_protocol::EditorMessage::Load {
                project: Box::new(project),
                dir,
            }) && runtime.send(&blockloom_protocol::EditorMessage::Plugins { loadout })
        });
    // A new world has no design session: hand it the open one.
    s.interface_layout = None;
    let design = s.interface_design.clone();
    let alive = alive
        && (design.is_none()
            || s.runtime.as_mut().is_some_and(|runtime| {
                runtime.send(&blockloom_protocol::EditorMessage::InterfaceDesign { design })
            }));
    if !alive {
        s.runtime = None;
        emit(app, &mut s);
        return Err(
            "Lost the connection to the game runtime: press Play to start it again".to_string(),
        );
    }
    if let Some(open) = &mut s.open {
        open.tracker.runtime_synced();
    }
    if s.preview_enabled {
        let headless = s.preview_headless;
        let shown = s.runtime.as_mut().is_some_and(|runtime| {
            runtime.send(&blockloom_protocol::EditorMessage::Preview {
                enabled: true,
                headless,
            })
        });
        if !shown {
            s.preview_port = None;
        }
    }
    s.running = false;
    s.paused = false;
    emit(app, &mut s);
    Ok(())
}

/// How the scene view edits: the tool, snapping and its steps. An editor
/// preference, so it isn't saved with the project.
pub(crate) fn set_scene_view(
    state: &SharedState,
    view: blockloom_protocol::SceneView,
) -> Result<(), String> {
    let mut s = lock(state)?;
    s.scene_view = view.clone();
    if let Some(runtime) = s.runtime.as_mut()
        && !runtime.send(&blockloom_protocol::EditorMessage::SceneView(view))
    {
        s.runtime = None;
    }
    Ok(())
}

/// Shows what a run's blocks are doing on the open canvas, or stops.
pub(crate) fn watch_blocks(state: &SharedState, app: &AppHandle, on: bool) -> Result<(), String> {
    let mut s = lock(state)?;
    s.watch_blocks = on;
    app.publish(&mut s);
    Ok(())
}

/// Points the scene view's camera at the selected actor.
pub(crate) fn frame_selected(state: &SharedState) -> Result<(), String> {
    let mut s = lock(state)?;
    send_selection(&mut s);
    if let Some(runtime) = s.runtime.as_mut()
        && !runtime.send(&blockloom_protocol::EditorMessage::FrameSelected)
    {
        s.runtime = None;
    }
    Ok(())
}

/// Saves the Game view's next frame, linear and before tonemapping, as an
/// OpenEXR file under the project's `screenshots/`. Answers with its path;
/// the world says in the run log once it is written.
pub(crate) fn capture_exr(state: &SharedState) -> Result<String, String> {
    let mut s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let name: String = s
        .project()
        .map(|project| project.name.as_str())
        .unwrap_or("Screenshot")
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis())
        .unwrap_or(0);
    let path = dir
        .join("screenshots")
        .join(format!("{} {stamp}.exr", name.trim()));
    let path = path.to_string_lossy().into_owned();
    let Some(runtime) = s.runtime.as_mut() else {
        return Err("Open the Game view to capture it".to_string());
    };
    if !runtime.send(&blockloom_protocol::EditorMessage::CaptureExr { path: path.clone() }) {
        s.runtime = None;
        return Err("The game world has stopped: press Play to start it again".to_string());
    }
    Ok(path)
}

/// Asks the world to bake light probes where they stand - `actors`, or every
/// probe when empty - into `.blockloom/probes`. Answers with how many were
/// asked for; each bake says so in the run log once it is written.
pub(crate) fn bake_probes(state: &SharedState, actors: Vec<String>) -> Result<usize, String> {
    let mut s = lock(state)?;
    let project = s
        .project()
        .ok_or("No project is open: open or create one on the Dashboard")?;
    if !project.world.mode.is_3d() {
        return Err("Light probes need a 3D world".to_string());
    }
    let probes: Vec<String> = project
        .actors
        .iter()
        .filter(|actor| actor.components.probe().is_some())
        .map(|actor| actor.id.clone())
        .collect();
    let wanted: Vec<String> = if actors.is_empty() {
        probes
    } else {
        if let Some(missing) = actors.iter().find(|id| !probes.contains(id)) {
            return Err(format!("{missing} has no Probe component"));
        }
        actors
    };
    if wanted.is_empty() {
        return Err("Nothing carries a Probe component: add one to an actor first".to_string());
    }
    let count = wanted.len();
    let Some(runtime) = s.runtime.as_mut() else {
        return Err("Open the Game view to bake probes".to_string());
    };
    if !runtime.send(&blockloom_protocol::EditorMessage::BakeProbes { actors: wanted }) {
        s.runtime = None;
        return Err("The game world has stopped: press Play to start it again".to_string());
    }
    Ok(count)
}

/// Every light probe's bake: whether one is on disk, and whether the probe
/// or the scene it sees has moved on since.
pub(crate) fn probe_status(
    state: &SharedState,
) -> Result<Vec<blockloom_core::probe::ProbeStatus>, String> {
    let s = lock(state)?;
    let dir = s
        .project_dir()
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let project = s
        .project()
        .ok_or("No project is open: open or create one on the Dashboard")?;
    Ok(blockloom_core::probe::statuses(project, dir))
}

/// Closes the game window without touching the project.
pub(crate) fn close_runtime(state: &SharedState, app: &AppHandle) -> Result<(), String> {
    let mut s = lock(state)?;
    s.runtime = None;
    s.running = false;
    s.paused = false;
    s.status = None;
    s.preview_port = None;
    s.preview_enabled = s.embedded.is_some();
    emit(app, &mut s);
    Ok(())
}

/// Turns the embedded preview sidecar on or off. The runtime serves MJPEG on
/// loopback and reports the port, which the viewport reads directly. The
/// window stays up unless headless mode hides it.
pub(crate) fn set_preview_enabled(
    state: &SharedState,
    app: &AppHandle,
    enabled: bool,
) -> Result<(), String> {
    let mut s = lock(state)?;
    // An embedded world has nowhere else to be seen.
    let enabled = enabled || s.embedded.is_some();
    s.preview_enabled = enabled;
    if !enabled {
        s.preview_port = None;
    }
    let headless = s.preview_headless;
    if let Some(runtime) = s.runtime.as_mut()
        && !runtime.send(&blockloom_protocol::EditorMessage::Preview { enabled, headless })
    {
        s.runtime = None;
        s.running = false;
        s.paused = false;
        s.status = None;
        s.preview_port = None;
        emit(app, &mut s);
        return Err(
            "Lost the connection to the game runtime: press Play to start it again".to_string(),
        );
    }
    emit(app, &mut s);
    Ok(())
}

/// Hides the runtime's OS window while the preview stream runs, or brings it
/// back. Re-sends the preview state when the sidecar is up, which applies
/// live: starting the sidecar is idempotent, so the stream keeps serving.
pub(crate) fn set_preview_headless(
    state: &SharedState,
    app: &AppHandle,
    headless: bool,
) -> Result<(), String> {
    let mut s = lock(state)?;
    s.preview_headless = headless;
    let (enabled, headless) = (s.preview_enabled, s.preview_headless);
    if enabled
        && let Some(runtime) = s.runtime.as_mut()
        && !runtime.send(&blockloom_protocol::EditorMessage::Preview { enabled, headless })
    {
        s.runtime = None;
        s.running = false;
        s.paused = false;
        s.status = None;
        s.preview_port = None;
        emit(app, &mut s);
        return Err(
            "Lost the connection to the game runtime: press Play to start it again".to_string(),
        );
    }
    emit(app, &mut s);
    Ok(())
}

/// Forwards one viewport input event to the runtime. Sent often, so this
/// skips the state broadcast: nothing in the snapshot changed.
pub(crate) fn preview_input(
    state: &SharedState,
    input: blockloom_protocol::PreviewInput,
) -> Result<(), String> {
    let mut s = lock(state)?;
    if let Some(runtime) = s.runtime.as_mut()
        && !runtime.send(&blockloom_protocol::EditorMessage::PreviewInput { input })
    {
        s.runtime = None;
        s.running = false;
        s.paused = false;
        s.status = None;
        s.preview_port = None;
        return Err(
            "Lost the connection to the game runtime: press Play to start it again".to_string(),
        );
    }
    Ok(())
}

/// Advances a paused world by one fixed tick. Ignored unless paused.
pub(crate) fn step_project(state: &SharedState, app: &AppHandle) -> Result<(), String> {
    let mut s = lock(state)?;
    checkpoint::require_world(&s)?;
    if let Some(runtime) = s.runtime.as_mut()
        && !runtime.send(&blockloom_protocol::EditorMessage::Step)
    {
        s.runtime = None;
        s.running = false;
        s.paused = false;
        s.status = None;
        s.preview_port = None;
        emit(app, &mut s);
        return Err(
            "Lost the connection to the game runtime: press Play to start it again".to_string(),
        );
    }
    emit(app, &mut s);
    Ok(())
}

/// Plays the project's playmode tests (strands under `when test runs`)
/// headless in a runtime process of their own, `only` or all of them. The
/// document as it stands is what runs, saved or not.
pub(crate) fn run_tests(
    state: &SharedState,
    app: &AppHandle,
    only: Option<String>,
    ticks: Option<u64>,
) -> Result<serde_json::Value, String> {
    let (project, runtime, dir) = {
        let s = lock(state)?;
        checkpoint::require_world(&s)?;
        let project = s
            .project()
            .cloned()
            .ok_or("No project is open: open or create one on the Dashboard")?;
        let runtime = project_runtime_for(&s)?.unwrap_or_else(blockloom_protocol::runtime_path);
        (project, runtime, s.project_dir().map(Path::to_path_buf))
    };
    let pack = blockloom_core::pack::GamePack::new(project);
    let text = serde_json::to_string(&pack).map_err(|e| e.to_string())?;
    let file = std::env::temp_dir().join(format!(
        "blockloom-tests-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::write(&file, text).map_err(|e| format!("couldn't write the test pack: {e}"))?;
    let mut command = blockloom_core::process::background_command(runtime);
    command.arg("--test").arg(&file);
    if let Some(dir) = dir {
        command.arg("--project-dir").arg(dir);
    }
    if let Some(only) = only.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        command.arg("--name").arg(only);
    }
    if let Some(ticks) = ticks {
        command.arg("--ticks").arg(ticks.to_string());
    }
    let output = command.output();
    let _ = std::fs::remove_file(&file);
    let output = output.map_err(|e| format!("couldn't start the game runtime to test: {e}"))?;
    let tests: Vec<serde_json::Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    if tests.is_empty() {
        let why = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if why.is_empty() {
            "The test run ended without a result".to_string()
        } else {
            why
        });
    }
    let failed = tests.iter().filter(|t| t["passed"] != true).count();
    // The run log is where the editor reads the verdicts.
    {
        let mut s = lock(state)?;
        for test in &tests {
            let name = test["name"].as_str().unwrap_or_default();
            let ticks = test["ticks"].as_u64().unwrap_or_default();
            let line = if test["passed"] == true {
                LogLine::with_kind(
                    "info".into(),
                    "Tests".into(),
                    format!("Passed \"{name}\" in {ticks} ticks"),
                )
            } else {
                let reason = test["reason"].as_str().unwrap_or_default();
                LogLine::with_kind(
                    "error".into(),
                    "Tests".into(),
                    format!("Failed \"{name}\" after {ticks} ticks: {reason}"),
                )
            };
            s.push_log(line);
        }
        emit(app, &mut s);
    }
    Ok(serde_json::json!({
        "passed": tests.len() - failed,
        "failed": failed,
        "tests": tests,
    }))
}

/// [`build_scripts_for`] aimed at this machine, which is what Play needs.
fn build_scripts(s: &mut AppState) -> usize {
    build_scripts_for(s, None)
}

/// Builds every guest-language script through its own toolchain, answering how
/// many failed. A missing toolchain is reported once per language, with how to
/// get it, rather than once per script.
fn build_guest_scripts(
    s: &mut AppState,
    dir: &Path,
    guests: Vec<(String, String)>,
    live: bool,
) -> usize {
    let mut failed = 0;
    let mut said: Vec<lang::Language> = Vec::new();
    for (actor, path) in guests {
        let Some(language) = lang::Language::of(&path) else {
            continue;
        };
        if let Err(error) = language.available() {
            failed += 1;
            if live {
                s.record_script_status(&path, "build_failed", Some(error.clone()));
            }
            if !said.contains(&language) {
                said.push(language);
                s.push_log(LogLine::error(
                    "Scripts".to_string(),
                    format!("{error} Blocks still run."),
                ));
            }
            continue;
        }
        let result = lang::build_guest(dir, &path).map(|_| ());
        if live {
            s.record_script_status(
                &path,
                if result.is_ok() {
                    "built"
                } else {
                    "build_failed"
                },
                result.as_ref().err().cloned(),
            );
        }
        if let Err(error) = result {
            failed += 1;
            s.push_log(LogLine::script_error(
                actor,
                &path,
                format!("{path} didn't build:\n{error}"),
            ));
        }
    }
    failed
}

/// Compiles every actor's script for `target` (`None` being this machine),
/// logging whatever rustc has to say about the ones that fail and answering
/// how many did. A failed script just doesn't load, so Play carries on - a
/// build can't, since the game would ship without it. Without a toolchain
/// there is one log line, not one per script: blocks still run, only scripts
/// stay quiet.
fn build_scripts_for(s: &mut AppState, target: Option<&str>) -> usize {
    let Some(dir) = s.project_dir().map(Path::to_path_buf) else {
        return 0;
    };
    let all: Vec<(String, String)> = s
        .project()
        .into_iter()
        .flat_map(|project| project.actors.iter())
        .flat_map(|actor| {
            actor
                .components
                .scripts()
                // A `.wasm` script is built by its language's own toolchain.
                .filter(|path| !path.to_ascii_lowercase().ends_with(".wasm"))
                .map(|path| (actor.name.clone(), path.to_string()))
                .collect::<Vec<_>>()
        })
        .collect();
    // A guest language builds through its own toolchain into one wasm module;
    // only Rust goes through cargo. Cross-building a guest script is the same
    // module either way, so a target build runs it once too.
    let (guests, scripts): (Vec<_>, Vec<_>) = all
        .into_iter()
        .partition(|(_, path)| lang::Language::of(path).is_some_and(|l| !l.is_rust()));
    let mut failed = build_guest_scripts(s, &dir, guests, target.is_none());
    // Desktop and web players share each system's wasm build.
    if !target.is_some_and(android::is_android) {
        failed += build_systems(s, &dir);
    }
    if scripts.is_empty() {
        return failed;
    }
    if target.is_none()
        && let Err(error) = script::toolchain_version()
    {
        for (_, path) in &scripts {
            s.record_script_status(path, "build_failed", Some(error.clone()));
        }
        s.push_log(LogLine::error("Scripts".to_string(), format!(
                "Scripts need a Rust toolchain and this machine doesn't have one, so {} script(s) won't run. Blocks still run. {error}",
                scripts.len()
            )));
        return failed + scripts.len();
    }
    // Android links through the NDK wrapper, which a direct rustc call only
    // takes as `-C linker=`. Anything else links the way Play does.
    let linker = target
        .filter(|triple| android::is_android(triple))
        .and_then(android::ndk_linker_for);
    // The sandbox loads the wasm build of each script, so Play builds it
    // alongside the native library when this machine can. Best effort: a
    // missing wasm target is ordinary (rust-lld ships with it, but std for
    // it is a separate download), and a wasm-only failure must never fail
    // Play when the native library the run actually loads is fine.
    let wasm_target: Option<&str> = (target.is_none()
        && script::target_installed(script::WEB_TARGET).is_ok())
    .then_some(script::WEB_TARGET);
    for (actor, path) in scripts {
        let result = script::compile_for_with_linker(&dir, &path, target, linker.as_deref());
        if target.is_none() {
            s.record_script_status(
                &path,
                if result.is_ok() {
                    "built"
                } else {
                    "build_failed"
                },
                result.as_ref().err().cloned(),
            );
        }
        if let Err(error) = result {
            failed += 1;
            s.push_log(LogLine::script_error(
                actor,
                &path,
                format!("{path} didn't compile:\n{error}"),
            ));
            continue;
        }
        if let Some(wasm) = wasm_target
            && let Err(error) = script::compile_for(&dir, &path, Some(wasm))
        {
            s.push_log(LogLine::script_error(
                actor,
                &path,
                format!("{path} didn't compile for the script sandbox:\n{error}"),
            ));
        }
    }
    failed
}

/// Builds every enabled game system, in every scene: Rust to core wasm, a
/// guest language through its own toolchain. Unlike an actor's script there
/// is no native library to fall back on, so a missing wasm target or
/// toolchain is an error that names the fix.
fn build_systems(s: &mut AppState, dir: &Path) -> usize {
    let Some(project) = s.project().cloned() else {
        return 0;
    };
    if let Err(problems) = blockloom_core::systems::validate(&project) {
        let count = problems.len();
        for problem in problems {
            s.push_log(LogLine::error("Systems".to_string(), problem));
        }
        return count;
    }
    let paths = blockloom_core::systems::script_paths(&project);
    if paths.is_empty() {
        return 0;
    }
    // A guest language builds through its own toolchain, and a prebuilt
    // `.wasm` is already built; only Rust needs the wasm target.
    let (guests, paths): (Vec<&str>, Vec<&str>) = paths
        .into_iter()
        .partition(|path| lang::Language::of(path).is_some_and(|l| !l.is_rust()));
    let mut failed = 0;
    for path in guests {
        if lang::Language::of(path).is_some_and(lang::Language::is_prebuilt) {
            continue;
        }
        if let Err(error) = lang::build_guest(dir, path) {
            failed += 1;
            s.push_log(LogLine::error(
                "Systems".to_string(),
                format!("{path} didn't build:\n{error}"),
            ));
        }
    }
    if paths.is_empty() {
        return failed;
    }
    if let Err(error) = script::target_installed(script::WEB_TARGET) {
        s.push_log(LogLine::error(
            "Systems".to_string(),
            format!(
                "Rust game systems build to WebAssembly and this toolchain can't yet: run `rustup target add {}`. {error}",
                script::WEB_TARGET
            ),
        ));
        return failed + paths.len();
    }
    for path in paths {
        if let Err(error) = script::compile_for(dir, path, Some(script::WEB_TARGET)) {
            failed += 1;
            s.push_log(LogLine::error(
                "Systems".to_string(),
                format!("{path} didn't compile for the script sandbox:\n{error}"),
            ));
        }
    }
    failed
}

// ─── Building ──────────────────────────────────────────────────────────────

/// Every platform the Build dialog offers, this machine's first, each with
/// whether it could be built for right now and why not when it couldn't.
pub(crate) fn list_build_targets(state: &SharedState) -> Result<Vec<build::TargetStatus>, String> {
    let s = lock(state)?;
    let project = s.project().cloned();
    if project.as_ref().is_some_and(|p| p.checkpoint.is_some()) {
        return checkpoint::targets();
    }
    let engine_plugins = match s.open.as_ref() {
        Some(open) => !crate::project_runtime::engine_crates(&open.plugins)?.is_empty(),
        None => false,
    };
    drop(s);
    let has_scripts = project.as_ref().is_some_and(|project| {
        project
            .actors
            .iter()
            .any(|actor| actor.components.scripts().next().is_some())
    });
    let fast_source = project
        .as_ref()
        .ok_or_else(|| "No project is open: open or create one on the Dashboard".to_string())
        .and_then(|project| {
            codegen::compile(project)
                .map(|_| ())
                .map_err(|error| error.to_string())
        });
    let mut targets = build::targets(
        has_scripts,
        fast_source,
        &blockloom_protocol::runtime_path(),
    );
    if engine_plugins {
        for status in targets.iter_mut().filter(|status| !status.host) {
            needs_platform_engine(status);
        }
    }
    Ok(targets)
}

/// What a project with engine plugins still needs to build for `status`.
fn needs_platform_engine(status: &mut build::TargetStatus) {
    let Some(platform) = export::published(&status.triple) else {
        return;
    };
    let Err(reason) = crate::project_runtime::platform_engine(&status.triple) else {
        return;
    };
    status.ready = false;
    status.fast_ready = false;
    status.note = reason;
    status.download_mib = platform
        .engine_mib
        .map(|engine| engine + status.download_mib.unwrap_or(0));
}

fn hub() -> blockloom_hub_state::Hub {
    blockloom_hub_state::Hub::new(None, None)
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The other desktops this editor can build games for, and which are here.
pub(crate) fn list_export_platforms() -> Result<serde_json::Value, String> {
    hub().export_platforms(VERSION).map_err(|e| e.to_string())
}

pub(crate) fn add_export_platform(
    triple: Option<String>,
    engine: bool,
    file: Option<PathBuf>,
) -> Result<serde_json::Value, String> {
    match (triple, file) {
        (_, Some(file)) => hub().add_export_platform_file(VERSION, &file),
        (Some(triple), None) => hub().add_export_platform(VERSION, &triple, engine),
        (None, None) => return Err("Pass platform, or file with a platform's ZIP".into()),
    }
    .map_err(|e| e.to_string())
}

/// Writes what says an export platform is for this Blockloom's games on
/// `triple` (default: this desktop), into the folder a release packs.
pub(crate) fn export_manifest(
    folder: &Path,
    triple: Option<String>,
) -> Result<serde_json::Value, String> {
    let host = build::host().map(|host| host.triple.to_string());
    let triple = triple
        .or(host)
        .ok_or("Blockloom has no name for this platform: pass target")?;
    let manifest = export::Manifest::current(&triple, &script::toolchain_version()?)?;
    let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    std::fs::write(folder.join(export::MANIFEST_FILE), text + "\n").map_err(|e| e.to_string())?;
    export::open(folder)?.check_files()?;
    serde_json::to_value(manifest).map_err(|e| e.to_string())
}

pub(crate) fn remove_export_platform(triple: String) -> Result<serde_json::Value, String> {
    hub()
        .remove_export_platform(VERSION, &triple)
        .map_err(|e| e.to_string())
}

enum BuildPlayer {
    Stock,
    Checkpoint(String),
    Ready(PathBuf),
    // Both Android ABIs must use the same plugin set that passed validation.
    Cross(Vec<crate::project_runtime::EngineCrate>),
}

pub(crate) struct BuildRequest {
    project: Project,
    dir: PathBuf,
    target: &'static build::Target,
    engine_player: BuildPlayer,
    params: crate::build_jobs::BuildParams,
}

pub(crate) fn prepare_build_game(
    state: &SharedState,
    params: crate::build_jobs::BuildParams,
) -> Result<BuildRequest, String> {
    let mut s = lock(state)?;
    // The build reads the folder as well as the document.
    let receipt = if s.project().is_some_and(|p| p.checkpoint.is_some()) {
        Some(checkpoint::save_for_play(&mut s)?)
    } else {
        flush_save(&mut s);
        None
    };
    let project = s
        .project()
        .cloned()
        .ok_or_else(|| "No project is open: open or create one on the Dashboard".to_string())?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or_else(|| "This project has no folder to build from".to_string())?;
    let target = match params.target.as_deref() {
        Some(triple) => build::target(triple)
            .ok_or_else(|| format!("Blockloom doesn't know how to build for {triple}"))?,
        None => build::host()
            .ok_or("Blockloom has no name for this platform, so it can't build for it")?,
    };
    build::check_checkpoint_target(&project, target, params.dedicated)?;
    if let Some(receipt) = receipt {
        if params.fast == Some(true)
            || params.hdr == Some(true)
            || params.device.is_some()
            || params.stream_scenes
            || !params.shared_assets.is_empty()
            || params.play_bundle
            || params.play_asset_packs
            || params.play_x64
            || params.seal_workbench
            || params.add_platform
        {
            return Err("Unsupported checkpoint build options: choose the local offline player with default settings".into());
        }
        return Ok(BuildRequest {
            project,
            dir,
            target,
            engine_player: BuildPlayer::Checkpoint(receipt),
            params,
        });
    }
    if params.play_asset_packs && !params.play_bundle {
        return Err("Asset packs require a bundle: enable Google Play App Bundle or turn off playAssetPacks".into());
    }
    if params.play_x64 && !params.play_bundle {
        return Err("Extra ABI requested without a bundle: enable Google Play App Bundle or turn off playX64".into());
    }
    if params.play_bundle {
        android::play::check_project(&project, target.triple)?;
        if params.device.is_some() {
            return Err("An App Bundle cannot be installed directly: build an APK or install the generated splits with bundletool".into());
        }
    }
    if params.stream_scenes && !target.is_web() {
        return Err("Scene streaming needs a web build: choose the Web target".into());
    }
    if !params.stream_scenes && !params.shared_assets.is_empty() {
        return Err("Shared assets need a streamed build: enable streamScenes".into());
    }
    if params.device.is_some() && !target.is_android() {
        return Err("Deploying to a device requires an Android target".to_string());
    }
    let checked_player = if params.dedicated {
        None
    } else {
        adapter_check::validate(&s, target.triple)?
    };
    let engine_player = if params.dedicated {
        build::check_dedicated(&project, target)?;
        if let Some(open) = &s.open
            && !crate::project_runtime::engine_crates(&open.plugins)?.is_empty()
        {
            return Err("Engine plugins require a custom host: use portable plugins for the dedicated server".into());
        }
        let server =
            blockloom_protocol::runtime_path().with_file_name(build::server_binary(target));
        if !server.is_file() {
            return Err("Missing blockloom-server: reinstall Blockloom or build the server beside blockloom-shell".into());
        }
        BuildPlayer::Ready(server)
    } else if build::is_host(target) {
        match checked_player {
            Some(player) => Some(player),
            None => project_runtime_for(&s)?,
        }
        .map_or(BuildPlayer::Stock, BuildPlayer::Ready)
    } else if let Some(open) = s.open.as_ref()
        && let crates = crate::project_runtime::engine_crates(&open.plugins)?
        && !crates.is_empty()
    {
        if !params.add_platform && export::published(target.triple).is_some() {
            crate::project_runtime::platform_engine(target.triple)?;
        }
        require_engine_trust(&crates)?;
        if target.is_android() {
            crate::project_runtime::check_android_sources()?;
        }
        BuildPlayer::Cross(crates)
    } else {
        BuildPlayer::Stock
    };
    auto_save(&mut s);
    Ok(BuildRequest {
        project,
        dir,
        target,
        engine_player,
        params,
    })
}

pub(crate) fn run_build_game(
    state: &SharedState,
    app: &AppHandle,
    request: BuildRequest,
) -> Result<build::Build, String> {
    if request.project.checkpoint.is_some() {
        return checkpoint::build_room(state, app, request);
    }
    let BuildRequest {
        project,
        dir,
        target,
        engine_player,
        params,
    } = request;
    let crate::build_jobs::BuildParams {
        path,
        fast,
        hdr,
        store_pass,
        key_pass,
        remember_passwords,
        add_platform,
        ..
    } = params;
    if add_platform && !build::is_host(target) && export::published(target.triple).is_some() {
        blockloom_core::build_control::step(&format!("Getting {} ready", target.label))?;
        let engine = matches!(engine_player, BuildPlayer::Cross(_));
        add_export_platform(Some(target.triple.into()), engine, None)?;
    }
    blockloom_core::build_control::step("Checking build requirements")?;
    if params.play_bundle {
        android::play::check_tools()?;
    }
    // Reject unsupported Android scripts before compiling the runtime.
    build::check_script_languages(&project, target)?;
    build::check_score_target(&project, target)?;
    let secondary = if params.play_x64 {
        let x64 = build::target(android::EMULATOR_TRIPLE)
            .ok_or("Missing Android x64 target: reinstall Blockloom")?;
        script::target_installed(x64.triple)?;
        if plugins::payloads(&dir, &project, x64)? != plugins::payloads(&dir, &project, target)? {
            return Err("Plugins need different assets on x86_64: build an arm64-only bundle or use portable plugins".into());
        }
        Some(x64)
    } else {
        None
    };
    let resolve_player = |target: &'static build::Target| -> Result<PathBuf, String> {
        let player = if let BuildPlayer::Ready(player) = &engine_player {
            player.clone()
        } else if let BuildPlayer::Cross(crates) = &engine_player {
            if target.is_android() {
                android::resolve_signing(
                    &project.android,
                    store_pass.as_deref(),
                    key_pass.as_deref(),
                )?;
            }
            blockloom_core::build_control::step("Compiling the project runtime")?;
            let env = if target.is_android() {
                android::ndk_cargo_env(&android::load(), target.triple).ok_or_else(|| {
                    format!(
                        "No NDK linker for {}. Run android-install-sdk first.",
                        target.triple
                    )
                })?
            } else {
                Vec::new()
            };
            if export::published(target.triple).is_some() {
                crate::project_runtime::build_for_desktop(&dir, crates, target.triple)?
            } else {
                crate::project_runtime::build_for(
                    &dir,
                    crates,
                    target.triple,
                    &env,
                    project.multiplayer.enabled,
                )?
            }
        } else if target.is_android() {
            // Fail fast on a release row with no password, before the long NDK
            // cross-build below: the build would refuse it anyway.
            android::resolve_signing(&project.android, store_pass.as_deref(), key_pass.as_deref())?;
            // A release editor uses its indexed download or builds with
            // its engine kit. A checkout compiles the matching runtime.
            if android::runtime_so_override(target.triple).is_none()
                && crate::project_runtime::engine_source().is_none()
            {
                if let Some(player) =
                    android::players::resolve(target.triple, project.multiplayer.enabled)?
                {
                    return Ok(player);
                }
                let env = android::ndk_cargo_env(&android::load(), target.triple)
                    .ok_or("Missing Android linker: install the NDK in App settings")?;
                crate::project_runtime::build_for(
                    &dir,
                    &[],
                    target.triple,
                    &env,
                    project.multiplayer.enabled,
                )?
            } else {
                android::runtime_so_for(target.triple, project.multiplayer.enabled)?
            }
        } else {
            build::player_for(target, &blockloom_protocol::runtime_path())
                .ok_or_else(|| build::missing_player(target))?
        };
        Ok(player)
    };
    let player = resolve_player(target)?;
    let play_x64_runtime = secondary.map(resolve_player).transpose()?;
    let fast_source = codegen::compile(&project)
        .map(|_| ())
        .map_err(|error| error.to_string());
    let fast_toolchain = match build::script_target(target) {
        None => script::toolchain_version().map(|_| ()),
        Some(triple) => script::target_installed(triple),
    };
    let fast = match fast {
        Some(false) => false,
        // A browser runs the blocks on the VM; native logic is a library
        // nothing there can open.
        Some(true) if target.is_web() => {
            return Err("A web build runs its blocks on the VM, so it can't compile them".into());
        }
        None if target.is_web() => false,
        Some(true) => {
            fast_source?;
            fast_toolchain?;
            true
        }
        None => fast_source.is_ok() && fast_toolchain.is_ok(),
    };

    // A script that won't compile can't be shipped around: the built game
    // would load an actor whose behaviour silently isn't there. Cross builds
    // compile their own copy, since a script is native code like the player.
    blockloom_core::build_control::step("Compiling actor scripts")?;
    for (index, target) in std::iter::once(target).chain(secondary).enumerate() {
        let script_target = build::script_target(target);
        let linker = script_target
            .filter(|triple| android::is_android(triple))
            .and_then(android::ndk_linker_for);
        let mut first_error = None;
        // Packaging collects scripts from every scene, including inactive ones.
        for actor in project.scenes.iter().flat_map(|scene| &scene.actors) {
            for path in actor.components.scripts() {
                // Prebuilt guests ship as the assets they are.
                if path.to_ascii_lowercase().ends_with(".wasm") {
                    continue;
                }
                blockloom_core::build_control::check()?;
                // A guest language builds through its own toolchain into the one
                // module every desktop runs; only Rust is compiled per target.
                let built = match lang::Language::of(path) {
                    Some(language) if !language.is_rust() && index != 0 => continue,
                    Some(language) if !language.is_rust() => {
                        lang::build_guest(&dir, path).map(|_| ())
                    }
                    _ => script::compile_for_with_linker(
                        &dir,
                        path,
                        script_target,
                        linker.as_deref(),
                    )
                    .map(|_| ()),
                };
                if let Err(error) = built {
                    blockloom_core::build_control::check()?;
                    let message = format!("{path} didn't compile:\n{error}");
                    // A headless export has no run log to open after the shell exits.
                    first_error.get_or_insert_with(|| message.clone());
                    let mut s = lock(state)?;
                    s.push_log(LogLine::script_error(actor.name.clone(), path, message));
                    emit(app, &mut s);
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        // Both Android ABIs share one set of sandbox modules.
        if index == 0 {
            blockloom_core::systems::validate(&project).map_err(|problems| problems.join("\n"))?;
            let systems = blockloom_core::systems::script_paths(&project);
            if !systems.is_empty() {
                blockloom_core::build_control::step("Compiling game systems")?;
            }
            let (guests, systems): (Vec<&str>, Vec<&str>) = systems
                .into_iter()
                .partition(|path| lang::Language::of(path).is_some_and(|l| !l.is_rust()));
            for path in guests {
                blockloom_core::build_control::check()?;
                if lang::Language::of(path).is_some_and(lang::Language::is_prebuilt) {
                    continue;
                }
                lang::build_guest(Path::new(&dir), path).map_err(|error| {
                    format!("System script {path} didn't build, so the game wasn't built:\n{error}")
                })?;
            }
            if !systems.is_empty() {
                script::target_installed(script::WEB_TARGET).map_err(|error| {
                format!(
                    "Rust game systems build to WebAssembly and this toolchain can't yet: run `rustup target add {}`. {error}",
                    script::WEB_TARGET
                )
            })?;
            }
            for path in systems {
                blockloom_core::build_control::check()?;
                script::compile_for(&dir, path, Some(script::WEB_TARGET)).map_err(|error| {
                    format!(
                        "System script {path} didn't compile, so the game wasn't built:\n{error}"
                    )
                })?;
            }
            if target.is_android() {
                android::modules::Modules::plan(&project)?.check_wasm(&dir, |bytes, source| {
                    blockloom_script_host::sandbox::WasmScript::load_bytes(bytes, source)
                        .map(|_| ())
                        .map_err(|e| format!("Android script {source} failed validation ({e}): rebuild it with this editor's guest kit"))
                })?;
            }
        }

        if fast {
            blockloom_core::build_control::step("Compiling blocks to native code")?;
            match build::script_target(target) {
                Some(triple) if target.is_android() => {
                    codegen::compile_for_with_linker(
                        &project,
                        &dir,
                        Some(triple),
                        android::ndk_linker_for(triple).as_deref(),
                    )?;
                }
                other => {
                    codegen::compile_for(&project, &dir, other)?;
                }
            }
        }
    }

    if !params.dedicated {
        dense::bake_all(Path::new(&dir))?;
    }
    physics::preflight(&project, Some(Path::new(&dir)), "the build")?;
    blockloom_core::build_control::step("Refreshing imports")?;
    plugins::refresh_imports(state, app);
    let options = build::BuildOptions {
        checkpoint_receipt: None,
        dedicated: params.dedicated,
        fast,
        stream_scenes: params.stream_scenes.then_some(params.shared_assets),
        sdr_only: target.is_web() || !hdr.unwrap_or(target.hdr_default().0),
        seal_workbench: params.seal_workbench,
        play_bundle: params.play_bundle,
        play_asset_packs: params.play_asset_packs,
        play_x64_runtime,
        store_pass,
        key_pass,
        remember_passwords,
        plugins: plugins::payloads(&dir, &project, target)?,
        extras: {
            let mut extras = plugins::run_build_hooks(state, app, &dir, &project, target)?;
            blockloom_core::build_control::step("Cooking collision")?;
            extras.extend(physics::collision_extras(&project, Path::new(&dir))?);
            extras.extend(
                corridors::build_files(&project, Path::new(&dir))?
                    .into_iter()
                    .map(|to| build::ExtraFile {
                        from: Path::new(&dir).join(&to),
                        to,
                    }),
            );
            extras
        },
    };
    let built = build::build(
        &project,
        &dir,
        target,
        &player,
        Path::new(&path),
        options.clone(),
    )?;
    blockloom_core::build_control::check()?;
    let mut s = lock(state)?;
    // A cached Android build reused the previous APK, so say so instead of
    // claiming a fresh compile.
    let action = if built.cached { "Reusing" } else { "Built" };
    s.push_log(LogLine::say("Blockloom".to_string(), format!(
            "{} {} for {}: {} asset(s), {} script(s), {} shader(s), {} blocks, {}{}{}{}, {} -> {} and {}{}",
            action,
            project.name,
            target.label,
            built.assets,
            built.scripts,
            built.shaders,
            if built.compiled { "native" } else { "VM" },
            if options.sdr_only { "SDR only" } else { "HDR" },
            if built.sky { ", sky baked to BC6H" } else { "" },
            if built.dlss {
                ", DLSS DLLs included"
            } else {
                ""
            },
            if target.is_android() {
                format!(", {}-signed", built.signed)
            } else {
                String::new()
            },
            build::size_text(built.size),
            built.dir.display(),
            built.archive.display(),
            if built.cached {
                " (nothing changed)"
            } else {
                ""
            },
        )));
    // What the build would rather say than refuse, such as a script whose
    // language brings its runtime into a web page.
    for warning in &built.warnings {
        s.push_log(LogLine::with_kind(
            "warning".to_string(),
            "Blockloom".to_string(),
            warning.clone(),
        ));
    }
    emit(app, &mut s);
    Ok(built)
}

#[test]
fn web_export_builds_systems_and_inactive_scene_scripts_without_play() {
    use blockloom_core::{systems, web_build};

    if script::target_installed(script::WEB_TARGET).is_err() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let backend = Backend::start(AppHandle::new(|_| {}));
    let mut project = Project::starter("Demo", Mode::TwoD);
    let dir = project::create_project(&project, root.path()).unwrap();
    let path = script::create(&dir, "assets/scripts/ball.rs", "Ball").unwrap();
    project.actors[0]
        .components
        .insert(ActorComponent::Script { path });
    project.add_scene("Other", None);
    let system = systems::GameSystem::new("waves", "assets/scripts/systems/waves.rs");
    systems::create_file(&dir, &system.path, &system.id).unwrap();
    project.systems.push(system);

    let player = root.path().join(web_build::PLAYER_WASM);
    std::fs::write(&player, b"\0asm-player").unwrap();
    std::fs::write(
        root.path().join(web_build::PLAYER_GLUE),
        "function init() {}\nexport { init as default };",
    )
    .unwrap();
    let request = BuildRequest {
        project,
        dir,
        target: build::target(script::WEB_TARGET).unwrap(),
        engine_player: BuildPlayer::Ready(player),
        params: serde_json::from_value(serde_json::json!({
            "path": root.path().join("out")
        }))
        .unwrap(),
    };
    let built = run_build_game(&backend.state, &backend.app, request).unwrap();
    assert_eq!(built.scripts, 2);
    assert!(built.binary.is_file());
}

// ─── Android ─────────────────────────────────────────────────────────────
// Player-only target, so these need no open project: they report the
// desktop toolchain (SDK/NDK/JDK/Rust targets) the APK build will use.

/// Crash reports waiting to be sent, and whether new ones go without asking.
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct CrashReports {
    pub send: bool,
    pub pending: Vec<blockloom_core::crash::Pending>,
    pub url: String,
}

pub(crate) fn crash_reports() -> CrashReports {
    CrashReports {
        send: blockloom_core::crash::settings().send,
        pending: blockloom_core::crash::pending(),
        url: blockloom_core::crash::DEFAULT_URL.into(),
    }
}

pub(crate) fn set_crash_reports(send: bool) -> Result<CrashReports, String> {
    blockloom_core::crash::set_settings(&blockloom_core::crash::Settings { send })?;
    Ok(crash_reports())
}

/// Sends every waiting report. Stops at the first failure; what's left stays.
pub(crate) fn send_crash_reports() -> Result<CrashReports, String> {
    for report in blockloom_core::crash::pending() {
        blockloom_core::crash::send(std::path::Path::new(&report.path))?;
    }
    Ok(crash_reports())
}

/// Deletes every waiting report unsent.
pub(crate) fn discard_crash_reports() -> Result<CrashReports, String> {
    let paths: Vec<std::path::PathBuf> = blockloom_core::crash::pending()
        .into_iter()
        .map(|p| p.path.into())
        .collect();
    blockloom_core::crash::discard(&paths)?;
    Ok(crash_reports())
}

/// The Android toolchain as it stands: SDK/NDK paths, license stamp, and
/// one probe row per piece `just android-check` checks. Needs no device.
pub(crate) fn android_status() -> Result<android::AndroidStatus, String> {
    Ok(android::status())
}

/// What `adb devices` sees through the installed platform-tools, or why
/// there is no adb to ask.
pub(crate) fn android_device_status() -> Result<Vec<android::Device>, String> {
    android::device_status()
}

/// Downloads the cmdline-tools bootstrap when the SDK row has none, then
/// installs the pinned platform, build-tools, platform-tools and NDK.
/// Licenses stay unaccepted; that is `android_accept_licenses`.
pub(crate) fn android_install_sdk() -> Result<android::InstallReport, String> {
    android::install_sdk()
}

/// Shows the SDK license texts, or accepts them when `accept` is true and
/// records the stamp in the app config.
pub(crate) fn android_accept_licenses(accept: bool) -> Result<android::LicenseReport, String> {
    android::accept_licenses(accept)
}

/// Installs `apk` on `device` (or the only device when unset) and launches
/// it, answering the started component. An emulator counts as a device.
pub(crate) fn android_install(
    apk: String,
    app: String,
    device: Option<String>,
) -> Result<android::ApkInstall, String> {
    android::install_apk(std::path::Path::new(&apk), &app, device.as_deref())
}

/// One-shot diagnostic log after a failed device launch.
pub(crate) fn android_logcat(device: Option<String>) -> Result<android::Logcat, String> {
    android::logcat(device.as_deref(), "blockloom:")
}

/// Add new device lines to the RunLog without clearing the device buffer.
pub(crate) fn android_logcat_tail(
    state: &SharedState,
    app: &AppHandle,
    device: Option<String>,
) -> Result<android::Logcat, String> {
    let dumped = android::logcat_tail(device.as_deref(), "blockloom:")?;
    if !dumped.lines.is_empty() || !dumped.panics.is_empty() {
        let mut s = lock(state)?;
        for line in &dumped.lines {
            s.push_log(LogLine::say("Android".to_string(), line.trim().to_string()));
        }
        for line in &dumped.panics {
            s.push_log(LogLine::error(
                "Android".to_string(),
                line.trim().to_string(),
            ));
        }
        emit(app, &mut s);
    }
    Ok(dumped)
}

/// What the OS keyring keeps for the open project's release key, so the
/// Build dialog can say when typing passwords is optional. Needs no device.
pub(crate) fn android_keyring_status(
    state: &SharedState,
) -> Result<android::KeyringStatus, String> {
    let s = lock(state)?;
    let Some(project) = s.project() else {
        return Err("Open a project first.".to_string());
    };
    Ok(android::keyring_status_for(&project.android))
}

/// Forgets whatever the OS keyring keeps for the open project's release
/// key. Answers whether anything was there. Needs no device.
pub(crate) fn android_forget_passwords(state: &SharedState) -> Result<bool, String> {
    let s = lock(state)?;
    let Some(project) = s.project().cloned() else {
        return Err("Open a project first.".to_string());
    };
    drop(s);
    android::forget_signing(&project.android)
}

/// The emulator rows as they stand: binary, image and every AVD with its
/// run state. Needs no open project and no device.
pub(crate) fn android_emulator_status() -> Result<android::EmulatorStatus, String> {
    Ok(android::emulator_status())
}

/// Makes an AVD on the pinned image, answering its name. Empty names the
/// managed default. Needs no open project and no device.
pub(crate) fn android_create_avd(name: Option<String>, page_16k: bool) -> Result<String, String> {
    android::create_avd_for(name.as_deref(), page_16k)
}

/// Renames a stopped AVD.
pub(crate) fn android_rename_avd(name: String, new_name: String) -> Result<String, String> {
    android::rename_avd(&name, &new_name)
}

/// Deletes a stopped AVD and its saved data.
pub(crate) fn android_delete_avd(name: String) -> Result<String, String> {
    android::delete_avd(&name)
}

/// Boots `avd` (the managed default when unset, created on the spot when no
/// AVDs exist at all) and waits up to `wait_secs` (5 minutes when unset, 0
/// to return right after spawning) for adb to see it booted. Needs no open
/// project. `headless` hides the host window: the editor shows the screen
/// itself through `android_mirror_frame`, like Android Studio's embedded
/// emulator tool window.
pub(crate) fn android_start_emulator(
    avd: Option<String>,
    wait_secs: Option<u64>,
    headless: bool,
) -> Result<android::EmulatorBoot, String> {
    android::start_emulator_with_options(avd.as_deref(), wait_secs, headless)
}

/// Stops the running emulator on `serial` (`adb emu kill`). Empty stops the
/// only running emulator; a physical serial is refused. Needs no project.
pub(crate) fn android_stop_emulator(serial: Option<String>) -> Result<String, String> {
    android::stop_emulator(serial.as_deref())
}

/// Grabs the device's screen as a downscaled PNG data URL for the embedded
/// emulator view. `device` names a serial (empty means the only device);
/// `max_width` caps the frame width (default 360). Needs no open project.
pub(crate) fn android_mirror_frame(
    device: Option<String>,
    max_width: Option<u32>,
) -> Result<android::MirrorFrame, String> {
    android::mirror_frame(device.as_deref(), max_width)
}

/// Taps the device at the fractional point `x, y` (0..1 across the mirror
/// image). What a click on the embedded screen becomes.
pub(crate) fn android_mirror_tap(device: Option<String>, x: f32, y: f32) -> Result<String, String> {
    android::mirror_tap(device.as_deref(), x, y)
}

/// Swipes the device from one fractional point to another over
/// `duration_ms` (default 300). What a drag on the embedded screen becomes.
pub(crate) fn android_mirror_swipe(
    device: Option<String>,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    duration_ms: Option<u64>,
) -> Result<String, String> {
    android::mirror_swipe(device.as_deref(), x1, y1, x2, y2, duration_ms)
}

/// Presses a named key on the device: back, home, recents, enter, delete,
/// tab, power, volume_up, volume_down, volume_mute. The embedded screen's
/// hardware buttons.
pub(crate) fn android_mirror_key(device: Option<String>, code: String) -> Result<String, String> {
    android::mirror_key(device.as_deref(), &code)
}

/// Points the SDK row at `path` (empty clears back to the default) and
/// answers the resolved dir. Needs no open project: the row is app-level.
pub(crate) fn android_set_sdk_path(path: String) -> Result<String, String> {
    Ok(android::set_sdk_path(&path)?.to_string_lossy().into_owned())
}

/// Points the NDK row at `path` (empty clears back to the pinned NDK inside
/// the SDK) and answers the resolved dir.
pub(crate) fn android_set_ndk_path(path: String) -> Result<String, String> {
    Ok(android::set_ndk_path(&path)?.to_string_lossy().into_owned())
}

/// Only supplied rows change. The signing dialog sends just the keystore and alias.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AndroidSettingsEdit {
    application_id: Option<String>,
    version_code: Option<u32>,
    version_name: Option<String>,
    orientation: Option<android::Orientation>,
    keep_screen_on: Option<bool>,
    allow_backup: Option<bool>,
    keystore: Option<String>,
    key_alias: Option<String>,
    headset: Option<bool>,
    room_surfaces: Option<bool>,
}

pub(crate) fn set_android_settings(
    state: &SharedState,
    app: &AppHandle,
    edit: AndroidSettingsEdit,
) -> Result<(), String> {
    let mut s = lock(state)?;
    if s.open.is_none() {
        return Err("Open a project first.".to_string());
    }
    if let Some(id) = &edit.application_id {
        let trimmed = id.trim();
        if !trimmed.is_empty() {
            android::validate_application_id(trimmed)?;
        }
    }
    if let Some(path) = &edit.keystore {
        let trimmed = path.trim();
        if !trimmed.is_empty() && !std::path::Path::new(trimmed).is_file() {
            return Err(format!(
                "{trimmed} isn't a key file. Create one first, or pick the file again."
            ));
        }
    }
    let current = s.project().map(|project| project.android.clone());
    let mut next = current.clone().unwrap_or_default();
    if let Some(id) = edit.application_id {
        next.application_id = id.trim().to_string();
    }
    if let Some(code) = edit.version_code {
        next.version_code = code.max(1);
    }
    if let Some(name) = edit.version_name {
        next.version_name = if name.trim().is_empty() {
            "1.0.0".to_string()
        } else {
            name.trim().to_string()
        };
    }
    if let Some(value) = edit.orientation {
        next.orientation = value;
    }
    if let Some(value) = edit.allow_backup {
        next.allow_backup = value;
    }
    if let Some(value) = edit.keep_screen_on {
        next.keep_screen_on = value;
    }
    if let Some(path) = edit.keystore {
        next.keystore = path.trim().to_string();
    }
    if let Some(alias) = edit.key_alias {
        next.key_alias = alias.trim().to_string();
    }
    if let Some(headset) = edit.headset {
        next.headset = headset;
    }
    if let Some(enabled) = edit.room_surfaces {
        next.room_surfaces = enabled;
    }
    if current.is_some_and(|current| current == next) {
        return Ok(());
    }
    push_undo(&mut s);
    if let Some(project) = s.project_mut() {
        project.android = next;
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// Makes a release key: a new RSA keypair under `alias` in the keystore at
/// `path`, creating the file when it names nothing yet. Answers the aliases
/// the file holds afterwards. Only remember the passwords on request.
pub(crate) fn android_create_keystore(
    state: &SharedState,
    path: String,
    alias: String,
    store_pass: Option<String>,
    key_pass: Option<String>,
    remember_passwords: bool,
) -> Result<Vec<String>, String> {
    if path.trim().is_empty() {
        return Err("Name the key file first.".to_string());
    }
    let destination = std::path::Path::new(path.trim());
    if let Some(project) = lock(state)?
        .project_dir()
        .and_then(|dir| dir.canonicalize().ok())
        && destination
            .ancestors()
            .find_map(|dir| dir.canonicalize().ok())
            .is_some_and(|dir| dir.starts_with(project))
    {
        return Err("A signing key could be shared with the game: choose a private folder outside this project".into());
    }
    let aliases = android::create_keystore(
        destination,
        &alias,
        store_pass.as_deref(),
        key_pass.as_deref(),
    )?;
    if remember_passwords
        && let Err(error) = android::remember_signing(
            &android::AndroidSettings {
                keystore: path.trim().to_string(),
                key_alias: alias.trim().to_string(),
                ..android::AndroidSettings::default()
            },
            store_pass.as_deref(),
            key_pass.as_deref(),
        )
    {
        eprintln!("Key created but passwords could not be saved: {error}");
    }
    Ok(aliases)
}

// ─── Assets ────────────────────────────────────────────────────────────────
//
// A project is a folder, so its assets are files in it and the asset tray is a
// small file manager over that folder. None of this touches the document, so
// none of it checkpoints undo; the tray asks for a fresh listing after every
// change instead of waiting for a state snapshot.

/// What a new file of each kind starts out holding. A script gets the same
/// starter template the Script component makes, so one dragged onto an actor
/// compiles as it is.
fn asset_template(name: &str) -> String {
    match assets::kind_of(name) {
        assets::AssetKind::Script => script::starter("this actor"),
        assets::AssetKind::Lighting => serde_json::to_string_pretty(&Lighting::default()).unwrap(),
        _ => String::new(),
    }
}

fn project_dir(s: &Guard<'_>) -> Result<std::path::PathBuf, String> {
    s.project_dir()
        .map(Path::to_path_buf)
        .ok_or_else(|| "No project is open: open or create one on the Dashboard".to_string())
}

/// What one folder of the project holds.
pub(crate) fn list_assets(
    state: &SharedState,
    path: String,
) -> Result<Vec<assets::AssetEntry>, String> {
    let s = lock(state)?;
    let dir = project_dir(&s)?;
    let mut entries = assets::list(&dir, &path)?;
    let index = ResourceIndex::load(&dir);
    let uses = s
        .project()
        .map(|project| resources::uses(project, &index))
        .unwrap_or_default();
    for entry in &mut entries {
        entry.id = index.id_of(&entry.path).map(str::to_string);
        entry.uses = uses
            .range(entry.path.clone()..)
            .take_while(|(at, _)| {
                at.as_str() == entry.path || at.starts_with(&format!("{}/", entry.path))
            })
            .map(|(_, found)| found.len())
            .sum();
    }
    Ok(entries)
}

/// `find-assets`: every file or folder in the project whose path holds
/// `query`, for the asset tray's search. Capped so a huge folder stays quick.
pub(crate) fn find_assets(
    state: &SharedState,
    query: String,
) -> Result<Vec<assets::AssetEntry>, String> {
    let s = lock(state)?;
    let dir = project_dir(&s)?;
    assets::find(&dir, &query, 500)
}

/// `asset-used-by`: every place the document names a file, or anything
/// under a folder.
pub(crate) fn asset_used_by(
    state: &SharedState,
    path: String,
) -> Result<Vec<resources::Use>, String> {
    let s = lock(state)?;
    let dir = project_dir(&s)?;
    let project = s
        .project()
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let path = assets::normalize(&path).ok_or("That isn't a path in this project")?;
    Ok(resources::uses_of(
        project,
        &ResourceIndex::load(&dir),
        &path,
    ))
}

/// `resource-index`: every indexed file's id, by path.
pub(crate) fn resource_index(state: &SharedState) -> Result<ResourceIndex, String> {
    let s = lock(state)?;
    let dir = project_dir(&s)?;
    reindex(&dir);
    Ok(ResourceIndex::load(&dir))
}

/// Brings `assets.index` in line with the folder. Best-effort: a project
/// on a read-only disk still opens.
pub(crate) fn reindex(dir: &Path) {
    let _alone = blockloom_core::dense::alone();
    if let Err(e) = ResourceIndex::update(dir, |index| index.reconcile(dir)) {
        tracing::warn!("Couldn't update {}: {e}", resources::INDEX_FILE);
    }
}

fn index_moved(dir: &Path, from: &str, to: &str) {
    let alone = blockloom_core::dense::alone();
    if let Err(e) = ResourceIndex::update(dir, |index| {
        index.moved(from, to);
        index.reconcile(dir);
    }) {
        tracing::warn!("Couldn't update {}: {e}", resources::INDEX_FILE);
    }
    drop(alone);
    if let Err(e) = blockloom_core::dense::moved(dir, from, to) {
        tracing::warn!("Couldn't follow {from} to {to}: {e}");
    }
}

pub(crate) fn create_asset_folder(
    state: &SharedState,
    parent: String,
    name: String,
) -> Result<String, String> {
    let s = lock(state)?;
    assets::create_folder(&project_dir(&s)?, &parent, &name)
}

/// Makes an asset - a text file, a script with the starter template, or a
/// scene when the name ends in `.blockscene`. A scene is a normal tray file:
/// its filename is the scene name, and making one loads it.
pub(crate) fn create_asset(
    state: &SharedState,
    app: &AppHandle,
    parent: String,
    name: String,
) -> Result<String, String> {
    let trimmed = name.trim().to_string();
    if project::is_scene_asset(&trimmed) {
        let mut s = lock(state)?;
        let dir = project_dir(&s)?;
        // The tray dedupes like any other file; the scene follows the file.
        let file = if trimmed.to_lowercase().ends_with(".blockscene") {
            trimmed.clone()
        } else {
            format!("{trimmed}.blockscene")
        };
        let made = assets::create_file(&dir, &parent, &file, "")?;
        // `create_file` wrote a placeholder; the save below writes the real
        // scene over it.
        push_undo(&mut s);
        let id = {
            let Some(project) = s.project_mut() else {
                return Err("No project is open: open or create one on the Dashboard".to_string());
            };
            project.add_scene_at(&made, None)?
        };
        s.selected_actor = None;
        auto_save(&mut s);
        sync_runtime(&mut s);
        emit(app, &mut s);
        let _ = id;
        return Ok(made);
    }
    let s = lock(state)?;
    let dir = project_dir(&s)?;
    let template = if assets::kind_of(&name) == assets::AssetKind::Lighting {
        let mut lighting = s
            .project()
            .ok_or("No project is open: open or create one on the Dashboard")?
            .world
            .lighting
            .clone();
        lighting.asset.clear();
        serde_json::to_string_pretty(&lighting).map_err(|e| e.to_string())?
    } else {
        asset_template(&name)
    };
    let made = assets::create_file(&dir, &parent, &name, &template)?;
    reindex(&dir);
    if touches_scripts(&made) {
        sync_ide(&dir);
    }
    Ok(made)
}

/// Copies files from anywhere on the machine into the project folder. A
/// `.blockscene` among them becomes a scene, named for its filename.
pub(crate) fn import_assets(
    state: &SharedState,
    app: &AppHandle,
    parent: String,
    paths: Vec<String>,
) -> Result<Vec<String>, String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let sources: Vec<std::path::PathBuf> =
        paths.into_iter().map(std::path::PathBuf::from).collect();
    let made = assets::import(&dir, &parent, &sources)?;
    reindex(&dir);
    for path in &made {
        // Best-effort: the pipeline learns the file's shape at import so the
        // tray can show it and reimport tracking starts clean.
        if let Ok(report) = pipeline::inspect_asset(&dir, path) {
            let _ = pipeline::note_imported(&dir, path, &report.summary);
        }
    }
    if made.iter().any(|path| touches_scripts(path)) {
        sync_ide(&dir);
    }
    // Scenes register by filename; a file that won't parse becomes a fresh
    // scene under that name rather than failing the whole import.
    let scenes: Vec<String> = made
        .iter()
        .filter(|path| project::is_scene_asset(path))
        .cloned()
        .collect();
    if !scenes.is_empty() {
        push_undo(&mut s);
        for relative in &scenes {
            if let Err(e) = register_scene_file(&mut s, &dir, relative) {
                tracing::warn!("Couldn't register scene {relative}: {e}");
            }
        }
        s.selected_actor = None;
        auto_save(&mut s);
        sync_runtime(&mut s);
        emit(app, &mut s);
    }
    drop(s);
    plugins::auto_import(state, app, &made);
    Ok(made)
}

/// Registers the `.blockscene` file at `relative` as a scene, named for its
/// filename. A file that won't parse starts a fresh scene there instead, so
/// a tray rename onto `.blockscene` never fails the edit.
fn register_scene_file(
    s: &mut AppState,
    dir: &std::path::Path,
    relative: &str,
) -> Result<String, String> {
    checkpoint::require_world(s)?;
    let full = dir.join(relative);
    let mut scene = project::read_scene_file(&full).unwrap_or_else(|_| {
        let stem = project::scene_name_for_path(relative);
        let mode = s
            .project()
            .map(|p| p.world.mode)
            .unwrap_or(blockloom_core::scene::Mode::TwoD);
        blockloom_core::project::Scene::new(if stem.is_empty() { "Scene" } else { &stem }, mode)
    });
    let project = s
        .project_mut()
        .ok_or("No project is open: open or create one on the Dashboard".to_string())?;
    if project.scene(&scene.id).is_some() || scene.id.trim().is_empty() {
        scene.id = uuid::Uuid::new_v4().simple().to_string();
        let mut remap = std::collections::HashMap::new();
        for actor in &mut scene.actors {
            let next = uuid::Uuid::new_v4().simple().to_string();
            remap.insert(actor.id.clone(), next.clone());
            actor.id = next;
        }
        for actor in &mut scene.actors {
            if let Some(parent) = actor.parent()
                && let Some(next) = remap.get(parent).cloned()
            {
                actor.components.set_parent(&next);
            }
        }
    }
    let stem = project::scene_name_for_path(relative);
    scene.name = project.unique_scene_name(if stem.is_empty() { &scene.name } else { &stem });
    scene.path = relative.to_string();
    let id = scene.id.clone();
    project.scenes.push(scene);
    project.active_scene = id.clone();
    Ok(id)
}

pub(crate) fn rename_asset(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    name: String,
) -> Result<String, String> {
    let mut s = lock(state)?;
    let was_scene = s
        .project()
        .is_some_and(|project| project.scene_for_asset(&path).is_some());
    let dir = project_dir(&s)?;
    let moved = assets::rename(&dir, &path, &name)?;
    index_moved(&dir, &path, &moved);
    pipeline::note_moved(&dir, &path, &moved);
    if touches_scripts(&path) || touches_scripts(&moved) {
        sync_ide(&dir);
    }
    if was_scene {
        // The filename is the scene name: a rename renames the scene, and
        // dropping the extension un-scenes the file.
        push_undo(&mut s);
        if project::is_scene_asset(&moved) {
            let stem = project::scene_name_for_path(&moved);
            let id = s
                .project()
                .and_then(|p| p.scene_for_asset(&path))
                .map(|scene| scene.id.clone())
                .ok_or(
                    "That scene isn't in this project: pick one from the scene list".to_string(),
                )?;
            if let Some(scene) = s.project_mut().and_then(|p| p.scene_mut(&id)) {
                scene.path = moved.clone();
            }
            let _renamed = {
                let Some(project) = s.project_mut() else {
                    return Err(
                        "No project is open: open or create one on the Dashboard".to_string()
                    );
                };
                project.rename_scene_to_stem(&id, &stem)?
            };
            // `rename_scene_to_stem` recomputes a name-based path in the old
            // folder; the file already moved, so keep its real path.
            if let Some(scene) = s.project_mut().and_then(|p| p.scene_mut(&id)) {
                scene.path = moved.clone();
            }
        } else {
            let id = s
                .project()
                .and_then(|p| p.scene_for_asset(&path))
                .map(|scene| scene.id.clone());
            if let Some(id) = id {
                let Some(project) = s.project_mut() else {
                    return Err(
                        "No project is open: open or create one on the Dashboard".to_string()
                    );
                };
                if project.scenes.len() <= 1 {
                    return Err("A project needs at least one scene".to_string());
                }
                project.remove_scene(&id)?;
                if s.selected_actor.is_some() {
                    s.selected_actor = None;
                }
            }
        }
        auto_save(&mut s);
        sync_runtime(&mut s);
        emit(app, &mut s);
        return Ok(moved);
    }
    // A plain file renamed onto `.blockscene` becomes a scene.
    if !was_scene && project::is_scene_asset(&moved) && s.project().is_some() {
        push_undo(&mut s);
        let dir = project_dir(&s)?;
        match register_scene_file(&mut s, &dir, &moved) {
            Ok(_) => {
                s.selected_actor = None;
                auto_save(&mut s);
                sync_runtime(&mut s);
                emit(app, &mut s);
            }
            Err(e) => {
                tracing::warn!("Couldn't register scene {moved}: {e}");
            }
        }
        return Ok(moved);
    }
    repoint_assets(&mut s, app, &path, &moved);
    Ok(moved)
}

pub(crate) fn move_asset(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    parent: String,
) -> Result<String, String> {
    let mut s = lock(state)?;
    // Scenes under the moved file or folder follow it, keeping the index in
    // step with the tray.
    let affected: Vec<String> = s
        .project()
        .map(|project| {
            project
                .scenes
                .iter()
                .filter(|scene| {
                    let at = scene.asset_path();
                    at == path || at.starts_with(&format!("{path}/"))
                })
                .map(|scene| scene.id.clone())
                .collect()
        })
        .unwrap_or_default();
    if !affected.is_empty() {
        push_undo(&mut s);
    }
    let dir = project_dir(&s)?;
    let moved = assets::move_to(&dir, &path, &parent)?;
    index_moved(&dir, &path, &moved);
    pipeline::note_moved(&dir, &path, &moved);
    if touches_scripts(&path) || touches_scripts(&moved) {
        sync_ide(&dir);
    }
    if !affected.is_empty() {
        for id in &affected {
            let old = s
                .project()
                .and_then(|p| p.scene(id))
                .map(|scene| scene.asset_path())
                .unwrap_or_default();
            let new = if old == path {
                moved.clone()
            } else {
                moved.clone() + &old[path.len()..]
            };
            if let Some(scene) = s.project_mut().and_then(|p| p.scene_mut(id)) {
                scene.path = new;
            }
        }
        auto_save(&mut s);
        sync_runtime(&mut s);
        emit(app, &mut s);
        return Ok(moved);
    }
    repoint_assets(&mut s, app, &path, &moved);
    Ok(moved)
}

pub(crate) fn delete_asset(
    state: &SharedState,
    app: &AppHandle,
    path: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    // Deleting a scene file deletes its scene; a folder takes the scenes
    // under it. The last scene stays.
    let condemned: Vec<String> = s
        .project()
        .map(|project| {
            project
                .scenes
                .iter()
                .filter(|scene| {
                    let at = scene.asset_path();
                    at == path || at.starts_with(&format!("{path}/"))
                })
                .map(|scene| scene.id.clone())
                .collect()
        })
        .unwrap_or_default();
    if !condemned.is_empty() {
        let remaining = s
            .project()
            .map(|p| p.scenes.len().saturating_sub(condemned.len()))
            .unwrap_or(0);
        if remaining == 0 {
            return Err("A project needs at least one scene".to_string());
        }
        push_undo(&mut s);
        if let Some(project) = s.project_mut() {
            for id in &condemned {
                let _ = project.remove_scene(id);
            }
        }
        s.selected_actor = None;
        let dir = project_dir(&s)?;
        assets::delete(&dir, &path)?;
        reindex(&dir);
        pipeline::note_removed(&dir, &path);
        auto_save(&mut s);
        sync_runtime(&mut s);
        emit(app, &mut s);
        return Ok(());
    }
    let dir = project_dir(&s)?;
    assets::delete(&dir, &path)?;
    reindex(&dir);
    pipeline::note_removed(&dir, &path);
    plugins::forget_import(&dir, &path);
    if touches_scripts(&path) {
        sync_ide(&dir);
    }
    Ok(())
}

/// A file's bytes as a `data:` URL - the only way a web page can show a
/// thumbnail of a file on disk.
pub(crate) fn read_asset(state: &SharedState, path: String) -> Result<String, String> {
    let s = lock(state)?;
    assets::data_url(&project_dir(&s)?, &path)
}

/// The largest file `read-text-asset` and `write-text-asset` handle.
const MAX_TEXT_ASSET: u64 = 4 * 1024 * 1024;

/// A text file under `assets/`, for an editor that changes it in place.
pub(crate) fn read_text_asset(state: &SharedState, path: String) -> Result<String, String> {
    let s = lock(state)?;
    let file = text_asset_path(&project_dir(&s)?, &path)?;
    let meta = std::fs::metadata(&file).map_err(|e| format!("{path}: {e}"))?;
    if meta.len() > MAX_TEXT_ASSET {
        return Err(format!("{path} is over 4 MiB"));
    }
    let bytes = std::fs::read(&file).map_err(|e| format!("{path}: {e}"))?;
    String::from_utf8(bytes).map_err(|_| format!("{path} isn't text"))
}

/// Writes a text file under `assets/` whole, making it and its folders when
/// missing. The world loads again, so what reads the file sees the change.
pub(crate) fn write_text_asset(
    state: &SharedState,
    path: String,
    text: String,
    expected: Option<std::collections::BTreeMap<String, String>>,
) -> Result<String, String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let file = text_asset_path(&dir, &path)?;
    if let Some(expected) = expected {
        check_text_sources(&dir, &path, &expected)?;
    }
    if text.len() as u64 > MAX_TEXT_ASSET {
        return Err(format!("{path} would be over 4 MiB"));
    }
    if file.is_dir() {
        return Err(format!("{path} is a folder"));
    }
    blockloom_core::files::write_atomic(&file, text.as_bytes())?;
    let path = assets::normalize(&path).unwrap_or(path);
    reindex(&dir);
    if touches_scripts(&path) {
        sync_ide(&dir);
    }
    runtime_stale(&mut s);
    sync_runtime(&mut s);
    Ok(path)
}

/// Guard the file and any index which selected it under the same project lock.
fn check_text_sources(
    dir: &Path,
    target: &str,
    expected: &std::collections::BTreeMap<String, String>,
) -> Result<(), String> {
    if !expected.contains_key(target) {
        return Err(format!(
            "Missing original text for {target}: reload the asset before saving"
        ));
    }
    let root = dir
        .canonicalize()
        .map_err(|e| e.to_string())?
        .join("assets");
    for (path, before) in expected {
        let file = text_asset_path(dir, path)?;
        let matches = || -> Option<bool> {
            if !file.canonicalize().ok()?.starts_with(&root)
                || file.symlink_metadata().ok()?.is_symlink()
                || before.len() as u64 > MAX_TEXT_ASSET
                || file.metadata().ok()?.len() != before.len() as u64
            {
                return Some(false);
            }
            Some(std::fs::read(file).ok()? == before.as_bytes())
        };
        if matches() != Some(true) {
            return Err(format!(
                "{path} has changed or is unavailable: reload the asset and reapply your edits"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_stale_asset_or_index_cannot_replace_a_block_definition() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    std::fs::create_dir(dir.join("assets")).unwrap();
    let file = "assets/a.blockdef";
    let index = "assets/a.blockset";
    let original = std::collections::BTreeMap::from([
        (file.to_string(), "old".to_string()),
        (index.to_string(), "one".to_string()),
    ]);
    let check = || check_text_sources(dir, file, &original);
    assert!(check().is_err());
    std::fs::write(dir.join(file), "old").unwrap();
    std::fs::write(dir.join(index), "one").unwrap();
    check().unwrap();
    std::fs::write(dir.join(index), "two").unwrap();
    assert!(check().unwrap_err().contains(index));
    std::fs::write(dir.join(index), "one").unwrap();
    std::fs::write(dir.join(file), "new").unwrap();
    assert!(check().unwrap_err().contains(file));
    assert!(check_text_sources(dir, file, &Default::default()).is_err());
}

/// A path under `assets/` that names a file the document doesn't own.
fn text_asset_path(dir: &Path, path: &str) -> Result<PathBuf, String> {
    let normal = assets::normalize(path).filter(|p| p.starts_with("assets/"));
    let Some(normal) = normal else {
        return Err(format!("\"{path}\" isn't a file under assets/"));
    };
    if normal.ends_with(".blockscene") {
        return Err("A scene is edited through the scene commands".into());
    }
    assets::resolve(dir, &normal).ok_or_else(|| format!("\"{path}\" isn't a path in this project"))
}

/// Opens the native file manager to where this asset lives: a file gets
/// spotlighted inside its parent folder, a folder opens itself.
pub(crate) fn open_asset_location(state: &SharedState, path: String) -> Result<(), String> {
    let s = lock(state)?;
    let target = assets::resolve(&project_dir(&s)?, &path)
        .ok_or_else(|| format!("\"{path}\" isn't a path in this project"))?;
    reveal_in_file_manager(&target)
}

// ─── Asset pipeline ────────────────────────────────────────────────────────

/// One asset through the pipeline: what it is, what import would do, and
/// whether it changed since import.
pub(crate) fn inspect_asset(
    state: &SharedState,
    path: String,
) -> Result<pipeline::PipelineReport, String> {
    let s = lock(state)?;
    pipeline::inspect_asset(&project_dir(&s)?, &path)
}

/// Every importable file with its pipeline report, for the tray's badges.
pub(crate) fn pipeline_status(
    state: &SharedState,
) -> Result<Vec<pipeline::PipelineReport>, String> {
    let s = lock(state)?;
    Ok(pipeline::scan_project(&project_dir(&s)?))
}

/// What an asset imports as: `hdr`, `volume`, `heightmap`, `ies`, `cookie`,
/// `texture`, or `auto` to follow its extension. The asset reads dirty until
/// it is reimported.
pub(crate) fn set_import_role(
    state: &SharedState,
    path: String,
    role: String,
) -> Result<pipeline::PipelineReport, String> {
    let s = lock(state)?;
    pipeline::set_role(
        &project_dir(&s)?,
        &path,
        pipeline::ImportRole::parse(&role)?,
    )
}

/// Bakes a sprite's brightness into a normal map beside it (`art_n.png`)
/// and returns the new path.
pub(crate) fn bake_normal_map(
    state: &SharedState,
    path: String,
    strength: f32,
) -> Result<String, String> {
    let s = lock(state)?;
    let dir = project_dir(&s)?;
    let out = blockloom_core::normalmap::bake_file(&dir, &path, strength)?;
    let _ = pipeline::note_imported(&dir, &out, "baked normal map");
    Ok(out)
}

/// A normal map lit from a point over it (`x`, `y` in 0-1 from the top left,
/// `height` over the sprite), as a PNG data URL.
pub(crate) fn preview_normal_map(
    state: &SharedState,
    path: String,
    x: f32,
    y: f32,
    height: f32,
    size: u32,
) -> Result<String, String> {
    let s = lock(state)?;
    let dir = project_dir(&s)?;
    blockloom_core::normalmap::preview_url(
        &dir,
        &path,
        blockloom_core::normalmap::light_toward(x, y, height),
        size,
    )
}

/// Scales an HDR file by some stops wherever it is decoded; the world picks
/// it up on the reload this sends.
pub(crate) fn set_exposure_bias(
    state: &SharedState,
    path: String,
    ev: f32,
) -> Result<pipeline::PipelineReport, String> {
    let mut s = lock(state)?;
    let report = pipeline::set_exposure_bias(&project_dir(&s)?, &path, ev)?;
    sync_runtime(&mut s);
    Ok(report)
}

/// Re-inspect files and refresh their fingerprints. Empty means everything
/// dirty; naming paths forces those even when clean.
pub(crate) fn reimport_assets(
    state: &SharedState,
    paths: Vec<String>,
) -> Result<Vec<pipeline::PipelineReport>, String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let reports = pipeline::reimport(&dir, &paths)?;
    dense::refresh(&s.dense, &dir);
    if !reports.is_empty() && s.runtime.is_some() {
        // The file changed without a document edit, so no actor patch is due.
        runtime_stale(&mut s);
        sync_runtime(&mut s);
    }
    Ok(reports)
}

/// Lay images into one atlas sheet. Without `output` it is a plan the tray
/// can preview; with one it is baked into `<output>.png` plus the layout as
/// `<output>.json`, both project-relative. A build bakes its own sheet of
/// Image looks either way.
pub(crate) fn pack_atlas(
    state: &SharedState,
    paths: Vec<String>,
    max_size: Option<u32>,
    padding: Option<u32>,
    output: Option<String>,
) -> Result<pipeline::AtlasLayout, String> {
    let s = lock(state)?;
    let dir = project_dir(&s)?;
    if let Some(output) = output.filter(|output| !output.trim().is_empty()) {
        let relative = assets::normalize(&output)
            .ok_or_else(|| format!("\"{output}\" isn't a path in this project"))?;
        let stem = relative
            .strip_suffix(".png")
            .or_else(|| relative.strip_suffix(".json"))
            .unwrap_or(&relative);
        let resolve = |path: String| {
            assets::resolve(&dir, &path)
                .ok_or_else(|| format!("\"{path}\" isn't a path in this project"))
        };
        let image = resolve(format!("{stem}.png"))?;
        let layout = resolve(format!("{stem}.json"))?;
        let atlas =
            pipeline::bake_atlas(&dir, &paths, max_size.unwrap_or(2048), padding.unwrap_or(1))?;
        pipeline::write_atlas(&atlas, &image, &layout)?;
        return Ok(atlas.layout);
    }
    let mut inputs = Vec::new();
    for path in paths {
        let relative = assets::normalize(&path)
            .ok_or_else(|| format!("\"{path}\" isn't a path in this project"))?;
        let full = assets::resolve(&dir, &relative)
            .ok_or_else(|| format!("\"{path}\" isn't a path in this project"))?;
        let bytes = std::fs::read(&full).map_err(|e| format!("{}: {e}", full.display()))?;
        let info = pipeline::inspect_texture(&relative, &bytes)?;
        inputs.push(pipeline::AtlasInput {
            name: relative,
            width: info.width,
            height: info.height,
        });
    }
    pipeline::pack_atlas(&inputs, max_size.unwrap_or(2048), padding.unwrap_or(1))
}

/// Writes an actor's custom effect out as a `.wesl` asset and points the
/// effect at it, so from then on the file draws the surface and editing it
/// changes what Play shows. It exports the effect's own graph, so nothing
/// on screen moves. Answers the file's path. Never overwrites a file: an
/// effect that already reads one needs a fresh `path` to export again.
pub(crate) fn export_shader(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    path: Option<String>,
) -> Result<String, String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let actor = s
        .project()
        .and_then(|p| p.actor(&actor_id))
        .ok_or("That actor isn't in this scene: pick one from the actor list")?;
    let mut material = actor
        .components
        .material()
        .cloned()
        .ok_or("This actor has no Material component")?;
    let effect = material
        .shader
        .as_mut()
        .ok_or("Switch the material's custom effect on first")?;
    let path = match path.filter(|path| !path.trim().is_empty()) {
        Some(path) => assets::normalize(&path)
            .ok_or_else(|| format!("\"{path}\" isn't a path in this project"))?,
        None if !effect.source.is_empty() => {
            return Err(format!(
                "The effect already draws with {}; name a new file to export again",
                effect.source
            ));
        }
        None => {
            let stem = format!("assets/shaders/{}", project::folder_name(&actor.name));
            std::iter::once(format!("{stem}.wesl"))
                .chain((2..).map(|n| format!("{stem} {n}.wesl")))
                .find(|candidate| {
                    assets::resolve(&dir, candidate).is_some_and(|full| !full.exists())
                })
                .expect("an unused name always exists")
        }
    };
    let full = assets::resolve(&dir, &path)
        .ok_or_else(|| format!("\"{path}\" isn't a path in this project"))?;
    if full.exists() {
        return Err(format!("{path} already exists"));
    }
    let wesl = GraphEffect {
        source: String::new(),
        ..effect.clone()
    }
    .starter_graph()
    .to_wesl_asset()?;
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(&full, wesl).map_err(|e| format!("{}: {e}", full.display()))?;
    effect.source = path.clone();
    push_undo(&mut s);
    if let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(&actor_id)) {
        let source = blockloom_core::material_asset::link(actor).cloned();
        actor
            .components
            .insert(ActorComponent::Material { material, source });
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(path)
}

/// Checks the `.wesl` file an actor's effect draws with, the way Play will,
/// and logs the verdict against the actor.
pub(crate) fn check_shader(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let actor = s
        .project()
        .and_then(|p| p.actor(&actor_id))
        .ok_or("That actor isn't in this scene: pick one from the actor list")?;
    let name = actor.name.clone();
    let source = actor
        .components
        .material()
        .and_then(|material| material.shader.as_ref())
        .map(|effect| effect.source.clone())
        .filter(|source| !source.is_empty())
        .ok_or("This actor's effect doesn't read a .wesl file")?;
    let dim3 = s.project().is_some_and(|p| p.world.mode.is_3d());
    let full = assets::resolve(&dir, &source)
        .ok_or_else(|| format!("\"{source}\" isn't a path in this project"))?;
    let verdict = std::fs::read_to_string(&full)
        .map_err(|e| format!("couldn't read {source}: {e}"))
        .and_then(|text| blockloom_core::material::check_surface_wesl(&text, dim3));
    let line = match verdict {
        Ok(()) => LogLine::say(name, format!("{source} compiles")),
        Err(error) => LogLine::error(name, format!("{source} doesn't compile:\n{error}")),
    };
    s.push_log(line);
    emit(app, &mut s);
    Ok(())
}

/// Hand the OS a path: reveal a file inside its parent in the file manager,
/// or open a directory in it. Spawned detached - the file manager is a GUI
/// app that must outlive this process.
fn reveal_in_file_manager(path: &Path) -> Result<(), String> {
    let is_dir = path.is_dir();
    let mut command = std::process::Command::new(if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    });
    if cfg!(target_os = "windows") {
        if is_dir {
            command.arg(path);
        } else {
            // One token: `/select,<path>` is Explorer's contract; the split
            // form opens the parent folder without highlighting anything.
            command.arg(format!("/select,{}", path.display()));
        }
    } else if cfg!(target_os = "macos") {
        if is_dir {
            command.arg(path);
        } else {
            // -R selects the item instead of launching whatever claims it.
            command.arg("-R").arg(path);
        }
    } else {
        // No portable "select this file" on Linux - open its parent folder.
        command.arg(path.parent().unwrap_or(path));
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Couldn't open the file manager: {e}"))
}

/// Follows a renamed or moved asset through the document, so an actor whose
/// image or script just moved still points at it. Nothing to do in the usual
/// case, and then nothing is saved or published either.
fn repoint_assets(s: &mut AppState, app: &AppHandle, from: &str, to: &str) {
    if from == to {
        return;
    }
    let changed = s
        .project_mut()
        .is_some_and(|project| project.repoint_asset(from, to));
    if !changed {
        return;
    }
    auto_save(s);
    sync_runtime(s);
    emit(app, s);
}

// ─── Scripts ───────────────────────────────────────────────────────────────

/// Gives an actor its first script: makes the file from `language`'s starter
/// template (Rust by default) if it isn't there, and attaches the component
/// that names it. An actor that already names one keeps it, whatever language
/// it is in; [`add_script`] attaches another.
pub(crate) fn create_script(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    language: Option<String>,
) -> Result<String, String> {
    let language = script_language(language)?;
    let mut s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    push_undo(&mut s);
    let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(&actor_id)) else {
        return Err("That actor isn't in this scene: pick one from the actor list".to_string());
    };
    // An actor that already names a script keeps it, so this is also the
    // "make the file I deleted" button.
    let path = match actor.components.script() {
        Some(path) => path.to_string(),
        None => script::unused_path_in(&dir, &actor.name, language),
    };
    let name = actor.name.clone();
    script::create(&dir, &path, &name)?;
    actor
        .components
        .insert(ActorComponent::Script { path: path.clone() });
    auto_save(&mut s);
    sync_ide(&dir);
    sync_runtime(&mut s);
    note_runtime(&mut s, &path);
    emit(app, &mut s);
    Ok(path)
}

/// Says, when a script starts in a language that brings its whole runtime
/// along, that a web build of the game will be megabytes bigger for it. The
/// build says how much once it knows.
fn note_runtime(s: &mut AppState, path: &str) {
    let Some(language) = lang::Language::of(path).filter(|l| l.carries_runtime()) else {
        return;
    };
    s.push_log(LogLine::with_kind(
        "warning".to_string(),
        "Blockloom".to_string(),
        format!(
            "{path} is {}, which brings its whole runtime along: it runs everywhere but Android, and adds megabytes to a web build. A Rust, C, C#, Go or Kotlin script stays small",
            language.name()
        ),
    ));
}

/// A `language` argument: its name or its extension, Rust when empty.
fn script_language(language: Option<String>) -> Result<lang::Language, String> {
    match language.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
        None => Ok(lang::Language::Rust),
        Some(name) => lang::Language::named(name).ok_or_else(|| {
            format!(
                "\"{name}\" isn't a script language. Blockloom builds: {}",
                lang::Language::every()
                    .iter()
                    .map(|l| l.name())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }),
    }
}

/// Attaches another script to an actor that already runs one. Scripts run in
/// component order: `start`, then `event`, then `tick`, top to bottom. A new
/// file is in `language` (Rust by default); a named `path` carries its own.
pub(crate) fn add_script(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    path: Option<String>,
    language: Option<String>,
) -> Result<String, String> {
    let language = script_language(language)?;
    let mut s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let path = path.filter(|p| !p.trim().is_empty());
    // Resolve the wanted path before borrowing the actor mutably.
    let wanted = match path {
        Some(path) => {
            if !script::is_script_entry(&path) {
                if script::is_shared_path(&path) {
                    return Err(format!(
                        "\"{path}\" is shared library code, not a runnable script"
                    ));
                }
                return Err(format!("\"{path}\" isn't a script path"));
            }
            path
        }
        None => {
            // Pick a fresh file name that no script on any actor uses yet.
            let taken: std::collections::HashSet<String> = s
                .project()
                .into_iter()
                .flat_map(|p| p.actors.iter())
                .flat_map(|a| a.components.scripts())
                .map(str::to_string)
                .collect();
            let mut candidate = script::unused_path_in(
                &dir,
                &s.project()
                    .and_then(|p| p.actor(&actor_id))
                    .map(|a| a.name.clone())
                    .unwrap_or_else(|| "script".to_string()),
                language,
            );
            let extension = language.extension();
            let stem = candidate
                .trim_end_matches(extension)
                .trim_end_matches('.')
                .to_string();
            let mut n = 2;
            while taken.contains(&candidate) || script::source_path(&dir, &candidate).exists() {
                candidate = format!("{stem}_{n}.{extension}");
                n += 1;
            }
            candidate
        }
    };
    push_undo(&mut s);
    let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(&actor_id)) else {
        return Err("That actor isn't in this scene: pick one from the actor list".to_string());
    };
    if actor.components.scripts().any(|other| other == wanted) {
        return Err(format!("This actor already runs {wanted}"));
    }
    let name = actor.name.clone();
    script::create(&dir, &wanted, &name)?;
    actor.components.insert(ActorComponent::Script {
        path: wanted.clone(),
    });
    auto_save(&mut s);
    sync_ide(&dir);
    sync_runtime(&mut s);
    note_runtime(&mut s, &wanted);
    emit(app, &mut s);
    Ok(wanted)
}

/// Detaches one script from an actor. The file stays on disk.
pub(crate) fn remove_script(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    path: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(&actor_id)) else {
        return Err("That actor isn't in this scene: pick one from the actor list".to_string());
    };
    if !actor.components.remove_script(&path) {
        return Err(format!("This actor doesn't run {path}"));
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// Moves one of an actor's scripts to `index` among its scripts.
pub(crate) fn move_script(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    path: String,
    index: usize,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(&actor_id)) else {
        return Err("That actor isn't in this scene: pick one from the actor list".to_string());
    };
    if !actor.components.move_script(&path, index) {
        return Err(format!("This actor doesn't run {path}"));
    }
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// Which script of an actor's an `actorId`-only call means: `path` when the
/// caller names one it runs, else its first. Keeps old callers working after
/// multiples landed.
fn resolve_actor_script(
    actor: &blockloom_core::project::Actor,
    path: Option<String>,
) -> Result<String, String> {
    if let Some(wanted) = path.filter(|p| !p.trim().is_empty()) {
        if actor.components.scripts().any(|other| other == wanted) {
            return Ok(wanted);
        }
        return Err(format!("This actor doesn't run {wanted}"));
    }
    actor
        .components
        .script()
        .map(str::to_string)
        .ok_or_else(|| "This actor has no script".to_string())
}

/// Builds one of an actor's scripts without playing, so the editor can show
/// what its toolchain (rustc, or the guest language's) thinks of it. The message is the success line or the errors.
/// `path` names which script; empty means its first.
pub(crate) fn check_script(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    path: Option<String>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let Some(actor) = s.project().and_then(|p| p.actor(&actor_id)) else {
        return Err("That actor isn't in this scene: pick one from the actor list".to_string());
    };
    let name = actor.name.clone();
    let path = resolve_actor_script(actor, path)?;
    sync_ide(&dir);
    // Each language is checked by building it the way Play will.
    let result = match lang::Language::of(&path) {
        Some(language) if language.is_prebuilt() => Ok(script::source_path(&dir, &path)),
        Some(language) if !language.is_rust() => lang::build_guest(&dir, &path),
        _ => script::compile(&dir, &path),
    };
    s.record_script_status(
        &path,
        if result.is_ok() {
            "built"
        } else {
            "build_failed"
        },
        result.as_ref().err().cloned(),
    );
    let line = match result {
        Ok(_) => LogLine::say(name, format!("{path} compiled")),
        Err(error) => {
            LogLine::script_error(name, &path, format!("{path} didn't compile:\n{error}"))
        }
    };
    s.push_log(line);
    emit(app, &mut s);
    Ok(())
}

/// The script's source, for the editor to show. Missing is empty, not an
/// error: a project can name a file somebody deleted. `path` names which
/// script; empty means its first.
pub(crate) fn read_script(
    state: &SharedState,
    actor_id: String,
    path: Option<String>,
) -> Result<String, String> {
    let s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let Some(actor) = s.project().and_then(|p| p.actor(&actor_id)) else {
        return Ok(String::new());
    };
    let Ok(path) = resolve_actor_script(actor, path) else {
        return Ok(String::new());
    };
    Ok(std::fs::read_to_string(script::source_path(&dir, &path)).unwrap_or_default())
}

/// Writes a script's source back. The file is the document here - it isn't
/// part of the project JSON - so this doesn't touch undo.
pub(crate) fn write_script(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    source: String,
    path: Option<String>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let path = s
        .project()
        .and_then(|p| p.actor(&actor_id))
        .map(|actor| resolve_actor_script(actor, path))
        .ok_or("That actor isn't in this scene: pick one from the actor list")??;
    if !script::is_valid_path(&path) {
        return Err(format!("\"{path}\" isn't a script path"));
    }
    let file = script::source_path(&dir, &path);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(&file, source).map_err(|e| format!("{}: {e}", file.display()))?;
    if let Some(open) = &mut s.open {
        open.script_statuses.remove(&path);
    }
    sync_ide(&dir);
    emit(app, &mut s);
    Ok(())
}

/// Whether this machine can compile scripts, and what it would use. Missing is
/// a status, not an error: blocks still run, only scripts need a toolchain.
pub(crate) fn script_toolchain(
    state: &SharedState,
) -> Result<script::ide::ToolchainStatus, String> {
    drop(lock(state)?);
    Ok(script::ide::toolchain_status())
}

/// One of an actor's scripts errors pinned to their lines, for the editor to
/// show inline. `cargo check` over the analysis project when Cargo is here,
/// else one `rustc` run. Empty means it compiled, or there is nothing to
/// compile with - the run log says which.
pub(crate) fn script_diagnostics(
    state: &SharedState,
    actor_id: String,
    path: Option<String>,
) -> Result<Vec<script::ide::ScriptDiagnostic>, String> {
    let s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let path = s
        .project()
        .and_then(|p| p.actor(&actor_id))
        .map(|actor| resolve_actor_script(actor, path))
        .ok_or("That actor isn't in this scene: pick one from the actor list")??;
    drop(s);
    sync_ide(&dir);
    if script::guest_ide::is_guest(&path) {
        return Ok(script::guest_ide::diagnostics_for(&dir, &path));
    }
    Ok(script::ide::diagnostics_for(&dir, &path))
}

/// Runs the script's language formatter (rustfmt, gofmt, clang-format, ruff)
/// over one of an actor's scripts and writes the formatted source back.
/// Answers the formatted text, so the editor shows what it did. `path` names which script; empty means its first.
pub(crate) fn format_script(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    path: Option<String>,
) -> Result<String, String> {
    let mut s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let path = s
        .project()
        .and_then(|p| p.actor(&actor_id))
        .map(|actor| resolve_actor_script(actor, path))
        .ok_or("That actor isn't in this scene: pick one from the actor list")??;
    let file = script::source_path(&dir, &path);
    let source = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let language = lang::Language::of(&path).unwrap_or(lang::Language::Rust);
    let formatted = script::guest_ide::format_source(language, &source)?;
    if formatted != source {
        std::fs::write(&file, &formatted).map_err(|e| format!("{}: {e}", file.display()))?;
        if let Some(open) = &mut s.open {
            open.script_statuses.remove(&path);
        }
    }
    sync_ide(&dir);
    emit(app, &mut s);
    Ok(formatted)
}

/// The opt-in lint pass: `cargo clippy` over the analysis project, filtered
/// to one script like `check` is. Empty means clean, or nothing to lint with.
/// `path` names which script; empty means its first.
pub(crate) fn clippy_script(
    state: &SharedState,
    actor_id: String,
    path: Option<String>,
) -> Result<Vec<script::ide::ScriptDiagnostic>, String> {
    let s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let path = s
        .project()
        .and_then(|p| p.actor(&actor_id))
        .map(|actor| resolve_actor_script(actor, path))
        .ok_or("That actor isn't in this scene: pick one from the actor list")??;
    drop(s);
    if let Some(language) = lang::Language::of(&path).filter(|l| !l.is_rust()) {
        return Err(format!(
            "Lint runs clippy, which reads Rust only: press Check to build this {} script",
            language.name()
        ));
    }
    sync_ide(&dir);
    Ok(script::ide::clippy_for(&dir, &path))
}

/// Completion rows for the script editor: API methods plus this project's
/// symbols, filtered by `prefix`. The editor shows them on Ctrl+Space.
pub(crate) fn script_completions(
    state: &SharedState,
    prefix: String,
) -> Result<Vec<script::complete::Completion>, String> {
    let s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    drop(s);
    Ok(script::complete::completions_for(&dir, &prefix))
}

/// One or two lines about a script name: an API method's doc and signature,
/// a project symbol's original name, or a keyword note. `None` reads as null:
/// the editor then shows nothing rather than a wrong doc.
pub(crate) fn script_hover(state: &SharedState, symbol: String) -> Result<Option<String>, String> {
    let s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    drop(s);
    Ok(script::complete::hover_for(&dir, &symbol))
}

/// Regenerates the analysis project rust-analyzer opens and answers what it
/// holds. The editor calls this implicitly on every scripted edit; this is
/// the explicit spelling for agents and for the "Open in editor" button.
pub(crate) fn sync_script_ide(state: &SharedState) -> Result<script::ide::SyncReport, String> {
    let s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    drop(s);
    let report = script::ide::sync_ide_project(&dir)?;
    Ok(report)
}

/// Points the user's own editor at the project: syncs the analysis project,
/// then tries VS Code / Zed / the file manager, in that order. Returns the
/// folder and what opened it.
pub(crate) fn open_script_ide(state: &SharedState) -> Result<serde_json::Value, String> {
    let s = lock(state)?;
    let dir = s
        .project_dir()
        .map(Path::to_path_buf)
        .ok_or("No project is open: open or create one on the Dashboard")?;
    drop(s);
    sync_ide(&dir);
    let path = dir.to_string_lossy().into_owned();
    for (binary, editor) in [("code", "VS Code"), ("zed", "Zed")] {
        if std::process::Command::new(binary).arg(&dir).spawn().is_ok() {
            return Ok(serde_json::json!({"path": path, "openedWith": editor}));
        }
    }
    reveal_in_file_manager(&dir)?;
    Ok(serde_json::json!({"path": path, "openedWith": "file manager"}))
}

/// Pushes the edited project to an idle runtime, so a scene edit shows in the
/// game window straight away. While a run is going the edit waits for the next
/// Play - reloading mid-run would throw the world away under the user.
fn sync_runtime(s: &mut AppState) {
    // The world keeps an open design session through a reload and lays it out again.
    s.interface_layout = None;
    if s.project().is_none_or(|p| p.checkpoint.is_some()) || s.running {
        return;
    }
    commit(s);
    // Only what changed since the world's last copy, where that is a plain
    // edit; everything otherwise, which also rebuilds an unchanged world.
    let owed = s.open.as_mut().and_then(|open| open.tracker.take_runtime());
    let message = match owed {
        Some(change) if !change.is_empty() && change.header.is_none() && change.whole.is_none() => {
            blockloom_protocol::EditorMessage::Patch {
                change: Box::new(change),
            }
        }
        _ => blockloom_protocol::EditorMessage::Load {
            project: Box::new(s.project().cloned().expect("checked above")),
            dir: s
                .project_dir()
                .map(|dir| dir.to_string_lossy().into_owned()),
        },
    };
    let loadout = plugins::loadout(s);
    if let Some(runtime) = s.runtime.as_mut()
        && !(runtime.send(&message)
            && runtime.send(&blockloom_protocol::EditorMessage::Plugins { loadout }))
    {
        s.runtime = None;
    }
    send_selection(s);
}

/// The world's copy of the document can't be patched any more: the next sync
/// sends it whole.
fn runtime_stale(s: &mut AppState) {
    if let Some(open) = &mut s.open {
        open.tracker.runtime_stale();
    }
}

/// Puts the world back to the document, after it showed something the
/// document didn't take.
pub(crate) fn resync_runtime(s: &mut AppState) {
    runtime_stale(s);
    sync_runtime(s);
}

/// What the scene view should outline: an actor, or a screen.
fn selection(s: &AppState) -> Option<String> {
    s.actor_id()
        .or_else(|| s.screen_selected().map(screens::selection))
}

/// Tells the world what the scene view should outline.
fn send_selection(s: &mut AppState) {
    let actor = selection(s);
    if let Some(runtime) = s.runtime.as_mut()
        && !runtime.send(&blockloom_protocol::EditorMessage::Select { actor })
    {
        s.runtime = None;
    }
}

/// What a fresh world needs beyond the project: how the scene view edits and
/// what is selected. `false` means the link is already gone.
fn greet(s: &mut AppState) -> bool {
    runtime_stale(s);
    let view = blockloom_protocol::EditorMessage::SceneView(s.scene_view.clone());
    let select = blockloom_protocol::EditorMessage::Select {
        actor: selection(s),
    };
    let sent = match s.runtime.as_mut() {
        Some(runtime) => runtime.send(&view) && runtime.send(&select),
        None => return true,
    };
    sent && cutscenes::send_view(s)
}

// ─── Canvas: instructions ──────────────────────────────────────────────────

/// Runs a canvas command whose arguments name a reporter branch, on a copy
/// of the open canvas kept only if the whole edit went through.
pub(crate) fn reporter_branch_edit(
    state: &SharedState,
    app: &AppHandle,
    command: &str,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let mut s = lock(state)?;
    let mut graph = graph_mut(&mut s)
        .ok_or("No actor is open: pick one in the actor list")?
        .clone();
    let result = blockloom_core::branches::edit(&mut graph, command, args)?;
    push_undo(&mut s);
    if let Some(open) = graph_mut(&mut s) {
        *open = graph;
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(result)
}

pub(crate) fn add_instruction(
    state: &SharedState,
    app: &AppHandle,
    strand_id: String,
    path: InstrPath,
    instruction: Instruction,
    target_y: Option<i32>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let result = match graph_mut(&mut s) {
        Some(graph) => graph
            .insert_instruction(&strand_id, &path, instruction)
            .map(|_| hold_top(graph, &strand_id, &path, target_y)),
        None => Ok(()),
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

pub(crate) fn edit_instruction(
    state: &SharedState,
    app: &AppHandle,
    strand_id: String,
    path: InstrPath,
    instruction: Instruction,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo_for(
        &mut s,
        Some(EditSession::Instruction {
            strand_id: strand_id.clone(),
            index: path.clone(),
        }),
    );
    if let Some(graph) = graph_mut(&mut s) {
        graph.replace_instruction(&strand_id, &path, instruction);
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// Removes `count` blocks from `path` down (a tail dropped on the trash) as
/// one step. A path that addresses nothing is quietly ignored.
pub(crate) fn remove_instruction(
    state: &SharedState,
    app: &AppHandle,
    strand_id: String,
    path: InstrPath,
    count: usize,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let _ = run_edit(
        &mut s,
        EditCommand::RemoveInstructions {
            strand_id,
            path,
            count,
        },
    );
    emit(app, &mut s);
    Ok(())
}

/// Deletes one block, splitting whatever was below it into its own strand at
/// `(x, y)` - returns that strand's id, if one was made.
pub(crate) fn delete_instruction(
    state: &SharedState,
    app: &AppHandle,
    strand_id: String,
    path: InstrPath,
    x: i32,
    y: i32,
) -> Result<Option<String>, String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let result = match graph_mut(&mut s) {
        Some(graph) => graph.delete_instruction(&strand_id, &path, x, y),
        None => Ok(None),
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

/// `count` blocks from `path` (the rest of that list when absent), with
/// their bodies and the notes pinned to them, for the editor's copy buffer.
pub(crate) fn copy_instructions(
    state: &SharedState,
    strand_id: String,
    path: InstrPath,
    count: Option<usize>,
) -> Result<Fragment, String> {
    let s = lock(state)?;
    let id = s
        .actor_id()
        .ok_or("No actor is open: pick one in the actor list")?;
    let actor = s
        .project()
        .and_then(|project| project.actor(&id))
        .ok_or("No actor is open: pick one in the actor list")?;
    Ok(actor.graph.copy_fragment(&strand_id, &path, count)?)
}

/// Drops a copied fragment at `(x, y)` as a new strand, with fresh ids, as
/// one step. Returns that strand's id.
pub(crate) fn paste_fragment(
    state: &SharedState,
    app: &AppHandle,
    x: i32,
    y: i32,
    fragment: Fragment,
) -> Result<String, String> {
    let mut s = lock(state)?;
    let outcome = run_edit(&mut s, EditCommand::PasteFragment { fragment, x, y });
    emit(app, &mut s);
    outcome?
        .created
        .into_iter()
        .find_map(|created| match created {
            Created::Strand(id) => Some(id),
            _ => None,
        })
        .ok_or_else(|| "Nothing was pasted".to_string())
}

/// [`paste_fragment`] for bare instructions, without notes.
pub(crate) fn paste_instructions(
    state: &SharedState,
    app: &AppHandle,
    x: i32,
    y: i32,
    instructions: Vec<Instruction>,
) -> Result<String, String> {
    paste_fragment(state, app, x, y, Fragment::new(instructions))
}

/// Copies the block at `path` (bodies and notes included) in right after
/// it, as one step.
pub(crate) fn duplicate_instruction(
    state: &SharedState,
    app: &AppHandle,
    strand_id: String,
    path: InstrPath,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let outcome = run_edit(
        &mut s,
        EditCommand::DuplicateInstruction { strand_id, path },
    );
    emit(app, &mut s);
    outcome.map(|_| ()).map_err(String::from)
}

// ─── Canvas: strands ───────────────────────────────────────────────────────

pub(crate) fn add_strand(
    state: &SharedState,
    app: &AppHandle,
    x: Option<i32>,
    y: Option<i32>,
    instruction: Option<Instruction>,
) -> Result<String, String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let id = match graph_mut(&mut s) {
        Some(graph) => {
            let (default_x, default_y) = graph.next_strand_position();
            let instructions = instruction.map(|i| vec![i]).unwrap_or_default();
            graph.add_strand(x.unwrap_or(default_x), y.unwrap_or(default_y), instructions)
        }
        None => return Err("No actor is open: pick one in the actor list".to_string()),
    };
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(id)
}

pub(crate) fn remove_strand(
    state: &SharedState,
    app: &AppHandle,
    strand_id: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    if let Some(graph) = graph_mut(&mut s) {
        graph.remove_strand(&strand_id);
    }
    blockstitch_core::editor::drop_strand_buffers(&mut s.invalid_field_buffers, &strand_id);
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn move_strand(
    state: &SharedState,
    app: &AppHandle,
    strand_id: String,
    x: i32,
    y: i32,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    if let Some(graph) = graph_mut(&mut s) {
        graph.move_strand(&strand_id, x, y);
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn split_strand(
    state: &SharedState,
    app: &AppHandle,
    strand_id: String,
    path: InstrPath,
    x: i32,
    y: i32,
) -> Result<String, String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let result = match graph_mut(&mut s) {
        Some(graph) => graph.split_strand(&strand_id, &path, x, y),
        None => Err("No actor is open: pick one in the actor list".to_string()),
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

/// Keeps a strand's top where a block prepended to it was dropped, so the
/// stack grows upwards instead of pushing what was there down.
fn hold_top(graph: &mut ActorGraph, strand_id: &str, path: &InstrPath, target_y: Option<i32>) {
    if let Some(y) = target_y
        && path.len() == 1
        && path[0].index == 0
        && let Some(strand) = graph.strand_mut(strand_id)
    {
        strand.y = y;
    }
}

pub(crate) fn merge_strand(
    state: &SharedState,
    app: &AppHandle,
    dragged_id: String,
    target_id: String,
    path: InstrPath,
    target_y: Option<i32>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let result = match graph_mut(&mut s) {
        Some(graph) => graph
            .merge_strand(&dragged_id, &target_id, &path)
            .map(|_| hold_top(graph, &target_id, &path, target_y)),
        None => Ok(()),
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

/// Moves the tail at and after `path` in `strand_id` into `target_id` at
/// `target_path` in one step - the canvas's attach-on-drop for part of a
/// stack, with no split-then-merge round trip.
pub(crate) fn merge_tail(
    state: &SharedState,
    app: &AppHandle,
    strand_id: String,
    path: InstrPath,
    target_id: String,
    target_path: InstrPath,
    target_y: Option<i32>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let result = match graph_mut(&mut s) {
        Some(graph) => graph
            .merge_tail(&strand_id, &path, &target_id, &target_path)
            .map(|_| hold_top(graph, &target_id, &target_path, target_y)),
        None => Ok(()),
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

// ─── Canvas: values ────────────────────────────────────────────────────────

pub(crate) fn edit_value_field(
    state: &SharedState,
    app: &AppHandle,
    location: ValueLocation,
    text: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    // Keystrokes into one field coalesce into one undo step; a half-written
    // number is kept as raw text without touching the project.
    let _ = run_edit(&mut s, EditCommand::EditFieldText { location, text });
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn set_value_kind(
    state: &SharedState,
    app: &AppHandle,
    location: ValueLocation,
    kind: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let env = env(&s);
    let result = match graph_mut(&mut s) {
        Some(graph) => graph.set_value_kind(&location, &kind, &env),
        None => Ok(()),
    };
    prune_value_buffers(&mut s.invalid_field_buffers, &location);
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

pub(crate) fn take_value(
    state: &SharedState,
    app: &AppHandle,
    location: ValueLocation,
) -> Result<Value, String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let taken = graph_mut(&mut s).and_then(|graph| graph.take_value(&location));
    prune_value_buffers(&mut s.invalid_field_buffers, &location);
    auto_save(&mut s);
    emit(app, &mut s);
    taken.ok_or_else(|| "Nothing to take at that location".to_string())
}

pub(crate) fn put_value(
    state: &SharedState,
    app: &AppHandle,
    location: ValueLocation,
    value: Value,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    if let Some(graph) = graph_mut(&mut s) {
        graph.put_value(&location, value);
    }
    prune_value_buffers(&mut s.invalid_field_buffers, &location);
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// Moves a value block in one step: into the slot `to`, or parked on open
/// canvas at `(x, y)` when `to` is none.
pub(crate) fn move_value(
    state: &SharedState,
    app: &AppHandle,
    from: ValueLocation,
    to: Option<ValueLocation>,
    x: i32,
    y: i32,
    origin_block_id: Option<String>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let to = match to {
        Some(to) => ValueDestination::Slot(to),
        None => ValueDestination::Canvas {
            x,
            y,
            origin_block_id,
        },
    };
    let result = run_edit(&mut s, EditCommand::MoveValue { from, to });
    emit(app, &mut s);
    result.map(|_| ()).map_err(String::from)
}

/// What a value block would report right now, for the canvas's hover preview.
/// Anything that can't be worked out without a running world (a parameter, a
/// reporter block, "my x position") previews as empty rather than an error.
pub(crate) fn preview_value(state: &SharedState, value: Value) -> Result<String, String> {
    let s = lock(state)?;
    let env = env(&s);
    let lists = lists_env(&s);
    let dicts = dicts_env(&s);
    let resolved = value.resolve_vars(&env);
    let resolved = resolve_list_reporters(&resolved, &lists).unwrap_or(resolved);
    let resolved = resolve_dict_reporters(&resolved, &dicts).unwrap_or(resolved);
    Ok(resolved
        .eval()
        .map(|evaluated| evaluated.as_text())
        .unwrap_or_default())
}

pub(crate) fn create_floating_value(
    state: &SharedState,
    app: &AppHandle,
    x: i32,
    y: i32,
    value: Value,
    origin_block_id: Option<String>,
) -> Result<String, String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let id = match graph_mut(&mut s) {
        Some(graph) => graph.add_floating_value(x, y, value, origin_block_id),
        None => return Err("No actor is open: pick one in the actor list".to_string()),
    };
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(id)
}

pub(crate) fn move_floating_value(
    state: &SharedState,
    app: &AppHandle,
    floating_id: String,
    x: i32,
    y: i32,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    if let Some(graph) = graph_mut(&mut s) {
        graph.move_floating_value(&floating_id, x, y);
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn remove_floating_value(
    state: &SharedState,
    app: &AppHandle,
    floating_id: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    if let Some(graph) = graph_mut(&mut s) {
        graph.remove_floating_value(&floating_id);
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

// ─── Canvas: comments ──────────────────────────────────────────────────────

pub(crate) fn create_comment(
    state: &SharedState,
    app: &AppHandle,
    x: i32,
    y: i32,
    text: String,
    attached_to: Option<String>,
) -> Result<String, String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let id = match graph_mut(&mut s) {
        Some(graph) => graph.add_comment(x, y, text, attached_to),
        None => return Err("No actor is open: pick one in the actor list".to_string()),
    };
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(id)
}

pub(crate) fn move_comment(
    state: &SharedState,
    app: &AppHandle,
    comment_id: String,
    x: i32,
    y: i32,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    if let Some(graph) = graph_mut(&mut s) {
        graph.move_comment(&comment_id, x, y);
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn edit_comment_text(
    state: &SharedState,
    app: &AppHandle,
    comment_id: String,
    text: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo_for(
        &mut s,
        Some(EditSession::Comment {
            comment_id: comment_id.clone(),
        }),
    );
    if let Some(graph) = graph_mut(&mut s) {
        graph.set_comment_text(&comment_id, text);
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn set_comment_collapsed(
    state: &SharedState,
    app: &AppHandle,
    comment_id: String,
    collapsed: bool,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    if let Some(graph) = graph_mut(&mut s) {
        graph.set_comment_collapsed(&comment_id, collapsed);
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn remove_comment(
    state: &SharedState,
    app: &AppHandle,
    comment_id: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    if let Some(graph) = graph_mut(&mut s) {
        graph.remove_comment(&comment_id);
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

// ─── Variables ─────────────────────────────────────────────────────────────

/// `scope` is `"global"` for a project-wide variable, anything else for one
/// private to the open actor.
pub(crate) fn create_variable(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    scope: String,
) -> Result<(), String> {
    // `~t0` holds a suspendable reporter's value while it sleeps, so no
    // project variable may take the prefix.
    if name.trim().starts_with('~') {
        return Err("Variable name can't start with \"~\"".to_string());
    }
    let mut s = lock(state)?;
    push_undo(&mut s);
    let global = scope == "global";
    let result = if global {
        match s.project_mut() {
            Some(project) => project.create_global(&name).map(|_| ()),
            None => Ok(()),
        }
    } else {
        match graph_mut(&mut s) {
            Some(graph) => graph.create_variable(&name).map(|_| ()),
            None => Ok(()),
        }
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

pub(crate) fn rename_variable(
    state: &SharedState,
    app: &AppHandle,
    old_name: String,
    new_name: String,
) -> Result<(), String> {
    if new_name.trim().starts_with('~') {
        return Err("Variable name can't start with \"~\"".to_string());
    }
    let mut s = lock(state)?;
    push_undo(&mut s);
    let owned_by_actor =
        graph_mut(&mut s).is_some_and(|graph| graph.variables.iter().any(|v| v.name == old_name));
    let result = if owned_by_actor {
        match graph_mut(&mut s) {
            Some(graph) => graph.rename_variable(&old_name, &new_name).map(|_| ()),
            None => Ok(()),
        }
    } else {
        match s.project_mut() {
            Some(project) => project.rename_global(&old_name, &new_name).map(|_| ()),
            None => Ok(()),
        }
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

pub(crate) fn delete_variable(
    state: &SharedState,
    app: &AppHandle,
    name: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let owned_by_actor =
        graph_mut(&mut s).is_some_and(|graph| graph.variables.iter().any(|v| v.name == name));
    if owned_by_actor {
        if let Some(graph) = graph_mut(&mut s) {
            graph.remove_variable(&name);
        }
    } else if let Some(project) = s.project_mut() {
        project.remove_global(&name);
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

// ─── Input actions ─────────────────────────────────────────────────────────

pub(crate) fn create_input_action(
    state: &SharedState,
    app: &AppHandle,
    name: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let result = match s.project_mut() {
        Some(project) => project.create_input_action(&name).map(|_| ()),
        None => Ok(()),
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

pub(crate) fn rename_input_action(
    state: &SharedState,
    app: &AppHandle,
    old_name: String,
    new_name: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let result = match s.project_mut() {
        Some(project) => project
            .rename_input_action(&old_name, &new_name)
            .map(|_| ()),
        None => Ok(()),
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

pub(crate) fn delete_input_action(
    state: &SharedState,
    app: &AppHandle,
    name: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    if let Some(project) = s.project_mut() {
        project.remove_input_action(&name);
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn add_input_binding(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    binding: String,
) -> Result<bool, String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let result = match s.project_mut() {
        Some(project) => project.settings.input.add_binding(&name, &binding),
        None => Ok(false),
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

pub(crate) fn remove_input_binding(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    binding: String,
) -> Result<bool, String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let result = match s.project_mut() {
        Some(project) => project.settings.input.remove_binding(&name, &binding),
        None => Ok(false),
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

pub(crate) fn clear_input_bindings(
    state: &SharedState,
    app: &AppHandle,
    name: String,
) -> Result<bool, String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let result = match s.project_mut() {
        Some(project) => project.settings.input.clear_bindings(&name),
        None => Ok(false),
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

// ─── Lists ───────────────────────────────────────────────────────────────────

/// `scope` is `"global"` for a project-wide list, anything else for one
/// private to the open actor.
pub(crate) fn create_list(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    scope: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let global = scope == "global";
    let result = if global {
        match s.project_mut() {
            Some(project) => project.create_global_list(&name).map(|_| ()),
            None => Ok(()),
        }
    } else {
        match graph_mut(&mut s) {
            Some(graph) => match graph.create_list(&name) {
                Ok(trimmed) => {
                    if let Some(list) = graph.lists.iter_mut().find(|list| list.name == trimmed) {
                        list.editor_x = 36;
                        list.editor_y = 36;
                    }
                    Ok(())
                }
                Err(message) => Err(message),
            },
            None => Ok(()),
        }
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

pub(crate) fn rename_list(
    state: &SharedState,
    app: &AppHandle,
    old_name: String,
    new_name: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let owned_by_actor =
        graph_mut(&mut s).is_some_and(|graph| graph.lists.iter().any(|l| l.name == old_name));
    let result = if owned_by_actor {
        match graph_mut(&mut s) {
            Some(graph) => graph.rename_list(&old_name, &new_name).map(|_| ()),
            None => Ok(()),
        }
    } else {
        match s.project_mut() {
            Some(project) => project.rename_global_list(&old_name, &new_name).map(|_| ()),
            None => Ok(()),
        }
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

pub(crate) fn delete_list(
    state: &SharedState,
    app: &AppHandle,
    name: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let owned_by_actor =
        graph_mut(&mut s).is_some_and(|graph| graph.lists.iter().any(|l| l.name == name));
    if owned_by_actor {
        if let Some(graph) = graph_mut(&mut s) {
            graph.remove_list(&name);
        }
    } else if let Some(project) = s.project_mut() {
        project.remove_global_list(&name);
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// Replaces a list's items, wherever it lives. `ListItem` is literal-only by
/// construction, which enforces the literal-only list contract. Not undoable,
/// the way typing into a canvas monitor isn't - the items themselves are the
/// edit.
pub(crate) fn set_list_items(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    items: Vec<ListItem>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let owned_by_actor =
        graph_mut(&mut s).is_some_and(|graph| graph.lists.iter().any(|l| l.name == name));
    let result = if owned_by_actor {
        match graph_mut(&mut s) {
            Some(graph) => graph.set_list_items(&name, items),
            None => Ok(()),
        }
    } else {
        match s.project_mut() {
            Some(project) => match project
                .global_lists
                .iter_mut()
                .find(|list| list.name == name)
            {
                Some(list) => {
                    list.items = items;
                    Ok(())
                }
                None => Err("No list by that name: make it under Variables first".to_string()),
            },
            None => Ok(()),
        }
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

/// Saves whether a list's editable canvas monitor is open and where it sits.
/// A presentation preference rather than an undoable edit.
pub(crate) fn set_list_editor_state(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    visible: bool,
    x: i32,
    y: i32,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let owned_by_actor =
        graph_mut(&mut s).is_some_and(|graph| graph.lists.iter().any(|l| l.name == name));
    let result = if owned_by_actor {
        match graph_mut(&mut s) {
            Some(graph) => graph.set_list_editor_state(&name, visible, x, y),
            None => Ok(()),
        }
    } else {
        match s.project_mut() {
            Some(project) => match project
                .global_lists
                .iter_mut()
                .find(|list| list.name == name)
            {
                Some(list) => {
                    list.editor_visible = visible;
                    list.editor_x = x.max(0);
                    list.editor_y = y.max(0);
                    Ok(())
                }
                None => Err("No list by that name: make it under Variables first".to_string()),
            },
            None => Ok(()),
        }
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

// ─── Dicts ───────────────────────────────────────────────────────────────────

/// `scope` is `"global"` for a project-wide dict, anything else for one
/// private to the open actor.
pub(crate) fn create_dict(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    scope: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let global = scope == "global";
    let result = if global {
        match s.project_mut() {
            Some(project) => project.create_global_dict(&name).map(|_| ()),
            None => Ok(()),
        }
    } else {
        match graph_mut(&mut s) {
            Some(graph) => match graph.create_dict(&name) {
                Ok(trimmed) => {
                    if let Some(dict) = graph.dicts.iter_mut().find(|dict| dict.name == trimmed) {
                        dict.editor_x = 36;
                        dict.editor_y = 36;
                    }
                    Ok(())
                }
                Err(message) => Err(message),
            },
            None => Ok(()),
        }
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

pub(crate) fn rename_dict(
    state: &SharedState,
    app: &AppHandle,
    old_name: String,
    new_name: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let owned_by_actor =
        graph_mut(&mut s).is_some_and(|graph| graph.dicts.iter().any(|d| d.name == old_name));
    let result = if owned_by_actor {
        match graph_mut(&mut s) {
            Some(graph) => graph.rename_dict(&old_name, &new_name).map(|_| ()),
            None => Ok(()),
        }
    } else {
        match s.project_mut() {
            Some(project) => project.rename_global_dict(&old_name, &new_name).map(|_| ()),
            None => Ok(()),
        }
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

pub(crate) fn delete_dict(
    state: &SharedState,
    app: &AppHandle,
    name: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let owned_by_actor =
        graph_mut(&mut s).is_some_and(|graph| graph.dicts.iter().any(|d| d.name == name));
    if owned_by_actor {
        if let Some(graph) = graph_mut(&mut s) {
            graph.remove_dict(&name);
        }
    } else if let Some(project) = s.project_mut() {
        project.remove_global_dict(&name);
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// Replaces a dict's entries, wherever it lives. `DictEntry` values are
/// literal-only by construction, which enforces the literal-only dict
/// contract. Not undoable, the way typing into a canvas monitor isn't - the
/// entries themselves are the edit.
pub(crate) fn set_dict_entries(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    entries: Vec<DictEntry>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let owned_by_actor =
        graph_mut(&mut s).is_some_and(|graph| graph.dicts.iter().any(|d| d.name == name));
    let result = if owned_by_actor {
        match graph_mut(&mut s) {
            Some(graph) => graph.set_dict_entries(&name, entries),
            None => Ok(()),
        }
    } else {
        match s.project_mut() {
            Some(project) => match project
                .global_dicts
                .iter_mut()
                .find(|dict| dict.name == name)
            {
                Some(dict) => {
                    dict.entries = entries;
                    Ok(())
                }
                None => {
                    Err("No dictionary by that name: make it under Variables first".to_string())
                }
            },
            None => Ok(()),
        }
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

/// Saves whether a dict's editable canvas monitor is open and where it sits.
/// A presentation preference rather than an undoable edit.
pub(crate) fn set_dict_editor_state(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    visible: bool,
    x: i32,
    y: i32,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let owned_by_actor =
        graph_mut(&mut s).is_some_and(|graph| graph.dicts.iter().any(|d| d.name == name));
    let result = if owned_by_actor {
        match graph_mut(&mut s) {
            Some(graph) => graph.set_dict_editor_state(&name, visible, x, y),
            None => Ok(()),
        }
    } else {
        match s.project_mut() {
            Some(project) => match project
                .global_dicts
                .iter_mut()
                .find(|dict| dict.name == name)
            {
                Some(dict) => {
                    dict.editor_visible = visible;
                    dict.editor_x = x.max(0);
                    dict.editor_y = y.max(0);
                    Ok(())
                }
                None => {
                    Err("No dictionary by that name: make it under Variables first".to_string())
                }
            },
            None => Ok(()),
        }
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

/// A custom block's identifier, description and icon. Left out of a command,
/// an edit keeps what the block already had.
#[derive(Debug, Clone, Default)]
pub(crate) struct BlockDetails {
    pub(crate) identifier: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) icon: Option<String>,
}

fn apply_block_details(
    graph: &mut ActorGraph,
    block_id: &str,
    details: BlockDetails,
) -> Result<(), String> {
    let def = graph.block_def(block_id).ok_or("Unknown block")?;
    let identifier = details.identifier.unwrap_or_else(|| def.identifier.clone());
    let description = details
        .description
        .unwrap_or_else(|| def.description.clone());
    let icon = details.icon.unwrap_or_else(|| def.icon.clone());
    graph.set_block_details(block_id, &identifier, &description, &icon)
}

pub(crate) fn create_block(
    state: &SharedState,
    app: &AppHandle,
    pieces: Vec<BlockPiece>,
    shape: BlockShape,
    color: String,
    details: BlockDetails,
) -> Result<String, String> {
    blockloom_core::blocks::BlockDef::validate_pieces(&pieces)?;
    check_branches(&pieces)?;
    let color = normalize_block_color(&color).ok_or("Choose a valid block color")?;
    let mut s = lock(state)?;
    push_undo(&mut s);
    let id = match graph_mut(&mut s) {
        Some(graph) => {
            let (x, y) = graph.next_strand_position();
            let id = graph.create_block(pieces, shape, color, x, y, |block_id| {
                InstructionKind::BlockHeader {
                    block_id: block_id.to_string(),
                }
            });
            apply_block_details(graph, &id, details)?;
            id
        }
        None => return Err("No actor is open: pick one in the actor list".to_string()),
    };
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(id)
}

pub(crate) fn edit_block(
    state: &SharedState,
    app: &AppHandle,
    block_id: String,
    pieces: Vec<BlockPiece>,
    shape: BlockShape,
    color: String,
    details: BlockDetails,
) -> Result<(), String> {
    check_branches(&pieces)?;
    let mut s = lock(state)?;
    push_undo(&mut s);
    let result = match graph_mut(&mut s) {
        Some(graph) => {
            let branched = pieces.iter().any(is_branch);
            match_call_kind(graph, &block_id, branched);
            graph
                .update_block(&block_id, pieces, shape, &color)
                .and_then(|()| apply_block_details(graph, &block_id, details))
        }
        None => Ok(()),
    };
    auto_save(&mut s);
    emit(app, &mut s);
    result
}

fn is_branch(piece: &BlockPiece) -> bool {
    matches!(piece, BlockPiece::Branch { .. })
}

/// Branches only on command blocks, and few enough for every walk to reach.
fn check_branches(pieces: &[BlockPiece]) -> Result<(), String> {
    let count = pieces.iter().filter(|piece| is_branch(piece)).count();
    if count > blockloom_core::blocks::MAX_BRANCHES {
        return Err(format!(
            "A block can have at most {} branches",
            blockloom_core::blocks::MAX_BRANCHES
        ));
    }
    Ok(())
}

pub(crate) fn delete_block(
    state: &SharedState,
    app: &AppHandle,
    block_id: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    if let Some(graph) = graph_mut(&mut s) {
        graph.remove_block(&block_id);
    }
    auto_save(&mut s);
    emit(app, &mut s);
    Ok(())
}

// ─── Undo/redo ─────────────────────────────────────────────────────────────

pub(crate) fn undo(state: &SharedState, app: &AppHandle) -> Result<(), String> {
    step_history(state, app, true)
}

pub(crate) fn redo(state: &SharedState, app: &AppHandle) -> Result<(), String> {
    step_history(state, app, false)
}

fn step_history(state: &SharedState, app: &AppHandle, back: bool) -> Result<(), String> {
    let mut s = lock(state)?;
    let playing = s.running || s.paused;
    if s.project().is_some_and(|p| p.checkpoint.is_some()) {
        checkpoint::owner(&s)?;
    }
    if playing
        && s.open
            .as_ref()
            .and_then(|open| open.tracker.history.next_change(back))
            .is_some_and(portals::touches_native_physics)
    {
        return Err(
            "Playback is active: stop the game before undoing a portal or curtain change".into(),
        );
    }
    let revision = layout::history_step(&s, back)?;
    let Some(open) = s.open.as_mut() else {
        return Ok(());
    };
    if open.tracker.step(&mut open.project, back) {
        if let Some(revision) = revision {
            open.revision.store(revision, Ordering::SeqCst);
            open.tracker.unsaved = Default::default();
        }
        blockloom_core::cloud_layers::restore_painted(&open.dir, &open.project.world.cloud_layers);
        s.invalid_field_buffers.clear();
        auto_save(&mut s);
        sync_runtime(&mut s);
    }
    emit(app, &mut s);
    Ok(())
}

// ─── Batches ──────────────────────────────────────────────────────────────

/// Starts a batch: every undoable edit until [`end_batch`] undoes as one
/// step. Edits made before are filed first, as their own steps.
pub(crate) fn begin_batch(state: &SharedState) -> Result<(), String> {
    let mut s = lock(state)?;
    if s.open.is_none() {
        return Err("No project is open: open or create one on the Dashboard".into());
    }
    commit(&mut s);
    if let Some(open) = &mut s.open {
        open.tracker.begin_group();
    }
    Ok(())
}

/// How a batch ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchEnd {
    /// Its edits are one undo step, or there were none.
    Kept { recorded: bool },
    /// Its edits were taken back.
    RolledBack { recorded: bool },
    /// An undo, redo or reload ran mid-batch, so it is no longer one step.
    Broken,
}

/// Closes the batch [`begin_batch`] opened. `keep` false takes its edits
/// back, leaving nothing to redo.
pub(crate) fn end_batch(
    state: &SharedState,
    app: &AppHandle,
    keep: bool,
) -> Result<BatchEnd, String> {
    let mut s = lock(state)?;
    if s.open.is_none() {
        return Ok(BatchEnd::Broken);
    }
    commit(&mut s);
    let open = s.open.as_mut().expect("checked above");
    let end = if keep {
        match open.tracker.end_group() {
            Some(recorded) => BatchEnd::Kept { recorded },
            None => BatchEnd::Broken,
        }
    } else {
        match open.tracker.rollback_group(&mut open.project) {
            Some(recorded) => BatchEnd::RolledBack { recorded },
            None => BatchEnd::Broken,
        }
    };
    if open.project.checkpoint.is_some() {
        if matches!(end, BatchEnd::RolledBack { .. }) {
            s.invalid_field_buffers.clear();
        }
        save_open(&mut s)?;
    } else if end == (BatchEnd::RolledBack { recorded: true }) {
        blockloom_core::cloud_layers::restore_painted(&open.dir, &open.project.world.cloud_layers);
        s.invalid_field_buffers.clear();
        auto_save(&mut s);
        sync_runtime(&mut s);
    }
    emit(app, &mut s);
    Ok(end)
}

/// The palette entry a value kind names, so the frontend can ask whether a
/// kind exists before dropping it. Used by the sidebar's own validation.
pub(crate) fn value_kind_exists(kind: String) -> Result<bool, String> {
    Ok(operator_kind(&kind).is_some())
}

/// A log line the frontend wants to add itself (an import failure, say).
pub(crate) fn push_log(
    state: &SharedState,
    app: &AppHandle,
    kind: String,
    text: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    s.push_log(LogLine::with_kind(kind, "Blockloom".to_string(), text));
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn clear_log(state: &SharedState, app: &AppHandle) -> Result<(), String> {
    let mut s = lock(state)?;
    s.log.clear();
    emit(app, &mut s);
    Ok(())
}

/// Sends a temporary UI document through the existing idle world transport.
pub(crate) fn preview_interface(
    backend: &Backend,
    state: &SharedState,
    app: &AppHandle,
    design: Option<blockloom_protocol::InterfaceDesign>,
) -> Result<(), String> {
    {
        let s = lock(state)?;
        if s.running {
            return Err("Stop the game before previewing the interface".into());
        }
        if let Some(design) = &design {
            design.validate()?;
            if let Some(dir) = s.project_dir() {
                design.document.with_stylesheets(dir)?;
            }
            if s.interface_design.as_ref().is_some_and(|old| {
                (design.generation, design.revision) <= (old.generation, old.revision)
            }) {
                return Err("Stale interface design revision or viewport generation".into());
            }
        }
    }
    open_world(backend, state, app)?;
    let mut s = lock(state)?;
    let message = blockloom_protocol::EditorMessage::InterfaceDesign {
        design: design.clone(),
    };
    if !s
        .runtime
        .as_mut()
        .is_some_and(|runtime| runtime.send(&message))
    {
        return Err("Lost the connection to the game runtime: press Play to start it again".into());
    }
    s.interface_design = design;
    s.interface_layout = None;
    Ok(())
}

pub(crate) fn interface_properties() -> Vec<blockloom_core::ui::UiPropertyInfo> {
    blockloom_core::ui::property_metadata()
}

/// The fields a component instance changed from its source, as
/// `widget id: path`.
pub(crate) fn interface_overrides(
    state: &SharedState,
    id: String,
    screen: Option<String>,
) -> Result<Vec<String>, String> {
    let s = lock(state)?;
    designed(&s, screen.as_deref())?.instance_overrides(&id)
}

/// What the designer edits: the open scene's interface, or a screen file
/// lowered to the flat document it draws.
fn designed(s: &AppState, screen: Option<&str>) -> Result<blockloom_core::ui::UiDocument, String> {
    match screen.filter(|p| !p.is_empty()) {
        None => s
            .project()
            .ok_or("No project is open: open or create one on the Dashboard")?
            .world
            .interface
            .lower(),
        Some(path) => blockloom_core::ui_layers::read(
            s.project_dir()
                .ok_or("No project is open: open or create one on the Dashboard")?,
            path,
        )?
        .lower(),
    }
}

/// `screen-document`: a `.blockui` as the designer sees it, the flat
/// document it lowers to.
pub(crate) fn screen_document(
    state: &SharedState,
    path: String,
) -> Result<blockloom_core::ui::UiDocument, String> {
    designed(&*lock(state)?, Some(&path))
}

pub(crate) fn interface_layout(
    state: &SharedState,
) -> Result<Option<blockloom_protocol::InterfaceLayout>, String> {
    Ok(lock(state)?.interface_layout.clone())
}

fn check_interface_edit(s: &AppState, token: &str) -> Result<(), String> {
    let draft = s
        .interface_edit
        .as_ref()
        .filter(|d| d.token == token)
        .ok_or("Unknown interface transaction")?;
    let open = s
        .open
        .as_ref()
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let current = match &draft.screen {
        None => open.project.world.interface.lower()?,
        Some((path, _)) => designed(s, Some(path))?,
    };
    if s.running
        || current != draft.original
        || open.loaded_revision() != draft.revision
        || sync::read_revision(&open.dir) != draft.revision
    {
        return Err("Stale interface transaction".into());
    }
    Ok(())
}

pub(crate) fn begin_interface_edit(
    state: &SharedState,
    revision: u64,
    screen: Option<String>,
) -> Result<String, String> {
    let mut s = lock(state)?;
    if s.running {
        return Err("Stop the game before editing the interface".into());
    }
    if let Some(draft) = &s.interface_edit {
        if check_interface_edit(&s, &draft.token).is_ok() {
            return Err("An interface transaction is already open".into());
        }
        s.interface_edit = None;
    }
    let open = s
        .open
        .as_ref()
        .ok_or("No project is open: open or create one on the Dashboard")?;
    if open.loaded_revision() != revision || sync::read_revision(&open.dir) != revision {
        return Err("Stale interface revision".into());
    }
    let screen = match screen.filter(|p| !p.is_empty()) {
        None => None,
        Some(path) => {
            let path = blockloom_core::assets::normalize(&path)
                .ok_or("That isn't a path in this project")?;
            let file = blockloom_core::ui_layers::read(&open.dir, &path)?;
            Some((path, file))
        }
    };
    let original = match &screen {
        None => open.project.world.interface.lower()?,
        Some((_, file)) => file.lower()?,
    };
    let token = uuid::Uuid::new_v4().to_string();
    s.interface_edit = Some(crate::state::InterfaceEditTransaction {
        token: token.clone(),
        screen,
        document: original.clone(),
        original,
        revision,
    });
    Ok(token)
}

/// What an update answers: the whole document, or, when asked, only what
/// changed since the draft the caller last received.
#[derive(serde::Serialize)]
#[serde(untagged)]
pub(crate) enum InterfaceUpdate {
    Full(blockloom_core::ui::UiDocument),
    Patch(blockloom_core::ui::UiPatch),
}

pub(crate) fn update_interface_edit(
    state: &SharedState,
    token: String,
    edit: blockloom_core::ui::UiEdit,
    patch: bool,
) -> Result<InterfaceUpdate, String> {
    let mut s = lock(state)?;
    check_interface_edit(&s, &token)?;
    let draft = s.interface_edit.as_mut().unwrap();
    // The edit is the whole gesture so far, applied to where it began.
    let document = draft.original.with_edit(&edit)?;
    let reply = if patch {
        InterfaceUpdate::Patch(document.patch_from(&draft.document))
    } else {
        InterfaceUpdate::Full(document.clone())
    };
    draft.document = document;
    Ok(reply)
}

pub(crate) fn commit_interface_edit(
    state: &SharedState,
    app: &AppHandle,
    token: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    check_interface_edit(&s, &token)?;
    let draft = s.interface_edit.take().unwrap();
    if draft.document == draft.original {
        return Ok(());
    }
    if let Some((path, file)) = &draft.screen {
        // A file, not the document: written whole, and every scene drawing
        // it redraws.
        let screen = blockloom_core::ui_tree::UiScreen::from_edit(file, &draft.document);
        let dir = project_dir(&s)?;
        blockloom_core::ui_layers::write(&dir, path, &screen)?;
        reindex(&dir);
        runtime_stale(&mut s);
        if s.interface_design.is_none() || s.runtime.is_none() {
            sync_runtime(&mut s);
        }
        emit(app, &mut s);
        return Ok(());
    }
    push_undo(&mut s);
    let world = &mut s.project_mut().unwrap().world;
    // The transaction check proved the scene still lowers to the draft's
    // original, so the edit maps back onto its tree.
    world.interface =
        blockloom_core::ui_tree::UiScreen::from_edit(&world.interface, &draft.document);
    auto_save(&mut s);
    // The design session already shows this document, and Play loads the whole
    // project, so an open session needs no world reload.
    if s.interface_design.is_none() || s.runtime.is_none() {
        sync_runtime(&mut s);
    }
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn cancel_interface_edit(state: &SharedState, token: String) -> Result<(), String> {
    let mut s = lock(state)?;
    if s.interface_edit.as_ref().is_none_or(|d| d.token != token) {
        return Err("Unknown interface transaction".into());
    }
    s.interface_edit = None;
    s.interface_design = None;
    s.interface_layout = None;
    if let Some(runtime) = &mut s.runtime {
        runtime.send(&blockloom_protocol::EditorMessage::InterfaceDesign { design: None });
    }
    Ok(())
}

/// Saves the designer document as one undoable edit.
pub(crate) fn set_interface(
    state: &SharedState,
    app: &AppHandle,
    mut document: blockloom_core::ui::UiDocument,
) -> Result<(), String> {
    document.migrate();
    document.validate()?;
    set_screen(
        state,
        app,
        blockloom_core::ui_tree::UiScreen::from_document(&document),
    )
}

/// Replaces the scene's own screen as one undoable edit.
fn set_screen(
    state: &SharedState,
    app: &AppHandle,
    screen: blockloom_core::ui_tree::UiScreen,
) -> Result<(), String> {
    screen.lower()?;
    let mut s = lock(state)?;
    if s.project().is_none() {
        return Err("No project is open: open or create one on the Dashboard".into());
    }
    push_undo(&mut s);
    s.project_mut().unwrap().world.interface = screen;
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn save_interface_asset(state: &SharedState, name: String) -> Result<String, String> {
    let s = lock(state)?;
    let document = &s
        .project()
        .ok_or("No project is open: open or create one on the Dashboard")?
        .world
        .interface;
    let text = serde_json::to_string_pretty(document).map_err(|e| e.to_string())?;
    assets::create_file(&project_dir(&s)?, "assets/ui", &name, &text)
}
pub(crate) fn load_interface_asset(
    state: &SharedState,
    app: &AppHandle,
    path: String,
) -> Result<(), String> {
    let screen = {
        let s = lock(state)?;
        let full =
            assets::resolve(&project_dir(&s)?, &path).ok_or("Invalid interface asset path")?;
        let text = std::fs::read_to_string(full).map_err(|e| e.to_string())?;
        // Saved interfaces are screens, like the scene's own; the flat form
        // from before UI v2 no longer loads.
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("Invalid interface: {e}"))?;
        blockloom_core::ui_tree::screen_only(value)
            .map_err(|e| format!("Invalid interface: {e}"))?
    };
    set_screen(state, app, screen)
}

// ─── Tilemaps ──────────────────────────────────────────────────────────────

fn tilemap_of(s: &AppState, actor_id: &str) -> Result<blockloom_core::material::Tilemap, String> {
    match s
        .project()
        .ok_or("No project is open: open or create one on the Dashboard")?
        .actor(actor_id)
        .ok_or("That actor isn't in this scene: pick one from the actor list")?
        .visual()
    {
        Some(Visual::Tilemap { tilemap }) => Ok(tilemap.clone()),
        _ => Err("That actor's look isn't a tilemap".to_string()),
    }
}

fn store_tilemap(s: &mut AppState, actor_id: &str, mut tilemap: blockloom_core::material::Tilemap) {
    tilemap.normalize();
    push_undo(s);
    if let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(actor_id)) {
        actor.components.set_visual(Visual::Tilemap { tilemap });
    }
    auto_save(s);
    sync_runtime(s);
}

/// Runs a tile stroke's segments on a map's saved cells, as one undo step.
/// The scene view has already drawn it, from the same brush code.
pub(crate) fn tile_stroke(
    s: &mut AppState,
    actor_id: &str,
    brush: &blockloom_core::tilemap::TileBrush,
    segments: &[[i32; 4]],
) -> Result<usize, String> {
    if s.running {
        return Err("Stop the game to paint tiles".to_string());
    }
    let mut map = tilemap_of(s, actor_id)?;
    let mut changed = std::collections::HashSet::new();
    for segment in segments {
        changed.extend(map.apply_brush(brush, (segment[0], segment[1]), (segment[2], segment[3])));
    }
    if !changed.is_empty() {
        store_tilemap(s, actor_id, map);
    }
    Ok(changed.len())
}

/// [`tile_stroke`] for the shell and the frontend: how many cells changed.
pub(crate) fn paint_tiles(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    brush: blockloom_core::tilemap::TileBrush,
    segments: Vec<[i32; 4]>,
) -> Result<usize, String> {
    let mut s = lock(state)?;
    let changed = tile_stroke(&mut s, &actor_id, &brush, &segments)?;
    emit(app, &mut s);
    Ok(changed)
}

/// A path relative to `base` (a folder in the project), `..` allowed as
/// long as it stays inside the project.
fn join_in_project(base: &str, relative: &str) -> Option<String> {
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for part in relative.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    assets::normalize(&parts.join("/"))
}

/// Takes a Tiled JSON tileset (`.tsj`/`.json`) onto a tilemap: its image,
/// tile size, collision and passable tiles, animations, region tiles and
/// edge or mixed wang sets. Answers what didn't come across.
pub(crate) fn import_tileset(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    path: String,
) -> Result<Vec<String>, String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let full = assets::resolve(&dir, &path).ok_or("Invalid tileset path")?;
    let text = std::fs::read_to_string(&full).map_err(|e| format!("Couldn't read {path}: {e}"))?;
    let mut import = blockloom_core::tilemap::import_tiled_tileset(&text)?;
    let folder = assets::normalize(&path)
        .and_then(|p| p.rsplit_once('/').map(|(folder, _)| folder.to_string()))
        .unwrap_or_default();
    import.image = join_in_project(&folder, &import.image).ok_or_else(|| {
        format!(
            "The tileset's image \"{}\" is outside the project",
            import.image
        )
    })?;
    let mut map = tilemap_of(&s, &actor_id)?;
    map.apply_import(&import);
    store_tilemap(&mut s, &actor_id, map);
    emit(app, &mut s);
    Ok(import.skipped)
}

/// What a tilemap is made of, for the inspector's stats line.
pub(crate) fn tilemap_stats(
    state: &SharedState,
    actor_id: String,
) -> Result<blockloom_core::tilemap::TileStats, String> {
    let s = lock(state)?;
    Ok(tilemap_of(&s, &actor_id)?.stats())
}

/// Adds an autotile set laid out as a strip of consecutive sheet cells from
/// `first`: 16 for an edge set, 47 for a blob set.
pub(crate) fn add_autotile(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    name: String,
    mode: blockloom_core::tilemap::AutotileMode,
    first: i32,
) -> Result<(), String> {
    use blockloom_core::tilemap::{AutotileMode, AutotileSet};
    let mut s = lock(state)?;
    let mut map = tilemap_of(&s, &actor_id)?;
    let name = name.trim();
    if name.is_empty() {
        return Err("An autotile set needs a name".to_string());
    }
    let set = match mode {
        AutotileMode::Edge => AutotileSet::edge_strip(name, first.max(0)),
        AutotileMode::Blob => AutotileSet::blob_strip(name, first.max(0)),
    };
    let cells = (map.sheet_columns * map.sheet_rows) as i32;
    let last = set.rules.iter().map(|rule| rule.tile).max().unwrap_or(0);
    if last >= cells {
        return Err(format!(
            "That set needs tiles {} to {last}, but the sheet only has {cells}",
            first.max(0)
        ));
    }
    map.autotiles
        .retain(|other| !other.name.eq_ignore_ascii_case(name));
    map.autotiles.push(set);
    store_tilemap(&mut s, &actor_id, map);
    emit(app, &mut s);
    Ok(())
}

// ─── Terrain ───────────────────────────────────────────────────────────────

fn terrain_of(
    s: &AppState,
    actor_id: &str,
) -> Result<blockloom_core::terrain::TerrainSpec, String> {
    s.project()
        .ok_or("No project is open: open or create one on the Dashboard")?
        .actor(actor_id)
        .ok_or("That actor isn't in this scene: pick one from the actor list")?
        .components
        .terrain()
        .cloned()
        .ok_or_else(|| "That actor has no Terrain component".to_string())
}

fn store_terrain(s: &mut AppState, actor_id: &str, terrain: blockloom_core::terrain::TerrainSpec) {
    push_undo(s);
    if let Some(actor) = s.project_mut().and_then(|p| p.actor_mut(actor_id)) {
        actor.components.insert(ActorComponent::Terrain { terrain });
    }
    auto_save(s);
    sync_runtime(s);
}

/// Applies a brush stroke to a terrain's saved grids, as one undo step. The
/// scene view has already drawn it, from the same functions.
pub(crate) fn terrain_stroke(
    s: &mut AppState,
    actor_id: &str,
    mut stroke: blockloom_core::terrain::sculpt::Stroke,
) -> Result<(), String> {
    use blockloom_core::terrain::{sculpt, store};
    if s.running {
        return Err("Stop the game to edit terrain".to_string());
    }
    let dir = s
        .project_dir()
        .ok_or("No project is open: open or create one on the Dashboard")?
        .to_path_buf();
    let mut spec = terrain_of(s, actor_id)?;
    let shape = spec.shape();
    let mut grids = sculpt::Editable::load(Some(&dir), &spec);
    sculpt::settle_level(&mut stroke, &grids.heights, &shape);
    if grids.apply(&shape, &stroke).is_none() {
        return Ok(());
    }
    let target = stroke.brush.target;
    let grid = grids
        .grid(target)
        .ok_or("That brush has nothing to paint")?;
    let name = store::save(&dir, &grid)?;
    sculpt::set_target(&mut spec, target, name);
    store_terrain(s, actor_id, spec);
    Ok(())
}

/// [`terrain_stroke`] for the shell and the frontend.
pub(crate) fn paint_terrain(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    stroke: blockloom_core::terrain::sculpt::Stroke,
) -> Result<(), String> {
    let mut s = lock(state)?;
    terrain_stroke(&mut s, &actor_id, stroke)?;
    emit(app, &mut s);
    Ok(())
}

/// Replaces a terrain's heights with a heightmap asset (16-bit PNG, RAW
/// `.r16`/`.r32`, or any image marked as a heightmap), stretched to the
/// terrain's resolution.
pub(crate) fn import_terrain_heightmap(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    path: String,
) -> Result<(), String> {
    use blockloom_core::terrain::{Heightfield, store};
    let mut s = lock(state)?;
    let dir = s
        .project_dir()
        .ok_or("No project is open: open or create one on the Dashboard")?
        .to_path_buf();
    let mut spec = terrain_of(&s, &actor_id)?;
    let map = pipeline::load_heightmap(&dir, &path)?;
    let field = Heightfield::from_heightmap(&map, spec.resolution);
    spec.heights = store::save(&dir, &store::Grid::from_heights(&field))?;
    store_terrain(&mut s, &actor_id, spec);
    emit(app, &mut s);
    Ok(())
}

/// Runs an erosion filter over a terrain's heights, as one undo step.
pub(crate) fn erode_terrain(
    state: &SharedState,
    app: &AppHandle,
    actor_id: String,
    erosion: blockloom_core::terrain::sculpt::Erosion,
) -> Result<(), String> {
    use blockloom_core::terrain::store;
    let mut s = lock(state)?;
    let dir = s
        .project_dir()
        .ok_or("No project is open: open or create one on the Dashboard")?
        .to_path_buf();
    let mut spec = terrain_of(&s, &actor_id)?;
    let mut field = store::heights_for(Some(&dir), &spec);
    erosion.apply(&mut field, &spec.shape());
    spec.heights = store::save(&dir, &store::Grid::from_heights(&field))?;
    store_terrain(&mut s, &actor_id, spec);
    // The preview, if any, is now the document.
    if let Some(runtime) = s.runtime.as_mut() {
        runtime.send(&blockloom_protocol::EditorMessage::PreviewErosion {
            actor: actor_id,
            erosion: None,
        });
    }
    emit(app, &mut s);
    Ok(())
}

/// Shows an erosion filter on a terrain in the Game view without saving
/// it; no filter puts the saved ground back.
pub(crate) fn preview_terrain_erosion(
    state: &SharedState,
    actor_id: String,
    erosion: Option<blockloom_core::terrain::sculpt::Erosion>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    terrain_of(&s, &actor_id)?;
    let Some(runtime) = s.runtime.as_mut() else {
        return Err("Open the Game view to preview erosion".to_string());
    };
    if !runtime.send(&blockloom_protocol::EditorMessage::PreviewErosion {
        actor: actor_id,
        erosion,
    }) {
        s.runtime = None;
        return Err("The game world has stopped: press Play to start it again".to_string());
    }
    Ok(())
}

/// Whether this project's world runs as a child process rather than inside
/// the editor. A script or an engine plugin is native code loaded into the
/// world, so a fault in one would take the editor down with it; a child
/// costs nothing on Linux, where it still draws into the Game view.
/// `BLOCKLOOM_RUNTIME=embedded` asks for the old in-process world anyway.
fn isolate_runtime(s: &AppState) -> bool {
    if !cfg!(target_os = "linux") || std::env::var("BLOCKLOOM_RUNTIME").as_deref() == Ok("embedded")
    {
        return false;
    }
    s.open
        .as_ref()
        .is_some_and(|open| has_scripts(&open.project))
}

/// Whether any actor in any scene carries a `Script`.
fn has_scripts(project: &Project) -> bool {
    project
        .scenes
        .iter()
        .flat_map(|scene| scene.actors.iter())
        .any(|actor| actor.components.script().is_some())
}

/// The project-built runtime the open project needs, if its plugins carry
/// engine crates. Refuses while it hasn't been built.
fn project_runtime_for(s: &AppState) -> Result<Option<std::path::PathBuf>, String> {
    let Some(open) = s.open.as_ref() else {
        return Ok(None);
    };
    use crate::project_runtime::{Built, built};
    let crates = crate::project_runtime::engine_crates(&open.plugins)?;
    if crates.is_empty() {
        return Ok(None);
    }
    if let Some(player) = crate::project_runtime::stock::find(&crates)? {
        require_engine_trust(&crates)?;
        return Ok(Some(player.verify()?.binary));
    }
    match built(&open.dir, &crates) {
        Built::Current => Ok(Some(crate::project_runtime::binary(&open.dir))),
        Built::Missing => Err(
            "This project's engine plugins need their own runtime: open Plugins and choose Build runtime."
                .to_string(),
        ),
        Built::Stale => Err(
            "An engine plugin or the engine changed since this project's runtime was built: open Plugins and choose Rebuild runtime."
                .to_string(),
        ),
    }
}

fn require_engine_trust(crates: &[crate::project_runtime::EngineCrate]) -> Result<(), String> {
    let ledger = blockloom_plugin_host::trust::TrustLedger::read(
        &blockloom_plugin_host::trust::default_path(),
    );
    let untrusted: Vec<_> = crates
        .iter()
        .filter(|c| crate::project_runtime::needs_trust(c, &ledger))
        .map(|c| c.plugin.as_str())
        .collect();
    if !untrusted.is_empty() {
        return Err(format!(
            "{} would run in this project's runtime with full access to this computer: trust it in the Plugin Manager first",
            untrusted.join(", ")
        ));
    }
    Ok(())
}

/// Checks the open project can build its runtime, then starts one job.
pub(crate) fn start_project_runtime_build(
    state: &SharedState,
    app: &AppHandle,
    builds: &crate::runtime_builds::RuntimeBuilds,
) -> Result<crate::runtime_builds::RuntimeBuildStatus, String> {
    let (dir, crates) = {
        let s = lock(state)?;
        let open = s
            .open
            .as_ref()
            .ok_or("No project is open: open or create one on the Dashboard")?;
        (
            open.dir.clone(),
            crate::project_runtime::engine_crates(&open.plugins)?,
        )
    };
    if crates.is_empty() {
        return Err(
            "No active plugin carries an engine crate: install an engine plugin first".to_string(),
        );
    }
    require_engine_trust(&crates)?;
    crate::project_runtime::runtime_identity(&crates)?;
    let job_state = state.clone();
    let job_app = app.clone();
    builds.start(&dir, crates, move |project, crates, prepared| {
        publish_project_runtime(&job_state, &job_app, project, crates, prepared)
    })
}

/// Publishes a compiled runtime only if the same project, plugins and engine
/// are still current, so an old build never marks another state ready.
pub(crate) fn publish_project_runtime(
    state: &SharedState,
    app: &AppHandle,
    project: &Path,
    crates: &[crate::project_runtime::EngineCrate],
    prepared: &crate::project_runtime::PreparedRuntime,
) -> Result<std::path::PathBuf, String> {
    let mut s = lock(state)?;
    let Some(open) = s.open.as_ref() else {
        return Err(
            "The project closed while its runtime was building: open it and build the runtime again."
                .to_string(),
        );
    };
    if open.dir != project {
        return Err(
            "Another project opened while the runtime was building: build its runtime from that project."
                .to_string(),
        );
    }
    if crate::project_runtime::engine_crates(&open.plugins)? != crates {
        return Err(
            "The project's engine plugins changed while the runtime was building: build the runtime again."
                .to_string(),
        );
    }
    require_engine_trust(crates)?;
    if crate::project_runtime::runtime_identity(crates)? != prepared.identity {
        return Err(
            "The engine changed while the runtime was building: build the runtime again."
                .to_string(),
        );
    }
    let binary = crate::project_runtime::publish(project, crates, prepared)?;
    // The next world starts on the new binary.
    s.runtime = None;
    emit(app, &mut s);
    Ok(binary)
}

/// Builds the open project's runtime with its engine plugins linked in.
pub fn build_project_runtime(
    state: &SharedState,
    app: &AppHandle,
    builds: &crate::runtime_builds::RuntimeBuilds,
) -> Result<serde_json::Value, String> {
    let started = start_project_runtime_build(state, app, builds)?;
    let finished = builds.wait(started.id)?;
    let binary = finished
        .binary
        .ok_or("The runtime build did not produce a binary: check the engine kit and try again.")?;
    Ok(serde_json::json!({
        "binary": binary,
        "plugins": started.plugins,
    }))
}

#[cfg(test)]
#[test]
fn brain_steps_undo_individually_and_distance_edits_coalesce() {
    use crate::history::Tracker;
    use blockloom_core::ai::{BehaviorNode::*, BrainSpec};

    let mut project = Project::starter("Brain", Mode::TwoD);
    let mut actor = Actor::new(
        "A",
        Visual::Circle {
            color: "#fff".into(),
            radius: 4.0,
        },
    );
    let id = actor.id.clone();
    let component = |tree| ActorComponent::Brain {
        brain: BrainSpec {
            tree,
            ..Default::default()
        },
    };
    actor.components.insert(component(Idle));
    project.add_actor(actor);
    let mut tracker = Tracker::default();
    tracker.reset(&project);
    let step = |distance| Sequence {
        children: vec![TargetNear { distance }, FleeTarget],
    };
    let swapped = Sequence {
        children: vec![FleeTarget, TargetNear { distance: 7.5 }],
    };
    for tree in [step(2.), step(7.), step(7.5), swapped.clone(), Idle] {
        let edit = component(tree);
        let session = component_edit_session(Some(&project), &id, "Brain", &edit);
        tracker.checkpoint(&project, session);
        project.actor_mut(&id).unwrap().components.insert(edit);
        tracker.commit(&project);
    }
    for expected in [swapped, step(7.5), step(2.), Idle] {
        assert!(tracker.step(&mut project, true));
        assert_eq!(
            project.actor(&id).unwrap().components.brain().unwrap().tree,
            expected
        );
    }
    assert!(!tracker.step(&mut project, true));
    assert!(tracker.step(&mut project, false));
    assert_eq!(
        project.actor(&id).unwrap().components.brain().unwrap().tree,
        step(2.)
    );
}

#[cfg(test)]
mod branch_call_tests {
    use super::*;
    use blockloom_core::blocks::{BlockDef, Strand};

    fn branch(id: &str) -> BlockPiece {
        BlockPiece::Branch {
            id: id.to_string(),
            name: id.to_string(),
        }
    }

    fn label() -> BlockPiece {
        BlockPiece::Label {
            id: "l".to_string(),
            text: "go".to_string(),
        }
    }

    #[test]
    fn calls_follow_a_block_gaining_and_losing_branches() {
        let mut graph = ActorGraph::default();
        graph.block_defs.push(BlockDef {
            id: "b".to_string(),
            pieces: vec![label()],
            shape: BlockShape::Normal,
            color: blockloom_core::blocks::default_block_color(),
            identifier: String::new(),
            description: String::new(),
            icon: String::new(),
        });
        let call = Instruction::new(InstructionKind::CallBlock {
            block_id: "b".to_string(),
            args: Vec::new(),
        });
        graph.push_strand(Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::Forever {
                    body: vec![call].into(),
                }),
            ],
        ));
        let nested = |graph: &ActorGraph| match &graph.strands[0].instructions[1].kind {
            InstructionKind::Forever { body } => body[0].kind.clone(),
            other => panic!("{other:?}"),
        };

        let pieces = vec![label(), branch("x"), branch("y")];
        match_call_kind(&mut graph, "b", true);
        graph
            .update_block("b", pieces, BlockShape::Normal, "#4C97FF")
            .unwrap();
        match nested(&graph) {
            InstructionKind::BranchCallBlock { branches, .. } => assert_eq!(branches.len(), 2),
            other => panic!("{other:?}"),
        }

        match_call_kind(&mut graph, "b", false);
        graph
            .update_block("b", vec![label()], BlockShape::Normal, "#4C97FF")
            .unwrap();
        assert!(matches!(nested(&graph), InstructionKind::CallBlock { .. }));
    }

    #[test]
    fn a_block_has_at_most_max_branches() {
        assert!(check_branches(&[label(), branch("x")]).is_ok());
        let many: Vec<_> = (0..=blockloom_core::blocks::MAX_BRANCHES)
            .map(|i| branch(&format!("b{i}")))
            .collect();
        assert!(check_branches(&many).is_err());
    }
}

#[cfg(test)]
mod runtime_publish_tests {
    use super::*;
    use crate::project_runtime::{EngineCrate, PreparedRuntime, engine_status};

    #[test]
    fn a_stale_runtime_build_cannot_publish_or_mark_another_project_ready() {
        let root = tempfile::tempdir().unwrap();
        let backend = Backend::start(AppHandle::new(|_| {}));
        backend
            .dispatch(
                "create_project",
                serde_json::json!({"name":"One","mode":"TwoD","location":root.path().join("a")}),
            )
            .unwrap();
        let dir = backend
            .state
            .lock()
            .unwrap()
            .project_dir()
            .unwrap()
            .to_path_buf();
        let built = root.path().join("compiled-runtime");
        std::fs::write(&built, b"fake runtime").unwrap();
        let identity = engine_status().unwrap().identity;
        let prepared = PreparedRuntime {
            binary: built.clone(),
            identity: identity.clone(),
        };
        let fake = vec![EngineCrate {
            plugin: "com.example.fake".into(),
            dir: PathBuf::new(),
            lib: "fake".into(),
            hash: "h".into(),
            local: true,
        }];
        let error = publish_project_runtime(&backend.state, &backend.app, &dir, &fake, &prepared)
            .unwrap_err();
        assert!(error.contains("plugins changed"), "{error}");
        assert!(!crate::project_runtime::binary(&dir).exists());

        let elsewhere = root.path().join("elsewhere");
        let error =
            publish_project_runtime(&backend.state, &backend.app, &elsewhere, &[], &prepared)
                .unwrap_err();
        assert!(error.contains("Another project opened"), "{error}");

        let stale = PreparedRuntime {
            binary: built,
            identity: "source:old".into(),
        };
        let error =
            publish_project_runtime(&backend.state, &backend.app, &dir, &[], &stale).unwrap_err();
        assert!(error.contains("engine changed"), "{error}");

        let binary =
            publish_project_runtime(&backend.state, &backend.app, &dir, &[], &prepared).unwrap();
        assert!(binary.exists());
    }
}

#[cfg(test)]
mod isolation_tests {
    use super::*;
    use blockloom_core::components::ActorComponent;
    use blockloom_core::project::Actor;
    use blockloom_core::scene::{Mode, Visual};

    fn project(script: bool) -> Project {
        let mut project = Project::starter("Demo", Mode::TwoD);
        let mut actor = Actor::new(
            "Ball",
            Visual::Circle {
                color: "#FFFFFF".to_string(),
                radius: 10.0,
            },
        );
        if script {
            actor.components.insert(ActorComponent::Script {
                path: "assets/scripts/ball.rs".to_string(),
            });
        }
        project.scenes[0].actors.push(actor);
        project
    }

    #[test]
    fn only_a_scripted_project_needs_its_own_process() {
        assert!(has_scripts(&project(true)));
        assert!(!has_scripts(&project(false)));
    }
}

//! Local layout review. Applying always creates a fresh ordinary project.
mod storage;

use super::{close_open_project, emit, lock, sync_ide};
use crate::AppHandle;
use crate::state::{AppState, OpenProject, SharedState};
use blockloom_core::{
    layout::{self, Issue, Spec},
    library,
    project::Project,
    scene::Mode,
    sync,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
};
use storage::Snapshot;

#[derive(Default)]
pub(crate) struct Review {
    adopted: Option<String>,
    request: String,
    caller: Option<String>,
    worker: Weak<AtomicBool>,
    pending: Option<Box<Prepared>>,
}

impl Review {
    pub(super) fn before_save(&self, open: &OpenProject, session: &str) -> Result<(), String> {
        if self.adopted.is_some() && storage::pending(&open.dir)? {
            let ours = sync::read_lock(&open.dir)
                .is_some_and(|l| l.session == session && l.pid == sync::own_pid());
            if !open.owns_lock
                || !ours
                || open.attached
                || open.tracker.coedit.is_some()
                || open.loaded_revision() != sync::read_revision(&open.dir)
            {
                return Err("Interrupted layout edit: reopen the project as the sole owner".into());
            }
            recover(&open.dir, session)?;
        }
        Ok(())
    }

    pub(crate) fn clear(&mut self) {
        self.adopted = None;
        self.discard_preview();
    }

    fn discard_preview(&mut self) {
        if let Some(active) = self.worker.upgrade() {
            active.store(true, Ordering::Release);
        }
        self.request.clear();
        self.caller = None;
        self.pending = None;
    }
}

struct Prepared {
    token: String,
    stamp: Stamp,
    before: Project,
    destination: PathBuf,
    snapshot: Snapshot,
    undo: Vec<u8>,
    expected: String,
}

#[derive(Default, Serialize, PartialEq)]
struct Stamp {
    path: Option<PathBuf>,
    revision: u64,
    generation: u64,
    digest: String,
    observation: String,
}

struct Source {
    stamp: Stamp,
    snapshot: Option<Snapshot>,
    project: Option<Project>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    expected_project: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Proposal {
    request_id: Option<String>,
    expected_project: Option<String>,
    expected_revision: Option<u64>,
    source_fingerprint: Option<String>,
    spec: Option<Spec>,
    name: Option<String>,
    location: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Cancellation {
    token: Option<String>,
    request_id: Option<String>,
}

fn parse<T: DeserializeOwned>(args: Value) -> Result<T, String> {
    if !args.is_object() {
        return Err("Invalid layout request: use a named argument object".into());
    }
    serde_json::from_value(args).map_err(|e| {
        format!("Invalid layout request ({e}): check the fields against layout-status")
    })
}

fn stale() -> String {
    "This preview expired: review the current project again".into()
}

fn check_access(s: &AppState, open: &OpenProject) -> Result<(), String> {
    check_exclusive(s, open)?;
    if open.loaded_revision() == 0 {
        return Err("The project changed on disk: review the changes and reopen it".into());
    }
    Ok(())
}

pub(super) fn check_exclusive(s: &AppState, open: &OpenProject) -> Result<(), String> {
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
    if sync::read_revision(&open.dir) != open.loaded_revision() {
        return Err("The project changed on disk: review the changes and reopen it".into());
    }
    Ok(())
}

fn check_owner(s: &AppState, open: &OpenProject) -> Result<(), String> {
    check_access(s, open)?;
    if open.dirty.load(Ordering::SeqCst) || !open.tracker.unsaved.is_empty() {
        return Err("There are unsaved changes: save them before reviewing the layout".into());
    }
    Ok(())
}

impl crate::Backend {
    /// Finish only the editor's already scheduled save before opening a layout dialog.
    pub fn finish_layout_edits(&self, expected: &str) -> Result<(), String> {
        let mut state = lock(&self.state)?;
        if let Some(open) = &state.open
            && open.save_due.is_some()
            && open.dir.to_string_lossy() == expected
            && open.dir.join(storage::SIDECAR).is_file()
        {
            check_access(&state, open)?;
            super::save_open(&mut state)?;
            emit(&self.app, &mut state);
        }
        Ok(())
    }
}

fn checked_project<'a>(
    s: &'a AppState,
    expected: Option<&str>,
) -> Result<Option<&'a OpenProject>, String> {
    if s.running || s.paused || s.interface_edit.is_some() || !s.invalid_field_buffers.is_empty() {
        return Err("The project is busy: stop Play and finish current edits first".into());
    }
    if expected.is_some_and(|value| {
        s.project_dir()
            .map(|p| p.to_string_lossy())
            .unwrap_or_default()
            != value
    }) {
        return Err(stale());
    }
    if let Some(open) = &s.open {
        if !open.dir.join(storage::SIDECAR).is_file() {
            return Err(
                "This project has no layout contract: start a new layout from Projects".into(),
            );
        }
        check_owner(s, open)?;
        if storage::pending(&open.dir)? {
            return Err(
                "Interrupted layout edit: save or reopen the project before reviewing it".into(),
            );
        }
    }
    Ok(s.open.as_ref())
}

fn capture(s: &AppState, expected: Option<&str>) -> Result<Source, String> {
    freeze(checked_project(s, expected)?).map_err(|e| e.to_string())
}

fn freeze(project: Option<&OpenProject>) -> Result<Source, Issue> {
    let Some(open) = project else {
        return Ok(Source {
            stamp: Stamp::default(),
            project: None,
            snapshot: None,
        });
    };
    let snapshot = storage::capture(&open.dir, &open.project)
        .map_err(|message| Issue::unknown("Project files", message))?;
    let observation = storage::observation(&open.dir, &snapshot.files)
        .map_err(|message| Issue::unknown("Project files", message))?;
    Ok(Source {
        stamp: Stamp {
            path: Some(open.dir.clone()),
            revision: open.loaded_revision(),
            generation: open.tracker.generation,
            digest: storage::digest(&snapshot.files),
            observation,
        },
        project: Some(open.project.clone()),
        snapshot: Some(snapshot),
    })
}

impl Source {
    fn next(&self) -> Result<Spec, String> {
        let Some(input) = &self.snapshot else {
            return Ok(Spec::default());
        };
        let Some(record) = &input.archive.record else {
            return Err("Layout creation was undone: redo it or start again from Projects".into());
        };
        let mut spec = record.spec.clone();
        for room in &mut spec.rooms {
            if let Some(resolved) = record.resolved.rooms.iter().find(|r| r.id == room.id) {
                room.cell = resolved.cell;
            }
        }
        spec.links.clone_from(&record.resolved.links);
        spec.arrange = false;
        if let Some(intent) = &mut spec.intent {
            intent.shortcuts.clear();
        }
        spec.revision = spec
            .revision
            .checked_add(1)
            .ok_or("Layout revision is exhausted: start a new project")?;
        Ok(spec)
    }

    fn name(&self) -> String {
        let proposed = self
            .project
            .as_ref()
            .map(|p| format!("{} copy", p.name))
            .unwrap_or_else(|| "Garden path".to_string());
        storage::destination(self.stamp.path.as_deref(), None, &proposed)
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or(proposed)
    }
}

pub(crate) fn status(state: &SharedState, args: Value) -> Result<Value, String> {
    let request: Request = parse(args)?;
    let source = capture(&*lock(state)?, request.expected_project.as_deref())?;
    let archive = source.snapshot.as_ref().map(|s| &s.archive);
    Ok(json!({
        "name": source.name(),
        "source": source.stamp.path.as_deref().unwrap_or_else(|| std::path::Path::new("")),
        "revision": source.stamp.revision,
        "sourceFingerprint": source.stamp.digest,
        "spec": source.next()?,
        "resolved": archive.and_then(|a| a.record.as_ref()).map(|r| &r.resolved),
        "operation": archive.map(|a| &a.operation),
    }))
}

fn rejected(issue: Issue) -> Value {
    json!({"token":null, "destination":null, "report":null, "issue":issue})
}

pub(crate) fn analyze(state: &SharedState, args: Value) -> Result<Value, String> {
    let request: Request = parse(args)?;
    let source = match freeze(checked_project(
        &*lock(state)?,
        request.expected_project.as_deref(),
    )?) {
        Ok(source) => source,
        Err(issue) => return Ok(rejected(issue)),
    };
    let Some(input) = &source.snapshot else {
        return Err("No layout is open: open a generated project first".into());
    };
    let record = input
        .archive
        .record
        .as_ref()
        .ok_or("Layout creation was undone: redo it before checking")?;
    let dir = storage::scratch()?;
    input.stage(dir.path())?;
    let result = layout::verify(source.project.as_ref().unwrap(), dir.path(), record);
    if capture(&*lock(state)?, None)?.stamp != source.stamp {
        return Err(stale());
    }
    Ok(match result {
        Ok(report) => json!({"report":report,"issue":null}),
        Err(issue) => rejected(issue),
    })
}

pub(crate) fn preview(state: &SharedState, args: Value) -> Result<Value, String> {
    let operation = sync::new_session();
    let cancelled = Arc::new(AtomicBool::new(false));
    let (source, request) = {
        let mut s = lock(state)?;
        if s.layout.worker.strong_count() > 0 {
            return Err("A layout preview is still finishing: try again in a moment".into());
        }
        s.layout.discard_preview();
        if args.get("spec").is_some_and(|spec| !spec.is_object()) {
            return Err("Invalid specification: provide the object from layout-status".into());
        }
        let request: Proposal = parse(args)?;
        if request.request_id.as_ref().is_some_and(|id| {
            id.is_empty()
                || id.len() > 64
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        }) {
            return Err(
                "Invalid request ID: use up to 64 letters, digits, underscores or hyphens".into(),
            );
        }
        s.layout.worker = Arc::downgrade(&cancelled);
        s.layout.caller.clone_from(&request.request_id);
        s.layout.request.clone_from(&operation);
        let source = match freeze(checked_project(&s, request.expected_project.as_deref())?) {
            Ok(source) => source,
            Err(issue) => return Ok(rejected(issue)),
        };
        if source.project.is_some()
            && request.spec.is_some()
            && request.source_fingerprint.is_none()
        {
            return Err("Missing source fingerprint: use sourceFingerprint from layout-status with this spec".into());
        }
        if request
            .expected_revision
            .is_some_and(|rev| rev != source.stamp.revision)
            || request
                .source_fingerprint
                .as_ref()
                .is_some_and(|digest| digest != &source.stamp.digest)
        {
            return Err(stale());
        }
        (source, request)
    };
    let next = source.next()?;
    let spec = request.spec.unwrap_or_else(|| next.clone());
    if spec.revision != next.revision || (source.project.is_some() && spec.id != next.id) {
        return Err(stale());
    }
    let name = request
        .name
        .unwrap_or_else(|| source.name())
        .trim()
        .to_owned();
    let destination = storage::destination(source.stamp.path.as_deref(), request.location, &name)?;
    let mut before = source.project.unwrap_or_else(|| {
        let mut p = Project::starter(&name, Mode::TwoD);
        p.actors.clear();
        p
    });
    // The copy gets separate player saves. Scene and actor identities survive.
    before.id = sync::new_session();
    before.name = name;
    let dir = storage::scratch()?;
    if let Some(input) = &source.snapshot {
        input.stage(dir.path())?;
    }
    let base = source
        .snapshot
        .as_ref()
        .and_then(|s| s.archive.record.as_ref());
    let candidate = match layout::preview_cancellable(&before, dir.path(), &spec, base, &cancelled)
    {
        Ok(c) => c,
        Err(issue) => return Ok(rejected(issue)),
    };
    if cancelled.load(Ordering::Acquire) {
        return Ok(rejected(Issue::unknown(
            "Preview",
            "Preview cancelled: request another preview to continue",
        )));
    }
    let (snapshot, undo) = storage::bake(
        dir.path(),
        source.snapshot,
        &candidate,
        operation.clone(),
        source.stamp.digest.clone(),
    )?;
    let digest = storage::digest(&snapshot.files);
    let fingerprint = serde_json::to_vec(&(
        "layout-copy",
        &operation,
        &source.stamp,
        &destination,
        &digest,
    ))
    .map_err(|e| e.to_string())?;
    let token = format!("layout-{:x}", Sha256::digest(fingerprint));
    let result = json!({
        "token":token, "destination":destination, "operation":operation,
        "report":candidate.report, "issue":null,
        "files":snapshot.files.keys().collect::<Vec<_>>(),
        "fingerprint":digest, "revision":source.stamp.revision,
    });
    let mut s = lock(state)?;
    if s.layout.request != operation || capture(&s, None)?.stamp != source.stamp {
        return Err(stale());
    }
    s.layout.pending = Some(Box::new(Prepared {
        token,
        stamp: source.stamp,
        before,
        destination,
        snapshot,
        undo,
        expected: candidate.report.digest,
    }));
    Ok(result)
}

pub(crate) fn cancel(state: &SharedState, args: Value) -> Result<Value, String> {
    let request: Cancellation = parse(args)?;
    let mut s = lock(state)?;
    let matches = match (request.token, request.request_id) {
        (Some(token), None) => s.layout.pending.as_ref().is_some_and(|p| p.token == token),
        (None, Some(id)) => {
            s.layout.caller.as_ref() == Some(&id)
                && (s.layout.worker.strong_count() > 0 || s.layout.pending.is_some())
        }
        _ => return Err("Ambiguous cancellation: supply a preview token or request ID".into()),
    };
    if matches {
        s.layout.discard_preview();
    }
    Ok(Value::Bool(matches))
}

pub(crate) fn apply(state: &SharedState, app: &AppHandle, args: Value) -> Result<Value, String> {
    let approval: Approval = parse(args)?;
    let mut s = lock(state)?;
    if s.layout
        .pending
        .as_ref()
        .is_none_or(|p| p.token != approval.token)
    {
        return Err(stale());
    }
    let prepared = *s.layout.pending.take().unwrap();
    if capture(&s, None)?.stamp != prepared.stamp {
        return Err(stale());
    }
    let dir = prepared.destination;
    let inverse = Inverse::new(&prepared.before, prepared.undo, &prepared.snapshot)?;
    let actual = storage::publish(
        &dir,
        &prepared.snapshot,
        &prepared.expected,
        &s.session_id,
        || {
            if capture(&s, None)?.stamp != prepared.stamp {
                return Err(stale());
            }
            Ok(())
        },
    )?;

    // Publication won. The clean source is never saved as part of switching.
    close_open_project(&mut s, false)?;
    s.layout.adopted = Some(prepared.snapshot.archive.operation.clone());
    blockloom_core::hub::bind_new_project(&dir);
    library::remember(&dir);
    let mut open = OpenProject::new(prepared.before, dir.clone(), 1, true, false);
    open.tracker.checkpoint(&open.project, None);
    open.project = actual;
    open.tracker.commit(&open.project);
    open.tracker.history.link_layout(inverse);
    open.tracker.unsaved = Default::default();
    s.selected_actor = prepared
        .snapshot
        .archive
        .record
        .as_ref()
        .and_then(|r| r.ids.get("player"))
        .cloned();
    s.open = Some(open);
    s.workbench_rehearsal = None;
    s.workbench_status = None;
    s.library = library::list();
    sync_ide(&dir);
    emit(app, &mut s);
    Ok(json!({"path":dir,"operation":prepared.snapshot.archive.operation}))
}

pub(crate) use storage::{Inverse, recover};

pub(super) fn history_step(s: &AppState, back: bool) -> Result<Option<u64>, String> {
    let Some(open) = &s.open else { return Ok(None) };
    let Some((change, inverse)) = open.tracker.history.layout_step(back) else {
        return Ok(None);
    };
    let current = capture(s, None)?.snapshot.ok_or_else(stale)?;
    if s.layout.adopted.as_ref() != Some(&current.archive.operation) {
        return Err("The layout was reloaded or changed owners: open the original project to keep working on it".into());
    }
    let mut next = open.project.clone();
    change.apply(&mut next, !back);
    inverse
        .save(&open.dir, current, &next, back, || check_owner(s, open))
        .map(Some)
}

//! Review and adopt one immutable family snapshot. Projects stay independent.
use super::{close_open_project, emit, lock, owner_lock, reindex, review, sync_ide};
use crate::{
    AppHandle,
    state::{AppState, OpenProject, SharedState},
};
use blockloom_core::{
    creature_kit::{
        Rig,
        family::{self, Family},
        history::{self, Base},
    },
    library,
    pack::GamePack,
    project, sync,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

pub(crate) struct Review {
    id: String,
    source: Option<(PathBuf, Base)>,
    original: Family,
    ready: Option<Preview>,
}

struct Preview {
    family: Family,
    draft: TempDir,
    token: String,
    destination: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    expected_project: Option<String>,
    review: Option<String>,
    family: Option<Family>,
    token: Option<String>,
}

fn stale() -> String {
    "Family review expired: reopen Creature kit and review the current project".into()
}

fn current(s: &AppState) -> Result<Option<&Path>, String> {
    if s.running || s.paused || s.interface_edit.is_some() || !s.invalid_field_buffers.is_empty() {
        return Err("Project busy: stop Play and finish your edits".into());
    }
    if let Some(open) = &s.open {
        review::check_owner(s, open)?;
    }
    Ok(s.project_dir())
}

impl Review {
    fn load(s: &AppState, expected: Option<String>) -> Result<Self, String> {
        let dir = current(s)?;
        if expected
            .is_some_and(|wanted| dir.map(Path::to_string_lossy).unwrap_or_default() != wanted)
        {
            return Err(stale());
        }
        let (source, original) = if let Some(dir) = dir {
            let recipe = dir.join("recipe.json");
            if !recipe.is_file() {
                return Err(
                    "No creature recipe here: choose Creature kit in Projects to start a family"
                        .into(),
                );
            }
            let base = Base::read(&recipe).map_err(|e| e.to_string())?;
            let original:Family=serde_json::from_slice(&fs::read(&recipe).map_err(|e|e.to_string())?)
                .map_err(|e|format!("Incompatible family ({e}): keep playing this project or start a new family in Projects"))?;
            let rig: Rig =
                serde_json::from_slice(&fs::read(dir.join("rig.json")).map_err(|e| e.to_string())?)
                    .map_err(|e| format!("Invalid rig ({e}): restore the binding manifest"))?;
            family::review_project(&original, &project::read_project_dir(dir)?, &rig)?;
            base.check().map_err(|e| e.to_string())?;
            (Some((dir.to_owned(), base)), original)
        } else {
            (None, Family::blank())
        };
        Ok(Self {
            id: sync::new_session(),
            source,
            original,
            ready: None,
        })
    }

    fn check(&self, s: &AppState) -> Result<(), String> {
        if current(s)? != self.source.as_ref().map(|(path, _)| path.as_path()) {
            return Err(stale());
        }
        if let Some((_, base)) = &self.source {
            base.check().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn preview(&self, family: Family) -> Result<Preview, String> {
        if family.key != self.original.key || family.next < self.original.next {
            return Err("Family identity changed: start a new one in Projects or keep the original part IDs".into());
        }
        let (game, rig) = family::build(&family)?;
        let draft = tempfile::tempdir().map_err(|e| e.to_string())?;
        let path = draft.path();
        fs::write(
            path.join("recipe.json"),
            serde_json::to_vec_pretty(&family).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        GamePack::new(game).write(&path.join("game.pack"))?;
        let base = self.source.as_ref().map(|(_, b)| b.clone());
        let token = history::freeze(
            path,
            base,
            &serde_json::to_string_pretty(&rig).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let destination =
            project::unused_project_dir(&project::default_projects_dir(), &family.name);
        Ok(Preview {
            family,
            draft,
            token,
            destination,
        })
    }
}

impl Preview {
    fn publish(self, r: &Review, s: &mut AppState, app: &AppHandle) -> Result<Value, String> {
        let dir = self.destination;
        let parent = dir.parent().ok_or_else(stale)?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let stage = tempfile::tempdir_in(parent).map_err(|e| e.to_string())?;
        let frozen = history::stage(self.draft.path(), &self.token, &stage.path().join("copy"))
            .map_err(|e| e.to_string())?;
        let actual = project::read_project_dir(&frozen)?;
        let rig: Rig =
            serde_json::from_slice(&fs::read(frozen.join("rig.json")).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        family::review_project(&self.family, &actual, &rig)?;
        sync::write_lock(&frozen, &owner_lock(&s.session_id))?;
        r.check(s)?;
        review::publish_new(&frozen, &dir).map_err(|e| {
            format!(
                "Cannot create {} ({e}): review another destination",
                dir.display()
            )
        })?;
        close_open_project(s, false)?;
        reindex(&dir);
        blockloom_core::hub::bind_new_project(&dir);
        library::remember(&dir);
        let revision = sync::read_revision(&dir);
        s.open = Some(OpenProject::new(actual, dir.clone(), revision, true, false));
        s.workbench_rehearsal = None;
        s.workbench_status = None;
        s.library = library::list();
        sync_ide(&dir);
        emit(app, s);
        Ok(json!({"path":dir,"revision":revision}))
    }
}

pub(crate) fn dispatch(
    state: &SharedState,
    app: &AppHandle,
    cmd: &str,
    args: Value,
) -> Result<Value, String> {
    let request: Request = serde_json::from_value(args)
        .map_err(|e| format!("Invalid family request ({e}): check the recipe fields"))?;
    let mut s = lock(state)?;
    if cmd == "creature_status" {
        let r = Review::load(&s, request.expected_project)?;
        let response = json!({"family":r.original,"review":r.id,"copy":r.source.is_some()});
        s.creature_review = Some(Box::new(r));
        return Ok(response);
    }
    let r = s
        .creature_review
        .as_ref()
        .filter(|r| Some(&r.id) == request.review.as_ref())
        .ok_or_else(stale)?;
    if cmd == "creature_cancel" {
        s.creature_review = None;
        return Ok(Value::Null);
    }
    r.check(&s)?;
    let family = request.family.ok_or_else(stale)?;
    if cmd == "creature_preview" {
        let r = s.creature_review.as_mut().unwrap();
        r.ready = None;
        let preview = r.preview(family)?;
        let response = json!({"token":preview.token,"path":preview.destination});
        r.ready = Some(preview);
        return Ok(response);
    }
    let p = s
        .creature_review
        .as_mut()
        .unwrap()
        .ready
        .take()
        .ok_or_else(stale)?;
    if Some(p.token.as_str()) != request.token.as_deref() || p.family != family {
        return Err(stale());
    }
    let review = s.creature_review.take().unwrap();
    p.publish(&review, &mut s, app)
}

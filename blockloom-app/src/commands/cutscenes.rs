//! Cutscene commands: write and remove a scene's reels, and show the open one
//! in the scene view.

use super::{auto_save, emit, lock, push_undo, sync_runtime};
use crate::AppHandle;
use crate::state::{AppState, SharedState};
use blockloom_core::cinematic::Cutscene;
use blockloom_protocol::{CutsceneView, EditorMessage};

const NO_PROJECT: &str = "No project is open: open or create one on the Dashboard";

/// Adds a reel to the open scene, or replaces the one called `name`. Answers
/// the name it is kept under.
pub(crate) fn set_cutscene(
    state: &SharedState,
    app: &AppHandle,
    name: Option<String>,
    cutscene: Cutscene,
) -> Result<String, String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    let project = s.project_mut().ok_or(NO_PROJECT)?;
    let kept = project.set_cutscene(name.as_deref(), cutscene)?;
    // The scene view goes on showing a reel that was renamed.
    let open = s.open.as_mut().and_then(|open| open.cutscene_view.as_mut());
    if let (Some(view), Some(name)) = (open, &name)
        && view.name.eq_ignore_ascii_case(name.trim())
    {
        view.name.clone_from(&kept);
    }
    finish(&mut s, app);
    Ok(kept)
}

pub(crate) fn remove_cutscene(
    state: &SharedState,
    app: &AppHandle,
    name: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    push_undo(&mut s);
    s.project_mut().ok_or(NO_PROJECT)?.remove_cutscene(&name)?;
    finish(&mut s, app);
    Ok(())
}

fn finish(s: &mut AppState, app: &AppHandle) {
    auto_save(s);
    sync_runtime(s);
    send_view(s);
    emit(app, s);
}

/// Shows a reel in the scene view while nothing runs, or stops showing one.
/// Not part of the project, and never undone.
pub(crate) fn show_cutscene(state: &SharedState, view: Option<CutsceneView>) -> Result<(), String> {
    let mut s = lock(state)?;
    s.open.as_mut().ok_or(NO_PROJECT)?.cutscene_view = view;
    if !send_view(&mut s) {
        s.runtime = None;
    }
    Ok(())
}

/// Tells the world which reel is open. `false` means the link is gone.
pub(crate) fn send_view(s: &mut AppState) -> bool {
    let view = s.open.as_ref().and_then(|open| open.cutscene_view.clone());
    if view.is_none() {
        s.scene_camera = None;
    }
    match s.runtime.as_mut() {
        Some(runtime) => runtime.send(&EditorMessage::Cutscene { view }),
        None => true,
    }
}

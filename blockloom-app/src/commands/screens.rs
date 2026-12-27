//! Screen commands: make, read and write `.blockui` files, and list them
//! on the open scene or the whole game.

use super::{auto_save, emit, lock, project_dir, push_undo, reindex, runtime_stale, sync_runtime};
use crate::AppHandle;
use crate::state::{AppState, SharedState};
use blockloom_core::assets;
use blockloom_core::ui::{STYLE_EXTENSION, STYLE_VERSION, UiStyleFile, UiTheme};
use blockloom_core::ui_layers::{self as layers, UiLayer};
use blockloom_core::ui_space::UiSpace;
use blockloom_core::ui_tree::UiScreen;
use std::collections::BTreeMap;
use std::path::Path;

fn checked_path(path: &str) -> Result<String, String> {
    let path = assets::normalize(path).ok_or("That isn't a path in this project")?;
    if !layers::is_screen(&path) {
        return Err(format!("A screen's file ends in .{}", layers::EXTENSION));
    }
    Ok(path)
}

fn new_screen_path(dir: &Path, name: &str) -> String {
    free_path(dir, name, layers::EXTENSION)
}

/// An unused `assets/ui/<name>.<ext>`.
fn free_path(dir: &Path, name: &str, ext: &str) -> String {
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
        "" => "Screen",
        stem => stem,
    };
    (1..)
        .map(|n| match n {
            1 => format!("assets/ui/{stem}.{ext}"),
            n => format!("assets/ui/{stem} {n}.{ext}"),
        })
        .find(|path| !dir.join(path).exists())
        .expect("an unused name always exists")
}

/// Which list a layer command edits: the open scene's or the game's.
fn list<'a>(s: &'a mut AppState, scope: Option<&str>) -> Result<&'a mut Vec<UiLayer>, String> {
    let project = s
        .project_mut()
        .ok_or("No project is open: open or create one on the Dashboard")?;
    match scope.unwrap_or("scene") {
        "scene" => Ok(&mut project.world.screens),
        "game" => Ok(&mut project.settings.screens),
        other => Err(format!(
            "A screen layer is on the scene or the game, not \"{other}\""
        )),
    }
}

/// The world draws the file afresh: it isn't part of the document, so a
/// patch wouldn't carry it.
fn redraw(s: &mut AppState) {
    runtime_stale(s);
    sync_runtime(s);
}

/// `create-screen`: writes a new `.blockui` and answers its path. With
/// `fromInterface`, the open scene's own interface moves into it and the
/// scene draws the file instead.
pub(crate) fn create_screen(
    state: &SharedState,
    app: &AppHandle,
    path: Option<String>,
    name: Option<String>,
    from_interface: bool,
) -> Result<String, String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let path = match path.filter(|p| !p.trim().is_empty()) {
        Some(path) => checked_path(&path)?,
        None => new_screen_path(&dir, name.as_deref().unwrap_or("Screen")),
    };
    if dir.join(&path).exists() {
        return Err(format!("{path} already exists"));
    }
    let project = s
        .project()
        .ok_or("No project is open: open or create one on the Dashboard")?;
    let screen = if from_interface {
        project.world.interface.clone()
    } else {
        UiScreen::default()
    };
    screen.lower()?;
    layers::write(&dir, &path, &screen)?;
    reindex(&dir);
    if from_interface {
        push_undo(&mut s);
        let project = s
            .project_mut()
            .ok_or("No project is open: open or create one on the Dashboard")?;
        project.world.interface = Default::default();
        project.world.screens.retain(|l| l.screen != path);
        project.world.screens.insert(0, UiLayer::new(path.clone()));
        auto_save(&mut s);
        sync_runtime(&mut s);
    }
    emit(app, &mut s);
    Ok(path)
}

/// `read-screen`: a `.blockui` file's tree.
pub(crate) fn read_screen(state: &SharedState, path: String) -> Result<UiScreen, String> {
    let s = lock(state)?;
    let dir = project_dir(&s)?;
    layers::read(&dir, &checked_path(&path)?)
}

/// `write-screen`: replaces a `.blockui` file's tree, refusing one the
/// runtime can't draw. Every scene that lists it redraws.
pub(crate) fn write_screen(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    screen: UiScreen,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let path = checked_path(&path)?;
    screen.lower()?;
    layers::write(&dir, &path, &screen)?;
    reindex(&dir);
    redraw(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// `add-screen-layer`: draws a screen over the open scene (`scope=scene`)
/// or every scene (`scope=game`). Listing it again only moves it to the top
/// and sets `open` and `inputs`. `space` puts it on a panel in a 3D world;
/// left out, the screen stays where it was drawn.
pub(crate) fn add_screen_layer(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    scope: Option<String>,
    open: Option<bool>,
    inputs: Option<BTreeMap<String, serde_json::Value>>,
    space: Option<UiSpace>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let dir = project_dir(&s)?;
    let path = checked_path(&path)?;
    let inputs = inputs.unwrap_or_default();
    layers::read(&dir, &path)?.lower_with(&inputs)?;
    push_undo(&mut s);
    let list = list(&mut s, scope.as_deref())?;
    let space = space.or_else(|| {
        let old = list.iter().find(|l| l.screen == path)?;
        Some(old.space.clone())
    });
    list.retain(|l| l.screen != path);
    list.push(UiLayer {
        open: open.unwrap_or(true),
        inputs,
        space: space.unwrap_or_default(),
        ..UiLayer::new(path)
    });
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// How a screen is selected where an actor's id goes.
pub(crate) fn selection(path: &str) -> String {
    format!("{}{path}", blockloom_protocol::SCREEN_SELECTION)
}

/// `select-screen`: selects a screen the open scene draws, to place it in the
/// scene view.
pub(crate) fn select_screen(
    state: &SharedState,
    app: &AppHandle,
    path: String,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let path = checked_path(&path)?;
    let was = s.selected_actor.replace(selection(&path));
    if s.screen_selected().is_none() {
        s.selected_actor = was;
        return Err(format!("{path} isn't drawn in this scene: add it first"));
    }
    s.end_session();
    super::send_selection(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// The place of the screen `path`, on the scene or else on the game.
fn place_of<'a>(s: &'a mut AppState, path: &str) -> Option<&'a mut UiSpace> {
    let (scene, settings) = s.project_mut()?.active_scene_and_settings();
    let layers = scene.world.screens.iter_mut();
    layers
        .chain(&mut settings.screens)
        .find(|layer| layer.screen == path)
        .map(|layer| &mut layer.space)
}

/// `place-screen`: where a screen the open scene draws stands.
pub(crate) fn place_screen(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    space: UiSpace,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let path = checked_path(&path)?;
    if place_of(&mut s, &path).is_none() {
        return Err(format!("{path} isn't drawn in this scene: add it first"));
    }
    put(&mut s, &path, space);
    emit(app, &mut s);
    Ok(())
}

/// A scene view drag moved a screen, as one undo step.
pub(crate) fn place_from_view(s: &mut AppState, path: &str, space: UiSpace) {
    if !s.running && place_of(s, path).is_some() {
        put(s, path, space);
        s.selected_actor = Some(selection(path));
    }
}

fn put(s: &mut AppState, path: &str, space: UiSpace) {
    push_undo(s);
    if let Some(place) = place_of(s, path) {
        *place = space;
    }
    auto_save(s);
    sync_runtime(s);
}

/// `remove-screen-layer`: stops drawing a screen; the file stays.
pub(crate) fn remove_screen_layer(
    state: &SharedState,
    app: &AppHandle,
    path: String,
    scope: Option<String>,
) -> Result<(), String> {
    let mut s = lock(state)?;
    let path = checked_path(&path)?;
    if !list(&mut s, scope.as_deref())?
        .iter()
        .any(|l| l.screen == path)
    {
        return Err(format!("{path} isn't drawn there"));
    }
    push_undo(&mut s);
    list(&mut s, scope.as_deref())?.retain(|l| l.screen != path);
    auto_save(&mut s);
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(())
}

/// `create-style`: writes a starter `.blockstyle` over a built-in theme and
/// answers its path. Nothing uses it until a screen lists it or it becomes
/// the game's theme (`set-property target=settings path=style`).
pub(crate) fn create_style(
    state: &SharedState,
    path: Option<String>,
    name: Option<String>,
    base: Option<UiTheme>,
) -> Result<String, String> {
    let s = lock(state)?;
    let dir = project_dir(&s)?;
    let path = match path.filter(|p| !p.trim().is_empty()) {
        Some(path) => {
            let path = assets::normalize(&path).ok_or("That isn't a path in this project")?;
            if !path.ends_with(&format!(".{STYLE_EXTENSION}")) {
                return Err(format!("A theme's file ends in .{STYLE_EXTENSION}"));
            }
            path
        }
        None => free_path(&dir, name.as_deref().unwrap_or("Theme"), STYLE_EXTENSION),
    };
    let full = assets::resolve(&dir, &path).ok_or("That isn't a path in this project")?;
    if full.exists() {
        return Err(format!("{path} already exists"));
    }
    let file = UiStyleFile {
        version: STYLE_VERSION,
        base: base.unwrap_or_default(),
        ..UiStyleFile::default()
    };
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    blockloom_core::files::write_atomic(&full, json)?;
    reindex(&dir);
    Ok(path)
}

//! Curated tool implementations. These run inside the desktop editor against
//! the live backend, so the editor stays the only authority over the project.

use super::{Settings, skills, studio_id_for};
use crate::Backend;
use crate::commands::BatchEnd;
use crate::shell;
use crate::state::{AppState, OpenProject};
use blockloom_core::project::{Actor, Project, Scene};
use blockloom_core::scene::Mode;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::sync::atomic::Ordering;

const MAX_TEXT: usize = 4 * 1024 * 1024;

pub(super) fn studio_info_locked(s: &AppState, settings: &Settings) -> Value {
    let open = s.open.as_ref();
    let state = if s.running {
        if s.paused { "paused" } else { "playing" }
    } else if open.is_some() {
        "editing"
    } else {
        "dashboard"
    };
    json!({
        "studio_id": studio_id_for(s),
        "name": open.map(|o| o.project.name.clone()).unwrap_or_else(|| "Blockloom".into()),
        "project_id": open.map(|o| o.project.id.clone()),
        "project_name": open.map(|o| o.project.name.clone()),
        "project_path": open.map(|o| o.dir.to_string_lossy().into_owned()),
        "revision": open.map(|o| o.loaded_revision()),
        "dimension": open.map(|o| mode_name(o.project.world.mode)),
        "state": state,
        "selected_actor": s.actor_id(),
        "access": settings.access.key(),
        "access_label": settings.access.label(),
        "version": env!("CARGO_PKG_VERSION"),
    })
}

pub(super) fn studio_info(backend: &Backend, settings: &Settings) -> Result<Value, String> {
    let s = lock(backend)?;
    Ok(studio_info_locked(&s, settings))
}

fn lock(backend: &Backend) -> Result<MutexGuard<'_, AppState>, String> {
    backend.state.lock().map_err(|e| e.to_string())
}

fn mode_name(mode: Mode) -> &'static str {
    if mode.is_3d() { "ThreeD" } else { "TwoD" }
}

fn project_dir(s: &AppState) -> Result<PathBuf, String> {
    s.open.as_ref().map(|open| open.dir.clone()).ok_or_else(|| {
        "No project is open: open one with open_project or in Blockloom.".to_string()
    })
}

fn opt_str(args: &Value, name: &str) -> Result<Option<String>, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("invalid argument '{name}': expected a string.")),
    }
}

fn req_str(args: &Value, name: &str) -> Result<String, String> {
    match args.get(name) {
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(text.clone()),
        Some(Value::String(_)) => Err(format!("'{name}' is empty: provide a value.")),
        Some(_) => Err(format!("invalid argument '{name}': expected a string.")),
        None => Err(format!("Missing argument '{name}': pass it as a string.")),
    }
}

fn opt_u64(args: &Value, name: &str) -> Result<Option<u64>, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| format!("invalid argument '{name}': expected a non-negative integer.")),
    }
}

fn opt_bool(args: &Value, name: &str) -> Result<Option<bool>, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(format!(
            "invalid argument '{name}': expected true or false."
        )),
    }
}

fn check_revision(backend: &Backend, args: &Value) -> Result<(), String> {
    let Some(expected) = opt_u64(args, "expected_revision")? else {
        return Ok(());
    };
    let s = lock(backend)?;
    let current = s
        .open
        .as_ref()
        .map(OpenProject::loaded_revision)
        .ok_or_else(|| {
            "No project is open: open one with open_project or in Blockloom.".to_string()
        })?;
    if current != expected {
        return Err(format!(
            "Project is at revision {current}, not {expected}: call get_studio_state and retry with the current revision."
        ));
    }
    Ok(())
}

fn text_path(path: &str) -> Result<String, String> {
    let normal = blockloom_core::assets::normalize(path)
        .filter(|normal| normal.starts_with("assets/"))
        .ok_or_else(|| {
            format!(
                "Path \"{path}\" isn't a text asset: pass a project-relative path under assets/ such as assets/scripts/player.rs."
            )
        })?;
    if normal.ends_with(".blockscene") {
        return Err(
            "A scene is edited through scene commands, not as a text asset: use get_block_vocabulary and run_commands."
                .into(),
        );
    }
    if normal.starts_with("assets/scripts/") && !blockloom_core::script::is_valid_path(&normal) {
        return Err(format!(
            "Path \"{normal}\" isn't a valid script path: scripts live under assets/scripts with a supported script extension."
        ));
    }
    Ok(normal)
}

fn actor_in_scene<'a>(
    project: &'a Project,
    actor_id: &str,
    scene_id: Option<&str>,
) -> Result<(&'a Scene, &'a Actor), String> {
    let mut found = None;
    for scene in &project.scenes {
        if scene_id.is_some_and(|id| id != scene.id) {
            continue;
        }
        if let Some(actor) = scene.actors.iter().find(|actor| actor.id == actor_id) {
            if found.is_some() {
                return Err(format!(
                    "Actor \"{actor_id}\" appears in more than one scene: pass scene_id from search_game_tree."
                ));
            }
            found = Some((scene, actor));
        }
    }
    found.ok_or_else(|| {
        format!("Actor \"{actor_id}\" isn't in this project: call search_game_tree for actor ids.")
    })
}

fn walk_files(root: &Path, relative: &str, out: &mut Vec<String>) {
    let dir = if relative.is_empty() {
        root.to_path_buf()
    } else {
        root.join(relative)
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut names: Vec<_> = entries.filter_map(Result::ok).collect();
    names.sort_by_key(|entry| entry.file_name());
    for entry in names {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = if relative.is_empty() {
            name.clone()
        } else {
            format!("{relative}/{name}")
        };
        if entry.path().is_dir() {
            walk_files(root, &path, out);
        } else if entry.path().is_file() {
            out.push(path);
        }
    }
}

fn script_files(project_dir: &Path) -> Vec<String> {
    let mut files = Vec::new();
    walk_files(project_dir, blockloom_core::script::SCRIPTS_DIR, &mut files);
    files
}

fn attached_scripts(project: &Project) -> BTreeMap<String, Vec<String>> {
    let mut scripts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for scene in &project.scenes {
        for actor in &scene.actors {
            for path in actor.components.scripts() {
                scripts
                    .entry(path.to_string())
                    .or_default()
                    .push(actor.name.clone());
            }
        }
    }
    scripts
}

pub(super) fn call(
    backend: &Backend,
    settings: &Settings,
    tool: &str,
    args: &Value,
) -> Result<Value, String> {
    if !args.is_null() && !args.is_object() {
        return Err("Tool arguments must be a JSON object.".into());
    }
    match tool {
        "get_studio_state" => get_studio_state(backend, settings),
        "list_skills" => Ok(skills::list()),
        "get_skill" => {
            skills::get(&req_str(args, "name")?).map(|body| Value::String(body.to_string()))
        }
        "list_projects" => list_projects(backend),
        "open_project" => backend.dispatch("open_project", json!({"path": req_str(args, "path")?})),
        "create_project" => create_project(backend, args),
        "save_project" => backend.dispatch("save_project", json!({})),
        "search_game_tree" => search_game_tree(backend, args),
        "inspect_actor" => inspect_actor(backend, args),
        "read_blocks" => read_blocks(backend, args),
        "get_block_vocabulary" => backend.dispatch("block_vocabulary", json!({})),
        "get_problems" => backend.dispatch("problems", json!({})),
        "get_console_output" => console_output(backend, args),
        "script_read" => script_read(backend, args),
        "script_search" => script_search(backend, args),
        "script_grep" => script_grep(backend, args),
        "multi_edit" => multi_edit(backend, args),
        "run_commands" => run_commands(backend, args),
        "undo" => {
            let result = backend.dispatch("undo", json!({}))?;
            Ok(json!({"undone": true, "result": result}))
        }
        "redo" => {
            let result = backend.dispatch("redo", json!({}))?;
            Ok(json!({"redone": true, "result": result}))
        }
        "start_stop_play" => start_stop_play(backend, args),
        "step_play" => step_play(backend),
        "run_tests" => run_tests(backend, args),
        "preview_input" => preview_input(backend, args),
        _ => Err(format!(
            "Unknown tool \"{tool}\": call tools/list for the available tools."
        )),
    }
}

fn get_studio_state(backend: &Backend, settings: &Settings) -> Result<Value, String> {
    let s = lock(backend)?;
    let mut info = studio_info_locked(&s, settings);
    let Some(open) = &s.open else {
        info["project"] = Value::Null;
        return Ok(info);
    };
    let project = &open.project;
    let revision = open.loaded_revision();
    let disk_revision = blockloom_core::sync::read_revision(&open.dir);
    let scenes: Vec<Value> = project
        .scenes
        .iter()
        .map(|scene| {
            json!({
                "id": scene.id,
                "name": scene.name,
                "active": scene.id == project.active_scene,
                "actor_count": scene.actors.len(),
                "dimension": mode_name(scene.world.mode),
            })
        })
        .collect();
    info["project"] = json!({
        "id": project.id,
        "name": project.name,
        "path": open.dir.to_string_lossy(),
        "revision": revision,
        "disk_revision": disk_revision,
        "dirty": open.dirty.load(Ordering::SeqCst),
        "stale": disk_revision > revision,
        "owns_lock": open.owns_lock,
        "attached": open.attached,
        "dimension": mode_name(project.world.mode),
        "active_scene_id": project.active_scene,
        "default_scene_id": project.default_scene,
        "selected_actor": s.actor_id(),
        "scenes": scenes,
        "actor_count": project.scenes.iter().map(|scene| scene.actors.len()).sum::<usize>(),
        "active_actor_count": project.actors.len(),
        "can_undo": s.can_undo(),
        "can_redo": s.can_redo(),
        "running": s.running,
        "paused": s.paused,
    });
    Ok(info)
}

fn list_projects(backend: &Backend) -> Result<Value, String> {
    let _ = backend.dispatch("refresh_library", json!({}));
    let s = lock(backend)?;
    let projects: Vec<Value> = s
        .library
        .iter()
        .map(|entry| {
            json!({
                "path": entry.path.to_string_lossy(),
                "name": entry.name,
                "mode": mode_name(entry.mode),
                "available": entry.available,
                "error": entry.error,
                "opened_at": entry.opened_at,
                "in_use": blockloom_core::sync::live_owner(&entry.path, &s.session_id).is_some(),
            })
        })
        .collect();
    Ok(json!({"projects": projects}))
}

fn create_project(backend: &Backend, args: &Value) -> Result<Value, String> {
    let name = req_str(args, "name")?;
    let mut dispatch = Map::new();
    dispatch.insert("name".into(), json!(name));
    if let Some(mode) = opt_str(args, "mode")? {
        if mode != "TwoD" && mode != "ThreeD" {
            return Err("invalid argument 'mode': use TwoD or ThreeD.".into());
        }
        dispatch.insert("mode".into(), json!(mode));
    }
    if let Some(sample) = opt_str(args, "sample")? {
        dispatch.insert("sample".into(), json!(sample));
    }
    backend.dispatch("create_project", Value::Object(dispatch))
}

fn search_game_tree(backend: &Backend, args: &Value) -> Result<Value, String> {
    let query = opt_str(args, "query")?.map(|q| q.to_lowercase());
    let scene_id = opt_str(args, "scene_id")?;
    let s = lock(backend)?;
    let project = s.project().ok_or_else(|| {
        "No project is open: open one with open_project or in Blockloom.".to_string()
    })?;
    let mut actors = Vec::new();
    let mut total = 0usize;
    let mut truncated = false;
    for scene in &project.scenes {
        if scene_id.as_deref().is_some_and(|id| id != scene.id) {
            continue;
        }
        for actor in &scene.actors {
            let components: Vec<&str> = actor.components.iter().map(|c| c.name()).collect();
            let scripts: Vec<&str> = actor.components.scripts().collect();
            if let Some(query) = &query {
                let matches = actor.name.to_lowercase().contains(query)
                    || actor.id.to_lowercase().contains(query)
                    || components
                        .iter()
                        .any(|name| name.to_lowercase().contains(query))
                    || scripts
                        .iter()
                        .any(|path| path.to_lowercase().contains(query));
                if !matches {
                    continue;
                }
            }
            total += 1;
            if actors.len() >= 500 {
                truncated = true;
                continue;
            }
            let placement = actor.components.placement();
            actors.push(json!({
                "actor_id": actor.id,
                "name": actor.name,
                "scene_id": scene.id,
                "scene_name": scene.name,
                "position": placement.position,
                "rotation": placement.rotation,
                "scale": placement.scale,
                "components": components,
                "scripts": scripts,
                "strands": actor.graph.strands.len(),
                "active_scene": scene.id == project.active_scene,
            }));
        }
    }
    Ok(json!({"actors": actors, "total": total, "truncated": truncated}))
}

fn inspect_actor(backend: &Backend, args: &Value) -> Result<Value, String> {
    let actor_id = req_str(args, "actor_id")?;
    let scene_id = opt_str(args, "scene_id")?;
    let s = lock(backend)?;
    let project = s.project().ok_or_else(|| {
        "No project is open: open one with open_project or in Blockloom.".to_string()
    })?;
    let (scene, actor) = actor_in_scene(project, &actor_id, scene_id.as_deref())?;
    let placement = actor.components.placement();
    let components = serde_json::to_value(&actor.components).map_err(|e| e.to_string())?;
    let variables = serde_json::to_value(&actor.graph.variables).map_err(|e| e.to_string())?;
    let lists = serde_json::to_value(&actor.graph.lists).map_err(|e| e.to_string())?;
    let dicts = serde_json::to_value(&actor.graph.dicts).map_err(|e| e.to_string())?;
    let comments = serde_json::to_value(&actor.graph.comments).map_err(|e| e.to_string())?;
    let block_defs = serde_json::to_value(&actor.graph.block_defs).map_err(|e| e.to_string())?;
    let strands: Vec<Value> = actor
        .graph
        .strands
        .iter()
        .map(|strand| {
            let header = strand.instructions.first().and_then(|instruction| {
                serde_json::to_value(&instruction.kind)
                    .ok()
                    .and_then(|value| value.get("type").cloned())
            });
            json!({
                "id": strand.id,
                "x": strand.x,
                "y": strand.y,
                "instruction_count": strand.instructions.len(),
                "header": header,
            })
        })
        .collect();
    Ok(json!({
        "actor_id": actor.id,
        "name": actor.name,
        "scene_id": scene.id,
        "scene_name": scene.name,
        "position": placement.position,
        "rotation": placement.rotation,
        "scale": placement.scale,
        "components": components,
        "scripts": actor.components.scripts().collect::<Vec<_>>(),
        "variables": variables,
        "lists": lists,
        "dicts": dicts,
        "comments": comments,
        "block_defs": block_defs,
        "strands": strands,
    }))
}

fn read_blocks(backend: &Backend, args: &Value) -> Result<Value, String> {
    let actor_id = req_str(args, "actor_id")?;
    let scene_id = opt_str(args, "scene_id")?;
    let s = lock(backend)?;
    let project = s.project().ok_or_else(|| {
        "No project is open: open one with open_project or in Blockloom.".to_string()
    })?;
    let (scene, actor) = actor_in_scene(project, &actor_id, scene_id.as_deref())?;
    let graph = blockloom_core::wire::to_wire(&actor.graph)?;
    Ok(json!({
        "actor_id": actor.id,
        "name": actor.name,
        "scene_id": scene.id,
        "graph": graph,
    }))
}

fn console_output(backend: &Backend, args: &Value) -> Result<Value, String> {
    let limit = opt_u64(args, "limit")?.unwrap_or(50).clamp(1, 200) as usize;
    let s = lock(backend)?;
    let start = s.log.len().saturating_sub(limit);
    let lines: Vec<Value> = s.log[start..]
        .iter()
        .map(|line| serde_json::to_value(line).unwrap_or(Value::Null))
        .collect();
    Ok(json!({"total": s.log_total, "lines": lines}))
}

fn script_read(backend: &Backend, args: &Value) -> Result<Value, String> {
    let path = text_path(&req_str(args, "path")?)?;
    let text = backend.dispatch("read_text_asset", json!({"path": path}))?;
    let text = text.as_str().unwrap_or_default();
    let lines: Vec<&str> = text.split('\n').collect();
    let total = lines.len();
    let start = opt_u64(args, "start_line")?.unwrap_or(1).max(1) as usize;
    let end = opt_u64(args, "end_line")?
        .map(|value| value.max(1) as usize)
        .unwrap_or(total)
        .min(total);
    if start > total || start > end {
        return Err(format!(
            "Line range {start}-{end} is outside {path} ({total} lines): pass a valid 1-based range."
        ));
    }
    let selected = if text.is_empty() {
        String::new()
    } else {
        lines[start - 1..end].join("\n")
    };
    Ok(json!({
        "path": path,
        "first_line": start,
        "last_line": end,
        "total_lines": total,
        "text": selected,
    }))
}

fn script_search(backend: &Backend, args: &Value) -> Result<Value, String> {
    let query = req_str(args, "query")?.to_lowercase();
    let s = lock(backend)?;
    let dir = project_dir(&s)?;
    let project = s.project().ok_or_else(|| {
        "No project is open: open one with open_project or in Blockloom.".to_string()
    })?;
    let attached = attached_scripts(project);
    let mut paths: Vec<String> = script_files(&dir);
    for path in attached.keys() {
        if !paths.iter().any(|known| known == path) {
            paths.push(path.clone());
        }
    }
    let mut matches: Vec<(usize, usize, String)> = paths
        .into_iter()
        .filter_map(|path| {
            let lower = path.to_lowercase();
            let position = lower.find(&query)?;
            Some((position, path.len(), path))
        })
        .collect();
    matches.sort();
    let results: Vec<Value> = matches
        .into_iter()
        .take(10)
        .map(|(_, _, path)| {
            json!({
                "actors": attached.get(&path).cloned().unwrap_or_default(),
                "path": path,
            })
        })
        .collect();
    Ok(json!({"results": results}))
}

fn script_grep(backend: &Backend, args: &Value) -> Result<Value, String> {
    let pattern = req_str(args, "pattern")?;
    let cap = opt_u64(args, "max_results")?.unwrap_or(50).clamp(1, 200) as usize;
    let s = lock(backend)?;
    let dir = project_dir(&s)?;
    drop(s);
    let mut matches = Vec::new();
    let mut truncated = false;
    'files: for relative in script_files(&dir) {
        let Ok(text) = std::fs::read_to_string(
            blockloom_core::assets::resolve(&dir, &relative)
                .ok_or_else(|| format!("Bad script path: {relative}"))?,
        ) else {
            continue;
        };
        for (index, line) in text.lines().enumerate() {
            if line.contains(&pattern) {
                if matches.len() >= cap {
                    truncated = true;
                    break 'files;
                }
                matches.push(json!({
                    "path": relative,
                    "line": index + 1,
                    "text": line.chars().take(240).collect::<String>(),
                }));
            }
        }
    }
    Ok(json!({"matches": matches, "truncated": truncated}))
}

fn multi_edit(backend: &Backend, args: &Value) -> Result<Value, String> {
    let path = text_path(&req_str(args, "path")?)?;
    let edits = args.get("edits").and_then(Value::as_array).ok_or_else(|| {
        "Missing argument 'edits': pass an array of {old_string, new_string} edits.".to_string()
    })?;
    if edits.is_empty() {
        return Err("'edits' is empty: pass at least one {old_string, new_string} edit.".into());
    }
    if edits.len() > 100 {
        return Err("Too many edits in one call: split into batches of 100 or fewer.".into());
    }
    let create = opt_bool(args, "create")?.unwrap_or(false);
    check_revision(backend, args)?;
    let dir = {
        let s = lock(backend)?;
        project_dir(&s)?
    };
    let file = blockloom_core::assets::resolve(&dir, &path)
        .ok_or_else(|| format!("Path \"{path}\" isn't a path in this project."))?;
    let mut content = match std::fs::read(&file) {
        Ok(bytes) => {
            if bytes.len() > MAX_TEXT {
                return Err(format!(
                    "{path} is over 4 MiB: edit a smaller file or split the asset."
                ));
            }
            String::from_utf8(bytes).map_err(|_| {
                format!("{path} isn't a UTF-8 text file: edit it as an asset instead.")
            })?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if !create {
                return Err(format!(
                    "{path} doesn't exist: pass create=true and start with an edit from an empty old_string to create it."
                ));
            }
            String::new()
        }
        Err(error) => return Err(format!("Couldn't read {path}: {error}")),
    };
    for (index, edit) in edits.iter().enumerate() {
        let number = index + 1;
        let Some(edit) = edit.as_object() else {
            return Err(format!(
                "Edit {number} isn't an object: use {{old_string, new_string}}."
            ));
        };
        let old = edit
            .get("old_string")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                format!("Edit {number} is missing old_string: pass the exact text to replace.")
            })?;
        let new = edit
            .get("new_string")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                format!("Edit {number} is missing new_string: pass the replacement text.")
            })?;
        let replace_all = edit
            .get("replace_all")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if old == new {
            return Err(format!(
                "Edit {number} leaves the text unchanged: make new_string differ from old_string."
            ));
        }
        if old.is_empty() {
            if content.is_empty() {
                content = new.to_string();
                continue;
            }
            return Err(format!(
                "Edit {number} has an empty old_string but {path} isn't empty: read the file and copy the exact text to replace."
            ));
        }
        let count = content.matches(old).count();
        if count == 0 {
            return Err(format!(
                "Edit {number} didn't match {path}: read the file again and copy the exact old_string text."
            ));
        }
        if count > 1 && !replace_all {
            return Err(format!(
                "Edit {number} matched {count} places in {path}: add surrounding text or set replace_all=true."
            ));
        }
        content = if replace_all {
            content.replace(old, new)
        } else {
            content.replacen(old, new, 1)
        };
        if content.len() > MAX_TEXT {
            return Err(format!(
                "{path} would be over 4 MiB after edit {number}: split the content into assets."
            ));
        }
    }
    let written = backend.dispatch("write_text_asset", json!({"path": path, "text": content}))?;
    Ok(json!({
        "path": written,
        "applied": edits.len(),
        "bytes": content.len(),
    }))
}

const EDIT_COMMANDS: &[&str] = &[
    "set-mode",
    "add-scene",
    "duplicate-scene",
    "rename-scene",
    "remove-scene",
    "set-active-scene",
    "set-default-scene",
    "set-scene-component",
    "remove-scene-component",
    "set-background",
    "set-gravity",
    "set-fixed-rate",
    "set-camera",
    "set-navigation",
    "set-lighting",
    "save-interface-asset",
    "load-interface-asset",
    "begin-interface-edit",
    "update-interface-edit",
    "commit-interface-edit",
    "cancel-interface-edit",
    "create-screen",
    "create-style",
    "write-screen",
    "add-screen-layer",
    "remove-screen-layer",
    "set-interface",
    "set-sound-mixer",
    "set-soundscape",
    "set-sky",
    "set-fog",
    "set-clouds",
    "set-lighting-2d",
    "set-post-2d",
    "set-camera-2d",
    "set-cloud-layers",
    "paint-cloud-layer",
    "bake-cloud-noise",
    "set-lightning",
    "set-wind",
    "set-director",
    "apply-director-preset",
    "save-director-preset",
    "set-locale",
    "remove-locale",
    "remove-language",
    "set-default-language",
    "set-vfx",
    "set-quality",
    "set-post-process",
    "set-display-output",
    "select-actor",
    "add-actor",
    "duplicate-actor",
    "remove-actor",
    "move-actor",
    "rename-actor",
    "set-actor-visual",
    "set-actor-placement",
    "set-actor-physics",
    "set-actor-visible",
    "create-prefab",
    "instantiate-prefab",
    "apply-prefab",
    "revert-prefab",
    "unpack-prefab",
    "create-environment-asset",
    "assign-environment",
    "apply-environment",
    "revert-environment",
    "unlink-environment",
    "create-material-asset",
    "assign-material",
    "apply-material",
    "revert-material",
    "unlink-material",
    "add-component",
    "add-actor-component",
    "set-actor-component",
    "remove-actor-component",
    "add-collider",
    "set-collider",
    "remove-collider",
    "add-constraint",
    "set-constraint",
    "remove-constraint",
    "fit-collider-to-look",
    "set-rigidbody",
    "remove-rigidbody",
    "set-character-controller",
    "remove-character-controller",
    "set-character-motor",
    "remove-character-motor",
    "apply-player-preset",
    "save-player-profile",
    "apply-player-profile",
    "set-physics-profile",
    "set-physics-layer-name",
    "set-layer-collision",
    "add-physics-material",
    "set-physics-material",
    "remove-physics-material",
    "physics-cook",
    "set-physics-cooking",
    "migrate-physics",
    "set-property",
    "create-asset-folder",
    "create-asset",
    "rename-asset",
    "move-asset",
    "delete-asset",
    "set-import-role",
    "bake-normal-map",
    "set-exposure-bias",
    "reimport-assets",
    "pack-atlas",
    "export-shader",
    "check-shader",
    "create-script",
    "add-script",
    "remove-script",
    "move-script",
    "check-script",
    "format-script",
    "add-instruction",
    "edit-instruction",
    "remove-instruction",
    "delete-instruction",
    "paste-instructions",
    "paste-fragment",
    "duplicate-instruction",
    "add-strand",
    "remove-strand",
    "move-strand",
    "split-strand",
    "merge-strand",
    "merge-tail",
    "edit-value-field",
    "set-value-kind",
    "take-value",
    "put-value",
    "move-value",
    "create-floating-value",
    "move-floating-value",
    "remove-floating-value",
    "create-comment",
    "move-comment",
    "edit-comment-text",
    "set-comment-collapsed",
    "remove-comment",
    "create-variable",
    "rename-variable",
    "delete-variable",
    "create-input-action",
    "rename-input-action",
    "delete-input-action",
    "add-input-binding",
    "remove-input-binding",
    "clear-input-bindings",
    "create-list",
    "rename-list",
    "delete-list",
    "set-list-items",
    "create-dict",
    "rename-dict",
    "delete-dict",
    "set-dict-entries",
    "create-block",
    "edit-block",
    "delete-block",
    "paint-tiles",
    "import-tileset",
    "add-autotile",
    "paint-terrain",
    "import-terrain-heightmap",
    "erode-terrain",
];

fn command_allowed(name: &str) -> bool {
    EDIT_COMMANDS.contains(&name)
}

fn run_commands(backend: &Backend, args: &Value) -> Result<Value, String> {
    let commands = args
        .get("commands")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            "Missing argument 'commands': pass an array of blockloom-shell command lines."
                .to_string()
        })?;
    if commands.is_empty() {
        return Err("'commands' is empty: pass at least one authoring command line.".into());
    }
    if commands.len() > 50 {
        return Err("Too many commands in one call: keep a batch to 50 or fewer.".into());
    }
    let mut parsed = Vec::new();
    for (index, value) in commands.iter().enumerate() {
        let number = index + 1;
        let line = value.as_str().ok_or_else(|| {
            format!("Command {number} isn't a string: pass each command as a shell line.")
        })?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match shell::parse(line)
            .map_err(|error| format!("Command {number} isn't valid: {error}"))?
        {
            None => continue,
            Some(shell::Action::Run { spec, args }) => {
                if !command_allowed(spec.name) {
                    return Err(format!(
                        "Command \"{}\" isn't allowed through run_commands: use only project authoring commands, or ask the user to run it in Blockloom.",
                        spec.name
                    ));
                }
                parsed.push((line.to_string(), spec.cmd, Value::Object(args)));
            }
            Some(_) => {
                return Err(format!(
                    "Command {number} (\"{line}\") isn't an authoring command: run_commands accepts project authoring commands only."
                ));
            }
        }
    }
    if parsed.is_empty() {
        return Err(
            "'commands' had no runnable command lines: pass at least one authoring command.".into(),
        );
    }
    let atomic = opt_bool(args, "atomic")?.unwrap_or(true);
    check_revision(backend, args)?;
    let total = parsed.len();
    crate::commands::begin_batch(&backend.state)?;
    let mut results = Vec::with_capacity(total);
    for (index, (line, cmd, command_args)) in parsed.into_iter().enumerate() {
        match backend.dispatch(cmd, command_args) {
            Ok(result) => results.push(json!({"command": line, "result": result})),
            Err(error) => {
                let end = crate::commands::end_batch(&backend.state, &backend.app, !atomic)?;
                let number = index + 1;
                return Err(match end {
                    BatchEnd::RolledBack { .. } => format!(
                        "Command {number} of {total} failed: {error} Nothing was applied: the batch was rolled back, so fix that command and send the whole batch again."
                    ),
                    BatchEnd::Kept { recorded: true } => format!(
                        "Command {number} of {total} failed: {error} The {index} earlier command(s) stay applied as one undo step: call undo once to take them all back."
                    ),
                    BatchEnd::Kept { recorded: false } => format!(
                        "Command {number} of {total} failed: {error} Nothing changed the project."
                    ),
                    BatchEnd::Broken => format!(
                        "Command {number} of {total} failed: {error} An undo, redo or reload ran during the batch, so it couldn't be rolled back as one step: call get_studio_state and inspect before retrying."
                    ),
                });
            }
        }
    }
    let end = crate::commands::end_batch(&backend.state, &backend.app, true)?;
    let undo_steps = match end {
        BatchEnd::Kept { recorded: true } => json!(1),
        BatchEnd::Kept { recorded: false } | BatchEnd::RolledBack { .. } => json!(0),
        BatchEnd::Broken => Value::Null,
    };
    let mut reply = json!({"applied": total, "results": results, "undo_steps": undo_steps});
    if end == BatchEnd::Broken {
        reply["note"] = json!(
            "An undo, redo or reload ran during the batch, so its edits may be more than one undo step."
        );
    }
    Ok(reply)
}

fn start_stop_play(backend: &Backend, args: &Value) -> Result<Value, String> {
    let action = req_str(args, "action")?;
    match action.as_str() {
        "start" => {
            backend.dispatch("run_project", json!({}))?;
        }
        "stop" => {
            backend.dispatch("stop_project", json!({}))?;
        }
        "pause" | "resume" => {
            let running = {
                let s = lock(backend)?;
                s.running
            };
            if !running {
                return Err(
                    "Play isn't running: call start_stop_play with action \"start\" first.".into(),
                );
            }
            backend.dispatch("pause_project", json!({"paused": action == "pause"}))?;
        }
        other => {
            return Err(format!(
                "Unknown action \"{other}\": use start, stop, pause or resume."
            ));
        }
    }
    let s = lock(backend)?;
    Ok(json!({"action": action, "running": s.running, "paused": s.paused}))
}

fn step_play(backend: &Backend) -> Result<Value, String> {
    {
        let s = lock(backend)?;
        if !s.running || !s.paused {
            return Err("The game isn't paused: start Play and pause it before stepping.".into());
        }
    }
    backend.dispatch("step_project", json!({}))?;
    let s = lock(backend)?;
    Ok(json!({"running": s.running, "paused": s.paused}))
}

fn run_tests(backend: &Backend, args: &Value) -> Result<Value, String> {
    let mut dispatch = Map::new();
    if let Some(name) = opt_str(args, "name")? {
        dispatch.insert("name".into(), json!(name));
    }
    if let Some(ticks) = opt_u64(args, "ticks")? {
        if !(1..=100000).contains(&ticks) {
            return Err("Out-of-range 'ticks': use a value from 1 to 100000.".into());
        }
        dispatch.insert("ticks".into(), json!(ticks));
    }
    backend.dispatch("run_tests", Value::Object(dispatch))
}

fn preview_input(backend: &Backend, args: &Value) -> Result<Value, String> {
    let input = args
        .get("input")
        .cloned()
        .ok_or_else(|| "Missing argument 'input': pass a PreviewInput event object.".to_string())?;
    if !input.is_object() {
        return Err("invalid argument 'input': expected a PreviewInput event object.".into());
    }
    {
        let s = lock(backend)?;
        if !s.running {
            return Err(
                "The game isn't running: call start_stop_play with action \"start\" first.".into(),
            );
        }
    }
    backend.dispatch("preview_input", json!({"input": input}))?;
    Ok(json!({"sent": true}))
}

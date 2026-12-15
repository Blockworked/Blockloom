//! File checks run on the editor worker. Project mutations still use the shared commands.
use blockloom_app::Backend;
use blockloom_core::script;
use serde_json::{Value, json};
use std::{fs, path::Path};

pub(super) struct Target {
    pub folder: String,
    pub id: String,
    pub name: String,
    pub paths: Vec<String>,
    pub running: bool,
}

impl Target {
    pub fn selected(state: &Value) -> Option<Self> {
        let id = state["selected_actor"].as_str()?;
        let actor = state["project"]["actors"]
            .as_array()?
            .iter()
            .find(|a| a["id"] == id)?;
        let paths = actor["components"]
            .as_array()?
            .iter()
            .filter(|c| c["component"] == "Script")
            .filter_map(|c| c["path"].as_str().map(String::from))
            .collect();
        Some(Self {
            folder: state["project_path"].as_str()?.into(),
            id: id.into(),
            name: actor["name"].as_str()?.into(),
            paths,
            running: state["running"] == true,
        })
    }
}

fn check_path(root: &Path, relative: &str) -> Result<(), String> {
    let mut item = root.to_path_buf();
    for part in relative.split(['/', '\\']) {
        if part.is_empty() || part == "." || part == ".." || part.contains(':') {
            return Err("Invalid script path. Choose a Rust file inside assets/scripts.".into());
        }
        item.push(part);
        match fs::symlink_metadata(&item) {
            Ok(meta) if meta.is_symlink() => return Err("The script path contains a symbolic link. Use a regular file inside assets/scripts.".into()),
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(format!("Cannot inspect {}. {e}",item.display())),
        }
    }
    Ok(())
}

pub(super) const MAX_BYTES: usize = 256 * 1024;

// StitchControl lays out the full text area. Very large files belong in the external editor.
pub(super) fn editable(source: &str) -> Result<(), String> {
    if source.len() > MAX_BYTES || source.lines().count() > 2500 {
        return Err(
            "This script is too large for the built-in editor. Open it in your IDE.".into(),
        );
    }
    Ok(())
}

pub(crate) fn dispatch(backend: &Backend, name: &str, mut args: Value) -> Result<Value, String> {
    let object = args
        .as_object_mut()
        .ok_or("Invalid script request. Reopen Rust scripts.")?;
    let folder = object
        .remove("_folder")
        .ok_or("No project folder. Reopen Rust scripts.")?;
    let expected = object.remove("_expected");
    let root = Path::new(
        folder
            .as_str()
            .ok_or("Open a project before editing scripts.")?,
    );
    if !matches!(
        name,
        "script_completions" | "script_hover" | "script_toolchain"
    ) {
        let state = backend.dispatch("get_state", json!({}))?;
        let actor =
            Target::selected(&state).ok_or("Select an actor before editing its scripts.")?;
        if actor.folder != folder || args["actorId"].as_str().is_some_and(|id| id != actor.id) {
            return Err("The project or actor changed. Reopen Rust scripts.".into());
        }
        if matches!(
            name,
            "create_script" | "add_script" | "move_script" | "remove_script"
        ) && actor.running
        {
            return Err("Stop the game before changing the actor’s scripts.".into());
        }
        if matches!(name, "create_script" | "add_script") {
            check_path(root, script::SCRIPTS_DIR)?;
        }
        if let Some(path) = args["path"].as_str() {
            if !actor.paths.iter().any(|p| p == path) {
                return Err("This script is no longer attached. Reopen Rust scripts.".into());
            }
            if !matches!(name, "remove_script" | "move_script") {
                if !script::is_script_entry(path) || !path.ends_with(".rs") {
                    return Err("Choose a Rust script inside assets/scripts.".into());
                }
                check_path(root, path)?;
                let file = script::source_path(root, path);
                let meta = fs::metadata(&file).map_err(|e| format!("Cannot open {path}. {e}"))?;
                if !meta.is_file() || meta.len() > MAX_BYTES as u64 {
                    return Err("This script cannot open here. Open it in your IDE.".into());
                }
                // A failed read_script can otherwise return an indistinguishable empty draft.
                if name == "read_script" || matches!(name, "write_script" | "format_script") {
                    let source = fs::read_to_string(&file)
                        .map_err(|e| format!("Cannot read {path}. {e}"))?;
                    editable(&source)?;
                    if name == "read_script" {
                        let result = backend.dispatch(name, args)?;
                        if result != source {
                            return Err("The script changed while opening. Reload the file.".into());
                        }
                        return Ok(result);
                    }
                    if expected.as_ref().and_then(Value::as_str) != Some(source.as_str()) {
                        return Err("The script changed on disk. Copy any edits you want to keep, then reload.".into());
                    }
                }
            }
        }
    }
    let result = backend.dispatch(name, args.clone())?;
    if name == "check_script" {
        let state = backend.dispatch("get_state", json!({}))?;
        return Ok(state["script_statuses"][args["path"].as_str().unwrap_or_default()].clone());
    }
    Ok(result)
}

pub(super) fn caret(text: &str, line: usize, column: usize) -> usize {
    let mut rows = text.split('\n');
    let mut offset = 0;
    for _ in 1..line {
        let Some(row) = rows.next() else {
            return text.encode_utf16().count();
        };
        offset += row.encode_utf16().count() + 1;
    }
    if let Some(row) = rows.next() {
        offset += row
            .chars()
            .take(column.saturating_sub(1))
            .map(char::len_utf16)
            .sum::<usize>();
    }
    offset.min(text.encode_utf16().count())
}

pub(super) fn prefix(text: &str, cursor: usize) -> String {
    let mut utf16 = 0;
    let mut end = 0;
    for ch in text.chars() {
        utf16 += ch.len_utf16();
        if utf16 > cursor {
            break;
        }
        end += ch.len_utf8();
    }
    text[..end]
        .rsplit(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | ':'))
        .next()
        .unwrap_or_default()
        .to_owned()
}

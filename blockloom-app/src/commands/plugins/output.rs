//! Apply only the reviewed output of an installed project's own query player.
use super::super::{adapter_check::Query, reindex, runtime_stale};
use super::*;
use blockloom_plugin_api::schema::EditorOutput;
use std::{fs, io::Write};

fn stale() -> String {
    "The project, inputs or preview changed: preview again before applying".into()
}

fn path(folder: &str, extension: &str, args: &Value) -> Result<String, String> {
    let name = args["name"].as_str().unwrap_or_default();
    let reserved = ["CON", "AUX", "PRN", "NUL"].contains(&name.to_ascii_uppercase().as_str())
        || (name.len() == 4
            && name.as_bytes()[3].is_ascii_digit()
            && matches!(name.to_ascii_uppercase().get(..3), Some("COM" | "LPT")));
    if name.is_empty()
        || name.len() > 64
        || reserved
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err("Invalid asset name: use 1 to 64 letters, digits, underscores or hyphens without a path or extension".into());
    }
    Ok(format!("assets/{folder}/{name}.{extension}"))
}

fn appended(project: &Value, resource: &str, field: &str, output: &Value) -> Result<Value, String> {
    let record = project["resources"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["type_id"] == resource)
        .ok_or_else(|| {
            format!("No {resource} resource: create it in Project data before applying")
        })?;
    let mut payload = record["payload"].clone();
    let entries = payload
        .as_object_mut()
        .ok_or_else(stale)?
        .entry(field)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(stale)?;
    let lines = output
        .as_array()
        .filter(|v| !v.is_empty() && v.iter().all(Value::is_string))
        .ok_or("Invalid list output: preview a nonempty list of text")?;
    entries.extend_from_slice(lines);
    Ok(payload)
}

fn review(spec: &EditorOutput, request: &Value, answer: &Value) -> Result<Value, String> {
    let out = &answer["output"];
    if out.is_null() {
        return Ok(Value::Null);
    }
    let (target, label) = match spec {
        EditorOutput::CreateText { folder, extension } => {
            if !out.as_str().is_some_and(|text| {
                !text.is_empty() && text.len() as u64 <= super::super::MAX_TEXT_ASSET
            }) {
                return Err(
                    "Invalid asset output: preview a nonempty document of at most 4 MiB".into(),
                );
            }
            (
                path(folder, extension, &request["query"]["args"])?,
                "Create file".into(),
            )
        }
        EditorOutput::AppendLines { resource, field } => {
            appended(&request["project"], resource, field, out)?;
            let count = out.as_array().unwrap().len();
            (
                format!("{resource}.{field}"),
                format!(
                    "Append {count} {}",
                    if count == 1 { "entry" } else { "entries" }
                ),
            )
        }
    };
    let body = serde_json::to_vec(&(spec, request, answer)).map_err(|e| e.to_string())?;
    Ok(json!({"target":target,"label":label,"revision":package::sha256_hex(&body)}))
}

pub(in crate::commands) fn present(
    spec: &EditorOutput,
    request: &Value,
    mut answer: Value,
) -> Result<Value, String> {
    if !answer.is_object() {
        return Err("Missing editor output: update the plugin and preview again".into());
    }
    answer.as_object_mut().unwrap().remove("review");
    answer["review"] = review(spec, request, &answer)?;
    Ok(answer)
}

fn create(dir: &Path, relative: &str, text: &str) -> Result<(), String> {
    let root = dir.canonicalize().map_err(|e| e.to_string())?;
    let file = blockloom_core::assets::resolve(&root, relative).ok_or_else(stale)?;
    let folder = file.parent().ok_or_else(stale)?;
    let assets = root.join("assets");
    if !folder.parent().is_some_and(|dir| dir == assets) {
        return Err(stale());
    }
    let error = |e: std::io::Error| {
        format!("Cannot create {relative} ({e}): choose a new name in a writable folder")
    };
    for path in [assets.as_path(), folder] {
        match fs::create_dir(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(error(e)),
        }
        let meta = path.symlink_metadata().map_err(error)?;
        if !meta.is_dir() || meta.is_symlink() || path.canonicalize().map_err(error)? != path {
            return Err(format!(
                "Invalid folder for {relative}: choose a project folder without symbolic links"
            ));
        }
    }
    let mut temp = tempfile::NamedTempFile::new_in(folder).map_err(error)?;
    temp.write_all(text.as_bytes()).map_err(error)?;
    temp.as_file().sync_all().map_err(error)?;
    temp.persist_noclobber(&file).map_err(|e| error(e.error))?;
    Ok(())
}

fn prepare(s: &AppState, command: &str, args: &Value) -> Result<Query, String> {
    if s.running || s.paused {
        return Err("The game is running: stop it before applying a preview".into());
    }
    let (plugin, name) = id::split_qualified(command).ok_or_else(stale)?;
    let (CommandAction::Module { op }, mut args) = checked_args(s, command, args)? else {
        return Err(stale());
    };
    Query::prepare(s, plugin, name, &op, &mut args)?
        .filter(|q| q.output.is_some())
        .ok_or_else(stale)
}

pub(crate) fn apply(
    state: &SharedState,
    app: &AppHandle,
    command: String,
    args: Value,
    expected: Value,
) -> Result<Value, String> {
    let query = {
        let s = lock(state)?;
        prepare(&s, &command, &args)?
    };
    let answer = query.run()?;
    if !expected.is_object() || answer["review"] != expected {
        return Err(stale());
    }
    let mut s = lock(state)?;
    if prepare(&s, &command, &args)? != query {
        return Err(stale());
    }
    let target = expected["target"].as_str().ok_or_else(stale)?;
    let output = &answer["output"];
    match query.output.as_ref().ok_or_else(stale)? {
        EditorOutput::CreateText { .. } => {
            let dir = &s.open.as_ref().ok_or_else(stale)?.dir;
            create(dir, target, output.as_str().ok_or_else(stale)?)?;
            reindex(dir);
            runtime_stale(&mut s);
        }
        EditorOutput::AppendLines { resource, field } => {
            let (id, _) = id::split_qualified(&command).ok_or_else(stale)?;
            let project = project_resources(s.project().ok_or_else(stale)?, id);
            let payload = appended(&project, resource, field, output)?;
            let record = make_record(
                active(&s)?,
                &id::qualified(id, resource),
                Some(payload),
                true,
            )?;
            push_undo(&mut s);
            s.project_mut()
                .ok_or_else(stale)?
                .set_plugin_resource(record);
            auto_save(&mut s);
        }
    }
    sync_runtime(&mut s);
    emit(app, &mut s);
    Ok(json!({"applied":target}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn creating_a_document_never_overwrites_and_rejects_paths() {
        let root = tempfile::tempdir().unwrap();
        for name in ["", "a.b", "../outside", "a/b", "Lpt1", "con", "a:b", "a\\b"] {
            assert!(path("stamps", "blockstamp", &json!({"name":name})).is_err());
        }
        let rel = path("stamps", "blockstamp", &json!({"name":"arch-2"})).unwrap();
        create(root.path(), &rel, "one").unwrap();
        assert!(create(root.path(), &rel, "two").is_err());
        assert_eq!(fs::read_to_string(root.path().join(rel)).unwrap(), "one");
    }

    #[cfg(unix)]
    #[test]
    fn output_directory_cannot_redirect_a_new_file() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("assets")).unwrap();
        std::os::unix::fs::symlink(other.path(), root.path().join("assets/stamps")).unwrap();
        assert!(create(root.path(), "assets/stamps/example.blockstamp", "x").is_err());
        assert_eq!(other.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn the_review_covers_the_command_world_preview_and_exact_lines() {
        let input = json!({"query":{"op":"plan","args":{"turns":1}},"project":{"resources":[
            {"type_id":"other","payload":{"edits":[]}},{"type_id":"world","payload":{"seed":7,"edits":["a"]}}
        ]}});
        let answer = json!({"picture":{"rgb":"ffffff"},"output":["b","c"]});
        let spec = EditorOutput::AppendLines {
            resource: "world".into(),
            field: "edits".into(),
        };
        let first = review(&spec, &input, &answer).unwrap();
        assert_eq!(
            appended(&input["project"], "world", "edits", &answer["output"]).unwrap(),
            json!({"seed":7,"edits":["a","b","c"]})
        );
        for pointer in [
            "/query/op",
            "/query/args/turns",
            "/project/resources/1/payload/seed",
        ] {
            let mut changed = input.clone();
            *changed.pointer_mut(pointer).unwrap() = json!(9);
            assert_ne!(review(&spec, &changed, &answer).unwrap(), first);
        }
        for pointer in ["/output/0", "/picture/rgb"] {
            let mut changed = answer.clone();
            *changed.pointer_mut(pointer).unwrap() = json!("changed");
            assert_ne!(review(&spec, &input, &changed).unwrap(), first);
        }
        for invalid in [json!([]), json!([3]), json!(["a", null]), json!("b")] {
            assert!(review(&spec, &input, &json!({"output":invalid})).is_err());
        }
        assert!(review(&spec, &input, &json!({})).unwrap().is_null());
    }
}

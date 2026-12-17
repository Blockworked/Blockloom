//! Actor scripts and game systems in Loom exports. Loom runs each `Script`
//! component and each enabled system in the shared script host's sandbox,
//! so the export builds it for the web, checks the module loads the way the
//! player will load it, and packs it as a Library file named in its place.

use super::Images;
use blockloom_core::project::Project;
use blockloom_core::script::{WEB_TARGET, compile_for};
use blockloom_script_host::sandbox::WasmScript;
use serde_json::{Value, json};
use std::path::Path;

/// Games may run this many systems in Loom.
const MAX_SYSTEMS: usize = 16;

pub(super) fn embed(
    part: &mut Value,
    root: Option<&Path>,
    images: &mut Images,
) -> Result<(), String> {
    let path = part["path"].as_str().unwrap_or_default().to_owned();
    let id = pack(&path, root, images)?;
    *part = json!({"component": "Script", "path": id});
    Ok(())
}

/// The enabled systems, each naming its packed build. Disabled ones stay
/// behind, as they would in a desktop build.
pub(super) fn systems(
    project: &Project,
    root: Option<&Path>,
    images: &mut Images,
) -> Result<Vec<Value>, String> {
    blockloom_core::systems::validate(project).map_err(|problems| problems.join("; "))?;
    let enabled: Vec<_> = project.systems.iter().filter(|s| s.enabled).collect();
    if enabled.len() > MAX_SYSTEMS {
        return Err(format!("Use up to {MAX_SYSTEMS} game systems for Loom"));
    }
    let mut kept = Vec::new();
    for system in enabled {
        let mut copy = system.clone();
        copy.path = pack(&system.path, root, images)?;
        kept.push(serde_json::to_value(copy).map_err(|error| error.to_string())?);
    }
    Ok(kept)
}

fn pack(path: &str, root: Option<&Path>, images: &mut Images) -> Result<String, String> {
    let root = root.ok_or("Save the project before exporting its scripts")?;
    let built = compile_for(root, path, Some(WEB_TARGET))
        .map_err(|error| format!("Script {path} didn't build for Loom: {error}"))?;
    let bytes = std::fs::read(&built)
        .map_err(|error| format!("Script {path} didn't build for Loom: {error}"))?;
    WasmScript::load_bytes(&bytes, path)?;
    images.embed_file(&format!("script:{path}"), Some(bytes), Some(root))
}

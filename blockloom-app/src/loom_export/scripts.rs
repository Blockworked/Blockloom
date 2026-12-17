//! Actor scripts in Loom exports. Loom runs each `Script` component in the
//! shared script host's sandbox, so the export builds the script for the
//! web, checks the module loads the way the player will load it, and packs
//! it as a Library file the component then names.

use super::Images;
use blockloom_core::script::{WEB_TARGET, compile_for};
use blockloom_script_host::sandbox::WasmScript;
use serde_json::{Value, json};
use std::path::Path;

pub(super) fn embed(
    part: &mut Value,
    root: Option<&Path>,
    images: &mut Images,
) -> Result<(), String> {
    let path = part["path"].as_str().unwrap_or_default().to_owned();
    let root = root.ok_or("Save the project before exporting its scripts")?;
    let built = compile_for(root, &path, Some(WEB_TARGET))
        .map_err(|error| format!("Script {path} didn't build for Loom: {error}"))?;
    let bytes = std::fs::read(&built)
        .map_err(|error| format!("Script {path} didn't build for Loom: {error}"))?;
    WasmScript::load_bytes(&bytes, &path)?;
    let id = images.embed_file(&format!("script:{path}"), Some(bytes), Some(root))?;
    *part = json!({"component": "Script", "path": id});
    Ok(())
}

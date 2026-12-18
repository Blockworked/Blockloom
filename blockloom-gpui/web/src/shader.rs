//! Emit the desktop graph asset. Run the WESL checker in a disposable worker.
use blockloom_core::material::{GraphNode, ShaderGraph, check_surface_wesl};
use wasm_bindgen::prelude::*;

const LIMIT: usize = 128 * 1024;

#[wasm_bindgen]
pub fn shader_asset(json: &str) -> Result<String, JsValue> {
    if json.len() > LIMIT {
        return Err("Use a shader graph under 128 KiB.".into());
    }
    let graph: ShaderGraph = serde_json::from_str(json).map_err(|e| e.to_string())?;
    if graph.nodes.len() > 48 {
        return Err("Use at most 48 shader nodes.".into());
    }
    if graph.nodes.iter().any(
        |node| matches!(node, GraphNode::Const { color } if color.iter().any(|v| !v.is_finite() || v.abs() > 65536.)),
    ) {
        return Err("Use shader constants between -65536 and 65536.".into());
    }
    let body = graph.to_wesl_asset()?;
    let metadata = serde_json::to_string(&graph).map_err(|e| e.to_string())?;
    Ok(format!("// Blockloom ShaderGraph v1: {metadata}\n{body}"))
}

#[wasm_bindgen]
pub fn shader_module() -> JsValue {
    wasm_bindgen::module()
}

#[wasm_bindgen]
pub fn check_shader(source: &str) -> Result<(), JsValue> {
    if source.len() > LIMIT {
        return Err("Choose a WESL file up to 128 KiB.".into());
    }
    check_surface_wesl(source, true).map_err(Into::into)
}

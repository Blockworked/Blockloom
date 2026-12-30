//! What an editor asks of a graph file, whatever world it is for: its cards,
//! one value set, one number named. The world only says how a name resolves
//! and how it compiles, so every world's graphs are edited the same way.

use crate::graph::{Graph, MAX_NODES};
use crate::{catalog, source};
use serde_json::{Value, json};

/// The most columns a map, or cells a slice, may hold in one answer.
pub const MAX_CELLS: i64 = 1 << 16;

/// The world a graph is edited for.
pub struct World<'a> {
    /// The graph it generates from today, or nothing.
    pub file: &'a str,
    pub read: &'a dyn Fn(&str) -> Result<String, String>,
    /// Whether a material goes by this name there.
    pub knows: &'a dyn Fn(&str) -> bool,
    pub compile: &'a dyn Fn(&str) -> Result<Graph, String>,
}

/// A graph's text and where it came from: the draft in `args`, else the file
/// it names, else the world's own.
pub fn text(args: &Value, world: &World) -> Result<(String, Value), String> {
    if let Some(text) = args["text"].as_str().filter(|t| !t.is_empty()) {
        return Ok((text.to_string(), json!({"kind":"text"})));
    }
    let file = args["file"]
        .as_str()
        .filter(|f| !f.is_empty())
        .unwrap_or(world.file);
    if file.is_empty() {
        return Err("name a .blockgen file: this world has no worldgen_file".into());
    }
    Ok(((world.read)(file)?, json!({"kind":"file","file":file})))
}

/// Answers `worldgen.outline`, `worldgen.set` and `worldgen.expose`.
pub fn answer(op: &str, args: &Value, world: &World) -> Result<Value, String> {
    let (mut text, origin) = text(args, world)?;
    let path = args["path"].as_str().unwrap_or("");
    if op == "worldgen.set" {
        let spelled = args["value"]
            .as_str()
            .ok_or("value is the new value as text")?;
        // `64`, `true` and `"64"` read as JSON; a bare word is a word.
        let value = serde_json::from_str::<Value>(spelled)
            .unwrap_or_else(|_| Value::String(spelled.to_string()));
        text = source::set(&text, path, &value)?;
    }
    if op == "worldgen.expose" {
        text = source::expose(&text, path, args["name"].as_str().unwrap_or(""))?;
    }
    let mut answer = source::outline(&source::read(&text)?);
    // A draft may be half done: the outline still answers, with what stops
    // it from generating.
    answer["checks"] = json!(catalog::check(&text, world.knows).unwrap_or_default());
    match (world.compile)(&text) {
        Ok(graph) => {
            answer["generator"] = json!(format!("{:016x}", graph.generator_id()));
            answer["problem"] = Value::Null;
            // What imports cost, and fields that change no cell.
            answer["density_nodes"] = json!(graph.nodes());
            answer["max_nodes"] = json!(MAX_NODES);
            answer["exports"] = graph
                .fanout()
                .iter()
                .map(|(name, f)| json!({"name": name, "imports": f.imports, "nodes": f.nodes}))
                .collect();
            answer["ignored"] = json!(graph.ignored());
        }
        Err(problem) => {
            answer["generator"] = Value::Null;
            answer["problem"] = json!(problem);
        }
    }
    if op != "worldgen.outline" {
        answer["text"] = text.into();
    } else if origin["kind"] == "file" {
        // Save compares these exact bytes against the asset under the project lock.
        answer["source_text"] = text.into();
    }
    answer["source"] = origin;
    // How the editor sets a value on a card, and where it saves.
    let file = args["file"]
        .as_str()
        .filter(|f| !f.is_empty())
        .unwrap_or(world.file);
    answer["edit"] = json!({"command": "set_worldgen_value",
        "expose": "expose_worldgen_value", "file": file});
    answer["token"] = args["token"].clone();
    Ok(answer)
}

/// A preview's own seed, or the world's: a preview never changes it.
pub fn seed(args: &Value, own: i64) -> Result<i64, String> {
    let bad = "the preview seed is a whole number, or empty for the world's";
    match &args["seed"] {
        Value::Null => Ok(own),
        Value::String(s) if s.trim().is_empty() => Ok(own),
        Value::String(s) => s.trim().parse().map_err(|_| bad.to_string()),
        v => v.as_i64().ok_or_else(|| bad.to_string()),
    }
}

pub fn int(args: &Value, key: &str, default: i32) -> Result<i32, String> {
    match &args[key] {
        Value::Null => Ok(default),
        v => v
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or_else(|| format!("{key} must be a whole number")),
    }
}

/// A picture an editor panel can draw: `rgb` holds six hex digits for each
/// pixel, rows top down.
pub fn picture(width: i64, height: i64, pixels: &[[u8; 3]]) -> Value {
    let mut rgb = String::with_capacity(pixels.len() * 6);
    for [r, g, b] in pixels {
        rgb.push_str(&format!("{r:02x}{g:02x}{b:02x}"));
    }
    json!({"width": width, "height": height, "rgb": rgb, "sampling": "nearest"})
}

/// A color brighter or darker.
pub fn shade(color: [u8; 3], by: f32) -> [u8; 3] {
    color.map(|c| (f32::from(c) * by).round().clamp(0.0, 255.0) as u8)
}

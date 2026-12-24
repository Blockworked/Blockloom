//! The screens and stylesheets a scene draws. A game carries no folder
//! paths, so each file travels as a Library item under [`packed_id`] and the
//! game names it by its file name, which is also what blocks call a screen.
//! The browser player then composes the same interface desktop does.
use super::{Images, Path, Value, read_asset};
use blockloom_core::{
    scene::World,
    settings::GameSettings,
    ui_layers::{packed_id, scene_interface_from},
};
use std::{cell::RefCell, collections::HashMap};

/// The interface files a game packs, by file name, with the project path
/// each came from.
#[derive(Default)]
pub(super) struct Packed(RefCell<HashMap<String, String>>);

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Packs every file the scene's interface reads, and refuses an interface
/// that wouldn't compose or two files that share a name.
pub(super) fn pack(
    world: &World,
    settings: &GameSettings,
    root: Option<&Path>,
    images: &mut Images,
    packed: &Packed,
) -> Result<(), String> {
    let images = RefCell::new(images);
    let read = |path: &str| -> Result<String, String> {
        let root = root.ok_or("Save the project before exporting its screens")?;
        let file = name(path);
        if let Some(other) = packed
            .0
            .borrow_mut()
            .insert(file.to_owned(), path.to_owned())
            .filter(|other| other != path)
        {
            return Err(format!(
                "{path} and {other} share a file name: rename one for Loom"
            ));
        }
        let bytes = read_asset(root, path, "interface file")?;
        let text = String::from_utf8(bytes.clone())
            .map_err(|_| format!("Invalid interface file {path}: save it again in Blockloom"))?;
        let id = images
            .borrow_mut()
            .embed_file(&format!("ui:{file}"), Some(bytes), Some(root))?;
        debug_assert_eq!(id, packed_id(path));
        Ok(text)
    };
    let composed = scene_interface_from(Some(&read), world, settings);
    if composed.errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "fix the interface for Loom: {}",
            composed.errors.join("; ")
        ))
    }
}

/// Puts file names in place of the interface paths a world or the game's
/// settings give.
pub(super) fn rename(doc: &mut Value) {
    let rename = |value: &mut Value| {
        if let Some(path) = value.as_str().filter(|p| !p.is_empty()) {
            *value = Value::from(name(path));
        }
    };
    if let Some(layers) = doc.get_mut("screens").and_then(Value::as_array_mut) {
        layers
            .iter_mut()
            .filter_map(|layer| layer.get_mut("screen"))
            .for_each(rename);
    }
    if let Some(sheets) = doc
        .get_mut("interface")
        .and_then(|i| i.get_mut("stylesheets"))
        .and_then(Value::as_array_mut)
    {
        sheets.iter_mut().for_each(rename);
    }
    if let Some(style) = doc.get_mut("style") {
        rename(style);
    }
}

/// Leaves the game's own touch controls out of a scene's interface: Loom
/// refuses the field and draws its own, so touch-only widgets go altogether.
pub(super) fn drop_touch(world: &mut Value) {
    fn walk(nodes: &mut Value) {
        let Some(nodes) = nodes.as_array_mut() else {
            return;
        };
        nodes.retain(|node| node["touch"]["touch_only"] != Value::Bool(true));
        for node in nodes {
            if let Some(node) = node.as_object_mut() {
                node.remove("touch");
            }
            if let Some(children) = node.get_mut("children") {
                walk(children);
            }
            let slots = node.pointer_mut("/instance/slots");
            for slot in slots.and_then(Value::as_object_mut).into_iter().flatten() {
                walk(slot.1);
            }
        }
    }
    if let Some(nodes) = world.pointer_mut("/interface/nodes") {
        walk(nodes);
    }
    let parts = world.pointer_mut("/interface/components");
    for part in parts.and_then(Value::as_object_mut).into_iter().flatten() {
        if let Some(nodes) = part.1.get_mut("nodes") {
            walk(nodes);
        }
    }
}

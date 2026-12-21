//! Deferred media are installed in the drawing world before the authority can switch.

use super::entries;
use js_sys::{Function, Object, Uint8Array};
use std::cell::RefCell;
use std::collections::BTreeMap;
use wasm_bindgen::prelude::*;

struct Pending {
    files: BTreeMap<String, u32>,
    requested: bool,
}

struct Loader {
    pending: BTreeMap<String, Pending>,
    request: Function,
}

thread_local! {
    static LOADER: RefCell<Option<Loader>> = const { RefCell::new(None) };
}

/// Called once on each side of a hosted game, before the first tick.
#[wasm_bindgen]
pub fn configure_scene_assets(json: &str, request: Function) -> Result<(), JsValue> {
    let manifest: BTreeMap<String, BTreeMap<String, u32>> =
        serde_json::from_str(json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let pending = manifest
        .into_iter()
        .map(|(id, files)| {
            (
                id,
                Pending {
                    files,
                    requested: false,
                },
            )
        })
        .collect();
    LOADER.set(Some(Loader { pending, request }));
    Ok(())
}

pub(crate) fn ready(id: &str) -> bool {
    LOADER.with_borrow_mut(|loader| {
        let Some(loader) = loader else { return true };
        let Some(scene) = loader.pending.get_mut(id) else {
            return true;
        };
        if !scene.requested {
            scene.requested = true;
            if loader
                .request
                .call1(&JsValue::UNDEFINED, &id.into())
                .is_err()
            {
                super::show_error("Scene download could not start: reload the game");
            }
        }
        false
    })
}

/// A failed mount leaves the scene pending and can be retried with the same manifest.
#[wasm_bindgen]
pub fn mount_scene_assets(id: &str, files: &Object) -> Result<(), JsValue> {
    LOADER.with_borrow_mut(|loader| {
        let loader = loader
            .as_mut()
            .ok_or("Missing scene manifest: reload the game")?;
        let scene = loader
            .pending
            .get(id)
            .ok_or("Unexpected scene: reload the game")?;
        let mut batch = Vec::new();
        for (path, bytes) in entries(files) {
            let bytes = bytes.dyn_into::<Uint8Array>()?;
            if scene.files.get(&path) != Some(&bytes.length()) {
                return Err("Unexpected scene file: retry the download".into());
            }
            batch.push((path, bytes.to_vec()));
        }
        if batch.len() != scene.files.len() {
            return Err("Incomplete scene: retry the download".into());
        }
        blockloom_core::vfs::mount_assets(batch)?;
        loader.pending.remove(id);
        Ok(())
    })
}

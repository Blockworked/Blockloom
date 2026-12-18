//! The plugins Loom's player links into itself, and what of theirs a game
//! may carry: their records, blocks and the asset files their records read.
//! A plugin's code never travels with a game.
use super::{Images, Path, Value, json, read_asset, sounds::fnv, sounds::hex};
use std::sync::OnceLock;

pub(super) const VOXEL: &str = "com.blockworked.voxel";

/// The voxel plugin's package schema, which says what its records hold and
/// what its blocks are.
fn schema() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../plugins/voxel/package/schemas/voxel.json"
        ))
        .expect("the voxel schema is JSON")
    })
}

fn linked(plugin: &str) -> Result<(), String> {
    if plugin == VOXEL {
        Ok(())
    } else {
        Err(format!(
            "Loom can't run the {plugin} plugin yet: remove its blocks, components and settings"
        ))
    }
}

/// Why a plugin block of `kind` can't run in Loom, if it can't.
pub(super) fn block(plugin: &str, block: &str, kind: &str) -> Result<(), String> {
    linked(plugin)?;
    let found = schema()["blocks"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|b| b["type_id"] == block);
    match found {
        Some(b) if b["kind"] == kind => Ok(()),
        Some(_) => Err(format!("{plugin}/{block} isn't a {kind} block")),
        None => Err(format!("Loom's voxel plugin has no {block} block")),
    }
}

fn type_ids(list: &str) -> impl Iterator<Item = &'static str> {
    schema()[list]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["type_id"].as_str())
}

/// Why a `Plugin` component can't travel to Loom, if it can't.
pub(super) fn component(part: &Value) -> Result<(), String> {
    let record = &part["record"];
    let plugin = record["plugin"].as_str().unwrap_or_default();
    linked(plugin)?;
    let type_id = record["type_id"].as_str().unwrap_or_default();
    if !type_ids("components").any(|t| t == type_id) {
        return Err(format!("Loom's voxel plugin has no {type_id} component"));
    }
    if record["payload"] != json!({}) {
        return Err(format!("Reset the {type_id} component's settings for Loom"));
    }
    Ok(())
}

/// Checks the game's plugin settings, packs the files they read and turns
/// each file reference into the id of its packed file. Returns the records.
pub(super) fn records(
    records: &Value,
    three: bool,
    root: Option<&Path>,
    images: &mut Images,
) -> Result<Vec<Value>, String> {
    let records = records.as_array().cloned().unwrap_or_default();
    if records.is_empty() {
        return Ok(records);
    }
    let fields: Vec<&Value> = schema()["resources"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["type_id"] == "world")
        .flat_map(|r| r["fields"].as_array().into_iter().flatten())
        .collect();
    let mut kept = Vec::new();
    for mut record in records {
        let plugin = record["plugin"].as_str().unwrap_or_default();
        linked(plugin)?;
        let type_id = record["type_id"].as_str().unwrap_or_default();
        if !type_ids("resources").any(|t| t == type_id) {
            return Err(format!("Loom's voxel plugin has no {type_id} settings"));
        }
        if kept.iter().any(|r: &Value| r["type_id"] == type_id) {
            return Err(format!("Keep one voxel {type_id} for Loom"));
        }
        if !three {
            return Err("Voxel worlds need a 3D scene in Loom".into());
        }
        let Some(payload) = record["payload"].as_object_mut() else {
            return Err("Invalid voxel world settings: reset them".into());
        };
        for (key, value) in payload.iter_mut() {
            let Some(field) = fields.iter().find(|f| f["name"] == key.as_str()) else {
                return Err(format!("Unknown voxel world setting {key}: remove it"));
            };
            if field["type"] != "asset" {
                continue;
            }
            match value.as_str() {
                Some("") => {}
                Some(path) => {
                    let path = path.to_owned();
                    let id = if key == "block_set" {
                        images.embed_block_set(&path, root)?
                    } else {
                        images.embed_file(&path, None, root)?
                    };
                    *value = json!(id);
                }
                None => return Err(format!("Invalid voxel world {key}: choose a file")),
            }
        }
        if payload.get("gpu_meshing") == Some(&json!(true)) {
            return Err(
                "Loom builds voxel meshes on the CPU: turn off the voxel world's GPU meshing"
                    .into(),
            );
        }
        kept.push(record);
    }
    Ok(kept)
}

impl Images {
    /// Packs a file a plugin reads, or `bytes` standing in for it, as a
    /// Library item. Returns its id; the player serves it at `assets/<id>`.
    pub(super) fn embed_file(
        &mut self,
        path: &str,
        bytes: Option<Vec<u8>>,
        root: Option<&Path>,
    ) -> Result<String, String> {
        let id = format!("asset-{:032x}", fnv(path));
        if self.items.contains_key(&id) {
            return Ok(id);
        }
        if self
            .items
            .keys()
            .filter(|k| k.starts_with("asset-"))
            .count()
            >= 32
        {
            return Err("Use up to 32 plugin, script and screen files".into());
        }
        let bytes = match bytes {
            Some(bytes) => bytes,
            None => read_asset(
                root.ok_or("Save the project before exporting its plugin files")?,
                path,
                "plugin file",
            )?,
        };
        if bytes.len() > 16 * super::MIB {
            return Err(format!(
                "Large file {}: reduce it to 16 MiB for Loom",
                path.trim_start_matches("script:")
            ));
        }
        let file = path.rsplit(['/', ':']).next().unwrap_or_default();
        let name: String = file.chars().take(64).collect();
        if bytes.is_empty() {
            return Err(format!(
                "Empty plugin file {path}: fill it or clear the setting"
            ));
        }
        let data: Vec<String> = bytes.chunks(2048).map(hex).collect();
        let chars: usize = data.iter().map(String::len).sum();
        // Loom keeps the bytes beside the scene data, like image pixels.
        self.extra +=
            chars + data.len() * 3 + 1 - json!(["media1", data.len(), chars]).to_string().len();
        self.nodes += data.len() + 4;
        self.items
            .insert(id.clone(), json!({"name": name, "data": data}));
        Ok(id)
    }

    /// Packs a `.blockset` and each `.blockdef` it lists, with the set's
    /// paths turned into the paths the player serves them at.
    fn embed_block_set(&mut self, path: &str, root: Option<&Path>) -> Result<String, String> {
        let bytes = read_asset(
            root.ok_or("Save the project before exporting its plugin files")?,
            path,
            "block set",
        )?;
        let mut set: Value = serde_json::from_slice(&bytes)
            .map_err(|_| format!("Invalid block set {path}: save it again"))?;
        let Some(entries) = set["blocks"].as_array_mut() else {
            return Err(format!("Invalid block set {path}: list its blocks"));
        };
        for entry in entries {
            if let Some(file) = entry.as_str() {
                let file = file.to_owned();
                *entry = json!(format!("assets/{}", self.embed_file(&file, None, root)?));
            }
        }
        let bytes = serde_json::to_vec(&set).map_err(|e| e.to_string())?;
        self.embed_file(path, Some(bytes), root)
    }
}

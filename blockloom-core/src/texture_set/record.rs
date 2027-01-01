//! What a `.blockmaterial` keeps of the texture set it was made from: what
//! was decided, what the files were, and how the material stood right after,
//! so the next import can tell its own work from its author's.

use super::{Role, Set, Slot};
use crate::material::SurfaceMaterial;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub const VERSION: u32 = 1;

/// A file the set was made from, as it was then.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    /// Inside the project.
    pub file: String,
    /// What it was called where it came from.
    pub name: String,
    pub role: Role,
    pub sha256: String,
    /// Width and height. Zero for one that can't be read.
    #[serde(default)]
    pub size: [u32; 2],
}

/// A texture that was made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Output {
    pub file: String,
    /// Its id in `assets.index`, which outlives a move.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    #[serde(default)]
    pub version: u32,
    pub set: Set,
    #[serde(default)]
    pub sources: Vec<Source>,
    #[serde(default)]
    pub outputs: BTreeMap<Slot, Output>,
    /// What the import set, by the material's own field names.
    #[serde(default)]
    pub made: BTreeMap<String, Value>,
}

/// The fields of a material an import decides. All others are its author's.
pub const OWNED: [&str; 11] = [
    "albedo_texture",
    "normal_texture",
    "roughness_texture",
    "maps",
    "roughness",
    "metallic",
    "tiling",
    "texel_density",
    "sampler",
    "anisotropy",
    "box_projection",
];

fn fields(material: &SurfaceMaterial) -> Map<String, Value> {
    match serde_json::to_value(material) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// What an import made of a material.
pub fn made(material: &SurfaceMaterial) -> BTreeMap<String, Value> {
    let mut all = fields(material);
    let own = OWNED.iter().map(|key| {
        let value = all.remove(*key).unwrap_or(Value::Null);
        ((*key).to_string(), value)
    });
    own.collect()
}

/// Brings `now` up to `next`, field by field. One its author changed since
/// the import that left `made` stays theirs, and is named in the answer.
pub fn merge(
    now: &SurfaceMaterial,
    made: &BTreeMap<String, Value>,
    next: &SurfaceMaterial,
) -> (SurfaceMaterial, Vec<String>) {
    let (mut own, mut new) = (fields(now), fields(next));
    let mut kept = Vec::new();
    for key in OWNED {
        let stands = own.get(key).cloned().unwrap_or(Value::Null);
        let wanted = new.remove(key).unwrap_or(Value::Null);
        let theirs = made.get(key).is_some_and(|was| *was != stands);
        if theirs && stands != wanted {
            kept.push(key.to_string());
        } else if wanted.is_null() {
            own.remove(key);
        } else {
            own.insert(key.to_string(), wanted);
        }
    }
    let out = serde_json::from_value(Value::Object(own)).unwrap_or_else(|_| now.clone());
    (out, kept)
}

#[cfg(test)]
mod tests {
    use super::super::{Mapping, Pick};
    use super::*;

    #[test]
    fn a_new_import_goes_round_what_its_author_changed() {
        let set = Set {
            coverage: [2.0, 1.0],
            base_color: Some(Pick {
                source: "a".into(),
                channel: Default::default(),
                invert: false,
            }),
            ..Set::default()
        };
        let file = |slot: Slot| format!("assets/{}.png", slot.suffix());
        let first = set.material(&SurfaceMaterial::default(), file);
        let record = made(&first);
        assert_eq!(first.tiling, [0.5, 1.0]);

        let mut theirs = first.clone();
        theirs.roughness = 0.3;
        theirs.emissive = "#FF0000".into();
        theirs.detail.stochastic = true;
        let wider = Set {
            coverage: [4.0, 4.0],
            mapping: Mapping::World,
            ..set
        };
        let next = wider.material(&theirs, file);
        let (out, kept) = merge(&theirs, &record, &next);
        assert_eq!(kept, ["roughness"]);
        assert_eq!(out.roughness, 0.3);
        assert_eq!(out.tiling, [0.25, 0.25]);
        assert!(out.box_projection && out.detail.stochastic);
        assert_eq!(out.emissive, "#FF0000");
        // Nothing to keep where nobody touched it.
        assert!(
            merge(&first, &record, &wider.material(&first, file))
                .1
                .is_empty()
        );
    }
}

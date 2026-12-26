//! Bounded visual tile descriptors and asynchronous visibility feedback.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MAX_TILES: usize = 512;
pub const MAX_NAME_BYTES: usize = 128;

/// A visual handoff is local to one plugin. It never delays physics changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeshHandoff {
    pub group: String,
    pub phase: Phase,
    #[serde(default)]
    pub names: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Keep a render-only copy of these static meshes before removal.
    Hold,
    /// Keep a partial replacement out of the draw list.
    Stage,
    /// Show the complete replacement once uploaded. Empty drops the copy.
    Show,
}

impl MeshHandoff {
    pub fn check(&self) -> Result<(), String> {
        let mut seen = BTreeSet::new();
        if self.group.is_empty()
            || self.group.len() > MAX_NAME_BYTES
            || self.names.len() > MAX_TILES
            || (self.names.is_empty() && self.phase != Phase::Show)
            || self
                .names
                .iter()
                .any(|name| name.is_empty() || name.len() > MAX_NAME_BYTES || !seen.insert(name))
        {
            return Err("Invalid mesh handoff: name a group and up to 512 unique meshes using 1 to 128 bytes per name".into());
        }
        Ok(())
    }
}

/// A visual job's conservative bounds in world coordinates, independent of meshes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tile {
    pub id: String,
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// Replaces a plugin's named request set. An empty set removes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileSet {
    pub name: String,
    pub generation: u64,
    pub revision: u64,
    pub tiles: Vec<Tile>,
}
impl TileSet {
    pub fn check(&self) -> Result<(), String> {
        let valid_name = |s: &str| !s.is_empty() && s.len() <= MAX_NAME_BYTES;
        if !valid_name(&self.name) || self.tiles.len() > MAX_TILES {
            return Err("LOD tile set needs a bounded name and at most 512 tiles".into());
        }
        let mut seen = BTreeSet::new();
        for tile in &self.tiles {
            if !valid_name(&tile.id) || !seen.insert(&tile.id) {
                return Err("LOD tile ids must be bounded, nonempty and unique".into());
            }
            if !(0..3).all(|a| {
                tile.min[a].is_finite() && tile.max[a].is_finite() && tile.min[a] < tile.max[a]
            }) {
                return Err("LOD tile bounds must be finite with positive extent".into());
            }
        }
        Ok(())
    }
}

/// Advisory job priorities. Missing feedback always permits CPU scheduling.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Feedback {
    pub name: String,
    pub generation: u64,
    pub revision: u64,
    pub visible: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_show_may_be_empty_and_a_group_is_bounded() {
        let mut change = MeshHandoff {
            group: "west".into(),
            phase: Phase::Show,
            names: vec![],
        };
        assert!(change.check().is_ok());
        for phase in [Phase::Hold, Phase::Stage] {
            change.phase = phase;
            assert!(change.check().is_err());
        }
        change.names = vec!["near".into(), "far".into()];
        assert!(change.check().is_ok());
        change.names.push("near".into());
        assert!(change.check().is_err());
        change.names = (0..=MAX_TILES).map(|i| i.to_string()).collect();
        assert!(change.check().is_err());
        change.names = vec!["x".repeat(MAX_NAME_BYTES + 1)];
        assert!(change.check().is_err());
        change.names.clear();
        change.phase = Phase::Show;
        change.group.clear();
        assert!(change.check().is_err());
    }

    #[test]
    fn tile_sets_validate_identity_bounds_duplicates_and_limits() {
        let mut set = TileSet {
            name: "terrain".into(),
            generation: 1,
            revision: 2,
            tiles: vec![Tile {
                id: "0/0/0/0".into(),
                min: [0.; 3],
                max: [1.; 3],
            }],
        };
        set.check().unwrap();
        assert_eq!(
            serde_json::from_value::<TileSet>(serde_json::to_value(&set).unwrap()).unwrap(),
            set
        );
        set.tiles.push(set.tiles[0].clone());
        assert!(set.check().is_err());
        set.tiles.pop();
        set.tiles[0].max[0] = f32::NAN;
        assert!(set.check().is_err());
        set.tiles[0].max[0] = 0.;
        assert!(set.check().is_err());
        set.tiles[0].max[0] = 1.;
        set.tiles[0].id = "x".repeat(MAX_NAME_BYTES + 1);
        assert!(set.check().is_err());
        set.tiles = (0..=MAX_TILES)
            .map(|i| Tile {
                id: i.to_string(),
                min: [0.; 3],
                max: [1.; 3],
            })
            .collect();
        assert!(set.check().is_err());
        set.tiles.clear();
        set.check().unwrap();
    }
}

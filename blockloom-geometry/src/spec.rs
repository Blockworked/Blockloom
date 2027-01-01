//! What an author asks for, and what a bake was made from.

use serde::{Deserialize, Serialize};

/// What an author picks.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Triangles in a cluster.
    pub cluster: u16,
    /// How much shading counts against shape when triangles are dropped.
    pub normals: f32,
    /// How much textures count.
    pub textures: f32,
    /// Refuse a simpler group whose faces pass through each other.
    pub thin: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cluster: 384,
            normals: 0.5,
            textures: 0.5,
            thin: true,
        }
    }
}

impl Settings {
    pub fn check(&self) -> Result<(), String> {
        if !(64..=4096).contains(&self.cluster) {
            return Err("A cluster holds 64 to 4096 triangles".into());
        }
        let weight = |v: f32| (0.0..=10.0).contains(&v);
        if !weight(self.normals) || !weight(self.textures) {
            return Err("Shading and texture weights go from 0 to 10".into());
        }
        Ok(())
    }
}

/// One file the bake read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    /// As the model names it. Empty for the model itself.
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}

/// Why a model keeps its ordinary drawing, and what would change that.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    pub why: String,
    pub fix: String,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{}: {}", self.why, self.fix)
    }
}

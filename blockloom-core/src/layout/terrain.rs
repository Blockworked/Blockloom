//! An optional buildable cell mask over the same value field as VOXEL.
use super::{Issue, Spec};
use blockloom_plugin_api::generation::lattice;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    pub scale: u8,
    pub minimum: u8,
}

impl Default for Site {
    fn default() -> Self {
        Self {
            scale: 3,
            minimum: 25,
        }
    }
}

impl Site {
    // One sample per room. North on the plan points toward negative Z.
    fn level(self, seed: u32, [x, y]: [i32; 2]) -> u8 {
        let sample = lattice::field(seed, x as f32, -(y as f32), self.scale as f32);
        ((sample + 1.) * 50.).round() as u8
    }

    pub(super) fn admits(self, seed: u32, cell: [i32; 2]) -> bool {
        self.level(seed, cell) >= self.minimum
    }
}

pub(super) fn site(spec: &Spec) -> Option<Site> {
    spec.intent.as_ref().and_then(|i| i.site)
}

pub(super) fn check(spec: &Spec) -> Result<BTreeMap<String, u8>, Issue> {
    let mut levels = BTreeMap::new();
    let Some(site) = site(spec) else {
        return Ok(levels);
    };
    if !(1..=32).contains(&site.scale) || site.minimum > 100 {
        return Err(Issue::invalid(
            "Terrain",
            "Use a scale of 1 to 32 rooms and a minimum level of 0 to 100",
        ));
    }
    for r in &spec.rooms {
        if spec.arrange && !r.pinned {
            continue;
        }
        let level = site.level(spec.seed, r.cell);
        if level < site.minimum {
            return Err(Issue::impossible(
                &r.id,
                format!(
                    "Terrain level {level} is below {} at ({}, {}): lower the minimum, change the seed or move this room",
                    site.minimum, r.cell[0], r.cell[1]
                ),
            ));
        }
        levels.insert(r.id.clone(), level);
    }
    Ok(levels)
}

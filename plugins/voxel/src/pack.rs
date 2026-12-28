//! Project-local overrides only affect drawing. Saves retain the original block set.
use serde::Deserialize;
use std::collections::BTreeMap;
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Tile {
    pub file: String,
    pub tint: [f32; 3],
}
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Pack {
    #[serde(default)]
    pub ui: bool,
    blocks: BTreeMap<String, BTreeMap<String, Tile>>,
    pub pixels: BTreeMap<String, Vec<u8>>,
}
impl Pack {
    pub fn load(host: &crate::Host) -> Self {
        let Ok(text) = crate::read_asset(host, "assets/.local-pack/terrain.json") else {
            return Self::default();
        };
        let Ok(pack) = blockloom_plugin_sdk::serde_json::from_str::<Self>(&text) else {
            return Self::default();
        };
        if pack.pixels.values().any(|p| p.len() != 1024)
            || pack.blocks.values().flat_map(|v| v.values()).any(|t| {
                !pack.pixels.contains_key(&t.file)
                    || !t
                        .file
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    || t.file.is_empty()
                    || t.file.len() > 80
            })
        {
            return Self::default();
        }
        host.info("Local terrain textures enabled");
        pack
    }
    pub fn textures(&self, name: &str) -> Option<BTreeMap<String, String>> {
        Some(
            self.blocks
                .get(name)?
                .iter()
                .map(|(face, t)| (face.clone(), format!("assets/.local-pack/{}.png", t.file)))
                .collect(),
        )
    }
    pub fn tile(&self, name: &str, face: &str) -> Option<&Tile> {
        let set = self.blocks.get(name)?;
        set.get(face).or_else(|| set.get("all"))
    }
}

// Only natural top faces turn. Keep sides, undersides and crafted grain aligned.
pub fn turns(id: u16, top: bool) -> bool {
    top && matches!(id, 1..=6 | 15..=18 | 27)
}

// The same cell hash drives distant faces in blocks.wesl.
pub fn orientation(seed: u32, cell: [i32; 3], turn: bool) -> u8 {
    if !turn {
        return 0;
    }
    cell_hash(seed, cell) as u8 & 3
}

pub(crate) fn cell_hash(seed: u32, cell: [i32; 3]) -> u32 {
    let [x, y, z] = cell.map(|n| n as u32);
    let mut h =
        seed ^ x.wrapping_mul(0x8da6b343) ^ y.wrapping_mul(0xd8163841) ^ z.wrapping_mul(0xcb1ab31f);
    h = (h ^ (h >> 16)).wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seeded_faces_follow_material_rules() {
        let samples = |seed| {
            (8180..8244)
                .map(|x| orientation(seed, [x, 45, 8208], true))
                .collect::<Vec<_>>()
        };
        assert_eq!(samples(1), samples(1));
        assert_ne!(samples(1), samples(2));
        for turn in 0..4 {
            assert!(samples(1).contains(&turn));
        }
        for id in 1..=32 {
            for axis in 0..3 {
                for sign in [-1, 1] {
                    let top = axis == 1 && sign == 1;
                    let enabled = turns(id, top);
                    assert_eq!(
                        enabled,
                        top && matches!(id, 1 | 2 | 3 | 4 | 5 | 6 | 15 | 16 | 17 | 18 | 27)
                    );
                    if !enabled {
                        for x in 0..100 {
                            assert_eq!(orientation(23, [x, 1, 0], enabled), 0);
                        }
                    }
                }
            }
        }
    }
}

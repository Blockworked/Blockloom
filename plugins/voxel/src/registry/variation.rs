//! Explicit, isotropic face art. The cell's four-bit key is shared with greedy merging.
use super::{BlockDef, BlockModel};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Variation {
    #[serde(default = "tops")]
    faces: Vec<String>,
    #[serde(default)]
    turns: bool,
    #[serde(default)]
    pub(super) tiles: Vec<String>,
}

fn tops() -> Vec<String> {
    vec!["top".into()]
}

fn bit(face: &str) -> u8 {
    match face {
        "top" => 1,
        "bottom" => 2,
        "side" => 4,
        _ => 0,
    }
}

impl Variation {
    pub(super) fn check(&self, def: &BlockDef) -> Result<(), String> {
        if def.appearance.is_some()
            || matches!(def.model, BlockModel::Mesh { .. })
            || def.fluid.is_some()
        {
            return Err("Incompatible texture variation: use tiled solids without connected textures or mesh UVs".into());
        }
        if self.faces.is_empty() || self.faces.len() > 3 {
            return Err(
                "Missing or excessive variation faces: list top, bottom or side once each".into(),
            );
        }
        let mut mask = 0;
        for name in &self.faces {
            let face = bit(name);
            if face == 0 || face & mask != 0 {
                return Err(format!(
                    "Invalid variation face {name}: use top, bottom or side once each"
                ));
            }
            mask |= face;
            let base = def.texture_face(name).ok_or_else(|| {
                format!("Missing base texture for {name}: set textures.{name} or textures.all")
            })?;
            if self.tiles.iter().any(|tile| tile == base) {
                return Err(format!(
                    "Duplicate variation on {name}: omit the base tile from texture_variation.tiles"
                ));
            }
        }
        if !self.turns && self.tiles.is_empty() {
            return Err("Empty texture variation: enable turns or provide alternate tiles".into());
        }
        if self.tiles.len() > 3
            || self
                .tiles
                .iter()
                .enumerate()
                .any(|(i, t)| t.trim().is_empty() || t.len() > 256 || self.tiles[..i].contains(t))
        {
            return Err(
                "Invalid alternate tiles: give up to three distinct paths of 1 to 256 bytes".into(),
            );
        }
        Ok(())
    }

    pub(super) fn rule(&self) -> Rule {
        Rule {
            faces: self.faces.iter().fold(0, |m, f| m | bit(f)),
            turns: self.turns,
            count: 1 + self.tiles.len() as u8,
        }
    }

    pub(crate) fn tile(&self, key: u8) -> Option<&str> {
        let index = (key >> 2).checked_sub(1)?;
        self.tiles.get(usize::from(index)).map(String::as_str)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Rule {
    faces: u8,
    turns: bool,
    count: u8,
}

impl Rule {
    pub(super) fn key(self, seed: u32, cell: [i32; 3], face: &str) -> u8 {
        if self.faces & bit(face) == 0 {
            return 0;
        }
        let h = crate::pack::cell_hash(seed, cell);
        let turn = if self.turns { h as u8 & 3 } else { 0 };
        turn | ((((h >> 2) % u32::from(self.count)) as u8) << 2)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Registry;
    use blockloom_plugin_sdk::{Value, json};

    #[test]
    fn seeded_tile_choices_are_opt_in_and_do_not_touch_unselected_faces() {
        let reg = Registry::parse(&[
            json!({"name":"grass_tile","id":8,"textures":{"all":"base.png"},
                "texture_variation":{"turns":true,"tiles":["a.png","b.png","c.png"]}})
            .to_string(),
            json!({"name":"fixed","id":9,"textures":{"all":"base.png"}}).to_string(),
            json!({"name":"siding","id":10,"textures":{"side":"base.png"},
                "texture_variation":{"faces":["side"],"tiles":["a.png"]}})
            .to_string(),
        ])
        .unwrap();
        assert_eq!(
            reg.texture_layers(),
            ["a.png", "b.png", "base.png", "c.png"]
        );
        let sequence = |seed| {
            let looks = reg.looks_at(seed);
            (-80..80)
                .map(|x| {
                    let cell = [x, 5, -33];
                    assert_eq!(looks.variation(9, cell, "top"), None);
                    assert_eq!(looks.variation(8, cell, "bottom"), Some(0));
                    assert_eq!(looks.variation(8, cell, "side"), Some(0));
                    assert!(matches!(looks.variation(10, cell, "side"), Some(0 | 4)));
                    looks.variation(8, cell, "top").unwrap()
                })
                .collect::<Vec<_>>()
        };
        let keys = sequence(-3);
        assert_eq!(keys, sequence(-3));
        assert_ne!(keys, sequence(-3 + (1i64 << 32)));
        assert!((0..16).all(|n| keys.contains(&n)));
    }

    #[test]
    fn bad_rules_never_fall_back_to_plain_tiles() {
        let parse = |rule: Value, additions: Value| {
            let mut def = json!({"name":"grass_tile","id":8,"textures":{"top":"base.png"},
                "texture_variation":rule});
            def.as_object_mut()
                .unwrap()
                .extend(additions.as_object().unwrap().clone());
            Registry::parse(&[def.to_string()])
        };
        for bad in [
            json!({}),
            json!({"turn":true}),
            json!({"turns":"yes"}),
            json!({"faces":["side"],"turns":true}),
            json!({"faces":["top","top"],"turns":true}),
            json!({"tiles":["a","a"]}),
            json!({"tiles":["base.png"]}),
            json!({"tiles":[""]}),
            json!({"tiles":["a","b","c","d"]}),
        ] {
            assert!(parse(bad.clone(), json!({})).is_err(), "{bad}");
        }
        for bad in [
            json!({"appearance":{"tiles":vec!["a";16]}}),
            json!({"model":{"kind":"mesh","positions":[0,0,0,1,0,0,0,1,0]}}),
        ] {
            let err = parse(json!({"turns":true}), bad).unwrap_err();
            assert!(err.contains("Incompatible texture variation"), "{err}");
        }
        let ok = parse(
            json!({"turns":true}),
            json!({"properties":{"carved":[false,true]},
            "variants":[{"when":{"carved":true},"texture_variation":null}]}),
        )
        .unwrap();
        assert!(ok.get(8).unwrap().texture_variation.is_some());
        assert!(ok.get(9).unwrap().texture_variation.is_none());
    }
}

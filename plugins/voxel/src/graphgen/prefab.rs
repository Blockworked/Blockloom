//! Prefabs: `.blockworld` files a graph places as props or structures, so a
//! building is made by hand instead of described by nodes.

use super::{Builder, num, unit};
use crate::blockworld;
use crate::grid::{Block, KEEP, SECTION};
use blockloom_plugin_sdk::serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Prefabs by asset path, read before the graph that names them.
pub type Prefabs = BTreeMap<String, Arc<Prefab>>;

/// The most cells a prefab spans on one side.
const MAX_SIDE: i32 = super::structures::MAX_SIZE as i32;

/// Authored cells, measured from the bottom centre of the box they fill.
/// A cell cleared by hand is kept as air; an untouched one is left out.
pub struct Prefab {
    pub cells: Vec<([i32; 3], Block)>,
    pub lo: [i32; 3],
    pub hi: [i32; 3],
    hash: u64,
}

impl std::fmt::Debug for Prefab {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Prefab({:016x})", self.hash)
    }
}

impl Prefab {
    /// Reads the bytes of a `.blockworld`.
    pub fn read(bytes: &[u8]) -> Result<Prefab, String> {
        let (header, regions) = blockworld::decode(bytes)?;
        if header.get("registry").is_some() {
            return Err(
                "A named-state world cannot be a prefab yet: use it as the world file".into(),
            );
        }
        if !regions.shapes.is_empty() || !regions.densities.is_empty() {
            return Err("a prefab holds whole blocks: remove its shaped or smooth cells".into());
        }
        let mut cells = Vec::new();
        for page in &regions.pages {
            let mut at = 0;
            for (count, block) in &page.runs {
                if *block != KEEP {
                    for i in at..at + i32::from(*count) {
                        let local = [i % SECTION, i / SECTION % SECTION, i / (SECTION * SECTION)];
                        let cell = [0, 1, 2].map(|a| page.chunk[a] * SECTION + local[a]);
                        cells.push((cell, *block));
                    }
                }
                at += i32::from(*count);
            }
        }
        Prefab::of(cells)
    }

    pub fn of(mut cells: Vec<([i32; 3], Block)>) -> Result<Prefab, String> {
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        for (c, _) in &cells {
            for a in 0..3 {
                lo[a] = lo[a].min(c[a]);
                hi[a] = hi[a].max(c[a]);
            }
        }
        if cells.is_empty() {
            return Err("a prefab needs at least one block".into());
        }
        if (0..3).any(|a| hi[a] - lo[a] >= MAX_SIDE) {
            return Err(format!("a prefab is at most {MAX_SIDE} cells on a side"));
        }
        let from = [
            (lo[0] + hi[0]).div_euclid(2),
            lo[1],
            (lo[2] + hi[2]).div_euclid(2),
        ];
        for (c, _) in &mut cells {
            *c = [0, 1, 2].map(|a| c[a] - from[a]);
        }
        cells.sort();
        // FNV-1a, stable across builds like the graph's own id.
        let hash = cells
            .iter()
            .flat_map(|(c, b)| [c[0], c[1], c[2], i32::from(*b)])
            .fold(0xcbf2_9ce4_8422_2325, |h: u64, v| {
                (h ^ u64::from(v as u32)).wrapping_mul(0x0000_0100_0000_01b3)
            });
        Ok(Prefab {
            lo: [0, 1, 2].map(|a| lo[a] - from[a]),
            hi: [0, 1, 2].map(|a| hi[a] - from[a]),
            cells,
            hash,
        })
    }

    /// The highest block id it holds.
    pub fn highest(&self) -> Block {
        self.cells.iter().map(|(_, b)| *b).max().unwrap_or(0)
    }
}

/// One prefab out of a weighted list.
#[derive(Debug, Clone)]
pub(super) struct Pick {
    options: Vec<(f64, Arc<Prefab>)>,
}

impl Pick {
    pub fn choose(&self, roll: u32) -> &Prefab {
        let total: f64 = self.options.iter().map(|(w, _)| w).sum();
        let mut roll = unit(roll.wrapping_mul(0x9e37_79b1)) * total;
        for (w, p) in &self.options {
            if roll < *w {
                return p;
            }
            roll -= w;
        }
        &self.options[self.options.len() - 1].1
    }

    /// The box every option fits in.
    pub fn bounds(&self) -> ([i32; 3], [i32; 3]) {
        let first = &self.options[0].1;
        self.options
            .iter()
            .fold((first.lo, first.hi), |(lo, hi), (_, p)| {
                (
                    [0, 1, 2].map(|a| lo[a].min(p.lo[a])),
                    [0, 1, 2].map(|a| hi[a].max(p.hi[a])),
                )
            })
    }
}

/// Every prefab path a `.blockgen` names, once each.
pub fn paths(text: &str) -> Vec<String> {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(map) => {
                if v["type"] == "prefab" {
                    let one = v["file"].as_str();
                    let many = v["files"].as_array().into_iter().flatten();
                    out.extend(
                        one.into_iter()
                            .chain(many.filter_map(|f| f["file"].as_str()))
                            .map(str::to_string),
                    );
                }
                map.values().for_each(|v| walk(v, out));
            }
            Value::Array(list) => list.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Ok(doc) = blockloom_plugin_sdk::serde_json::from_str::<Value>(text) {
        walk(&doc, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

impl Builder<'_> {
    /// `{"file": path}`, or `{"files": [{"file", "weight"}]}` to pick one.
    pub(super) fn prefab(&mut self, v: &Value) -> Result<Pick, String> {
        let list = match (v.get("file"), v["files"].as_array()) {
            (Some(Value::String(_)), None) => vec![v.clone()],
            (None, Some(list)) if !list.is_empty() => list.clone(),
            _ => return Err("a prefab names a file, or a list of files".into()),
        };
        let mut options = Vec::new();
        for f in &list {
            let path = f["file"]
                .as_str()
                .ok_or("a prefab file is a .blockworld path")?;
            let prefab = self
                .prefabs
                .get(path)
                .cloned()
                .ok_or_else(|| format!("prefab {path} isn't loaded: check the path"))?;
            // The id must follow the cells, so the file's hash goes in with
            // the block names, a quarter at a time.
            for i in 0..4 {
                self.used
                    .borrow_mut()
                    .insert(format!("{path}#{i}"), (prefab.hash >> (16 * i)) as Block);
            }
            options.push((num(f, "weight", 1.0)?.max(0.0), prefab));
        }
        Ok(Pick { options })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{parse, parse_with, tests::blocks};
    use super::*;
    use crate::grid::{Page, SECTION_CELLS};

    fn file(cells: &[(usize, Block)]) -> Vec<u8> {
        let mut page = vec![KEEP; SECTION_CELLS];
        for (i, block) in cells {
            page[*i] = *block;
        }
        let regions = blockworld::Regions {
            pages: vec![Page {
                chunk: [-1, 4, 0],
                runs: blockworld::runs(&page),
            }],
            ..Default::default()
        };
        blockworld::encode(&regions, &blockworld::header([0; 3], [32; 3], "empty", 0))
    }

    #[test]
    fn a_blockworld_reads_from_its_bottom_centre_with_cleared_cells_kept() {
        // Cells 3..=5 across, two high, one of them cleared by hand.
        let bytes = file(&[(3, 1), (4, 2), (5, 1), (36, 0)]);
        let prefab = Prefab::read(&bytes).unwrap();
        assert_eq!((prefab.lo, prefab.hi), ([-1, 0, 0], [1, 1, 0]));
        assert!(prefab.cells.contains(&([0, 0, 0], 2)));
        assert!(prefab.cells.contains(&([0, 1, 0], 0)));
        assert_eq!(prefab.cells.len(), 4);
        assert_eq!(prefab.highest(), 2);
        assert!(
            Prefab::read(&file(&[]))
                .err()
                .unwrap()
                .contains("at least one block")
        );
    }

    #[test]
    fn a_prefab_prop_follows_its_file_and_names_what_is_missing() {
        let text = r#"{"biomes": [{"name": "a", "terrain": {"type": "less", "inputs": [{"type": "y"}, 5]}, "materials": {"type": "solidity", "solid": "stone"},
          "props": [{"positions": {"type": "list", "points": [[8, 8]]}, "prop": {"type": "prefab", "files": [{"file": "a.blockworld", "weight": 2}]}}]}]}"#;
        assert_eq!(paths(text), ["a.blockworld"]);
        let missing = parse(text, 1, &blocks).err().unwrap();
        assert!(missing.contains("a.blockworld isn't loaded"), "{missing}");
        let graph = |cells: &[(usize, Block)]| {
            let prefab = Arc::new(Prefab::read(&file(cells)).unwrap());
            parse_with(
                text,
                1,
                &blocks,
                &Prefabs::from([("a.blockworld".into(), prefab)]),
            )
            .unwrap()
        };
        let (one, two) = (graph(&[(0, 9)]), graph(&[(0, 9), (32, 9)]));
        assert_ne!(one.generator_id(), two.generator_id());
        let page = two.page(1, [0, 0, 0]).unwrap();
        assert_eq!([4, 5, 6, 7].map(|y| page.local([8, y, 8])), [1, 9, 9, 0]);
    }
}

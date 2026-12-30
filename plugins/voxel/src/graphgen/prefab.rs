//! Hand-built worlds and selection stamps placed as props or structures.

use super::{Builder, num, unit};
use crate::grid::{Block, KEEP, SECTION};
use crate::{assembly::turn_cell, blockworld};
use blockloom_plugin_sdk::serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) mod pins;

/// Prefabs by asset path, read before the graph that names them.
pub type Prefabs = BTreeMap<String, Arc<Prefab>>;

/// The most cells a prefab spans on one side.
const MAX_SIDE: i32 = super::structures::MAX_SIZE as i32;

type Cells = Vec<([i32; 3], Block)>;
type Turns = [Result<Cells, String>; 3];

struct Stamp {
    path: String,
    text: String,
    turns: Turns,
}

/// Worlds anchor at bottom centre. Stamps keep the author's pivot and bounds.
/// Cleared cells contain air. Untouched cells are absent.
pub struct Prefab {
    pub cells: Cells,
    pub lo: [i32; 3],
    pub hi: [i32; 3],
    hash: u64,
    stamp: Option<Box<Stamp>>,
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
            stamp: None,
        })
    }

    pub(crate) fn stamp(
        path: &str,
        text: String,
        lo: [i32; 3],
        hi: [i32; 3],
        cells: Cells,
        rotations: Turns,
        palette: &crate::solid::Dictionary,
    ) -> Result<Self, String> {
        // Pin resolved geometry and bindings, independent of JSON formatting and slot order.
        let variants = rotations.each_ref().map(|r| r.as_ref().ok());
        let data = blockloom_plugin_sdk::serde_json::to_vec(&(lo, hi, &cells, palette, variants))
            .map_err(|e| format!("Cannot read stamp states ({e}): check the block set"))?;
        let hash = data.into_iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| {
            (h ^ u64::from(v)).wrapping_mul(0x0000_0100_0000_01b3)
        });
        Ok(Self {
            lo,
            hi,
            cells,
            hash,
            stamp: Some(Box::new(Stamp {
                path: path.into(),
                text,
                turns: rotations,
            })),
        })
    }

    fn oriented(&self, turns: u8) -> Result<(&Cells, i32), String> {
        match (&self.stamp, turns) {
            (_, 0) => Ok((&self.cells, 0)),
            (None, n) => Ok((&self.cells, i32::from(n))),
            (Some(source), n) => source.turns[usize::from(n - 1)]
                .as_ref()
                .map(|cells| (cells, 0))
                .map_err(Clone::clone),
        }
    }

    /// Its cells after `turns` quarter turns, or `None` when one of its
    /// blocks has no such facing.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn turned(&self, turns: u8) -> Option<Vec<([i32; 3], Block)>> {
        let (cells, yaw) = self.oriented(turns % 4).ok()?;
        Some(
            cells
                .iter()
                .map(|&(at, id)| (turn_cell(at, yaw), id))
                .collect(),
        )
    }

    /// The highest block id it holds.
    pub fn highest(&self) -> Block {
        self.cells.iter().map(|(_, b)| *b).max().unwrap_or(0)
    }
}

/// One prefab out of a weighted list.
#[derive(Debug, Clone)]
pub(super) struct Pick {
    options: Vec<OptionFile>,
    turns: u8,
}

#[derive(Debug, Clone)]
struct OptionFile {
    key: String,
    weight: f64,
    prefab: Arc<Prefab>,
}

impl Pick {
    pub(super) fn stamp_size(&self) -> u64 {
        self.options
            .iter()
            .filter(|opt| opt.prefab.stamp.is_some())
            .map(|opt| opt.prefab.cells.len() as u64)
            .max()
            .unwrap_or_default()
    }

    pub(super) fn check_prop(&self) -> Result<(), String> {
        for OptionFile { prefab, .. } in &self.options {
            if let Some(stamp) = &prefab.stamp
                && prefab.cells.iter().any(|(_, block)| *block == 0)
            {
                return Err(format!(
                    "{} clears cells: put the stamp in a structure so the opening is reserved",
                    stamp.path
                ));
            }
        }
        Ok(())
    }

    pub(super) fn source(&self, roll: u32, plan_turn: u8) -> Value {
        let selected = self.choose(roll);
        let key = &selected.key;
        let choice = &selected.prefab;
        let file = choice.stamp.as_ref().map_or(key, |s| &s.path);
        blockloom_plugin_sdk::serde_json::json!({
            "key":key,
            "file":file, "hash":format!("{:016x}",choice.hash),
            "turns":self.yaw(plan_turn), "cells":choice.cells.len(),
            "from":choice.lo, "to":choice.hi,
        })
    }

    fn yaw(&self, plan_turn: u8) -> u8 {
        // Structure plans turn clockwise. Stamps use positive yaw.
        (self.turns + 4 - plan_turn) % 4
    }

    fn choose(&self, roll: u32) -> &OptionFile {
        let total: f64 = self.options.iter().map(|f| f.weight).sum();
        let mut roll = unit(roll.wrapping_mul(0x9e37_79b1)) * total;
        for entry in &self.options {
            if roll < entry.weight {
                return entry;
            }
            roll -= entry.weight;
        }
        &self.options[self.options.len() - 1]
    }

    pub fn cells(&self, roll: u32, plan_turn: u8) -> impl Iterator<Item = ([i32; 3], Block)> {
        let turns = self.yaw(plan_turn);
        let (cells, yaw) = self
            .choose(roll)
            .prefab
            .oriented(turns)
            .expect("validated prefab turn");
        cells.iter().map(move |&(at, id)| (turn_cell(at, yaw), id))
    }

    /// The box every option fits in, before the plan's rotation.
    pub fn bounds(&self) -> ([i32; 3], [i32; 3]) {
        let first = &self.options[0].prefab;
        let (lo, hi) = self
            .options
            .iter()
            .fold((first.lo, first.hi), |(lo, hi), entry| {
                let p = &entry.prefab;
                (
                    [0, 1, 2].map(|a| lo[a].min(p.lo[a])),
                    [0, 1, 2].map(|a| hi[a].max(p.hi[a])),
                )
            });
        let a = turn_cell(lo, self.turns.into());
        let b = turn_cell(hi, self.turns.into());
        (
            [0, 1, 2].map(|i| a[i].min(b[i])),
            [0, 1, 2].map(|i| a[i].max(b[i])),
        )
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
    pub(super) fn prefab(&mut self, v: &Value, rotate: bool) -> Result<Pick, String> {
        let turns = match v.get("turns") {
            None => 0,
            Some(x) => {
                x.as_u64()
                    .filter(|&n| n < 4)
                    .ok_or("Invalid prefab turns: use 0 to 3 quarter turns")? as u8
            }
        };
        let list = match (v.get("file"), v["files"].as_array()) {
            (Some(Value::String(_)), None) => vec![v.clone()],
            (None, Some(list)) if !list.is_empty() => list.clone(),
            _ => return Err("a prefab names a file, or a list of files".into()),
        };
        let mut options = Vec::new();
        for f in &list {
            let path = f["file"]
                .as_str()
                .ok_or("Missing prefab file: choose a .blockworld or .blockstamp asset")?;
            let prefab = self
                .prefabs
                .get(path)
                .cloned()
                .ok_or_else(|| format!("prefab {path} isn't loaded: check the path"))?;
            for turn in 0..if rotate { 4 } else { 1 } {
                prefab
                    .oriented((turns + turn) % 4)
                    .map_err(|why| format!("prefab {path}: {why}"))?;
            }
            // The id must follow the cells, so the file's hash goes in with
            // the block names, a quarter at a time.
            for i in 0..4 {
                self.used
                    .borrow_mut()
                    .insert(format!("{path}#{i}"), (prefab.hash >> (16 * i)) as Block);
            }
            options.push(OptionFile {
                key: path.into(),
                weight: num(f, "weight", 1.0)?.max(0.0),
                prefab,
            });
        }
        Ok(Pick { options, turns })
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

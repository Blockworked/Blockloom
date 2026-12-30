//! Hand-built worlds and selection stamps placed as props or structures.

use super::{Builder, num, unit};
use crate::{Matter, turn_cell};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

pub mod pins;

/// Prefabs by asset path, read before the graph that names them.
pub type Prefabs = BTreeMap<String, Arc<Prefab>>;

/// The most cells a prefab spans on one side.
const MAX_SIDE: i32 = super::structures::MAX_SIZE as i32;

type Cells = Vec<([i32; 3], Matter)>;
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
    pub fn of(mut cells: Vec<([i32; 3], Matter)>) -> Result<Prefab, String> {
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

    /// An authored file whose quarter turns were worked out beforehand.
    /// `states` is what its blocks mean, so the id follows a renamed state.
    pub fn stamp(
        path: &str,
        text: String,
        lo: [i32; 3],
        hi: [i32; 3],
        cells: Cells,
        rotations: Turns,
        states: &impl serde::Serialize,
    ) -> Result<Self, String> {
        // Pin resolved geometry and bindings, independent of JSON formatting and slot order.
        let variants = rotations.each_ref().map(|r| r.as_ref().ok());
        let data = serde_json::to_vec(&(lo, hi, &cells, states, variants))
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

    /// Something with a size and no cells, for a world that builds it out of
    /// its own parts. `bytes` are what it is made of, so its name follows
    /// them.
    pub fn solid(lo: [i32; 3], hi: [i32; 3], bytes: &[u8]) -> Result<Prefab, String> {
        if (0..3).any(|a| hi[a] < lo[a] || hi[a] - lo[a] >= MAX_SIDE) {
            return Err(format!("a prefab is at most {MAX_SIDE} cells on a side"));
        }
        let size = lo.iter().chain(&hi).flat_map(|v| v.to_le_bytes());
        let hash = size
            .chain(bytes.iter().copied())
            .fold(0xcbf2_9ce4_8422_2325u64, |h, v| {
                (h ^ u64::from(v)).wrapping_mul(0x0000_0100_0000_01b3)
            });
        Ok(Prefab {
            cells: Vec::new(),
            lo,
            hi,
            hash,
            stamp: None,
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
    pub fn turned(&self, turns: u8) -> Option<Vec<([i32; 3], Matter)>> {
        let (cells, yaw) = self.oriented(turns % 4).ok()?;
        Some(
            cells
                .iter()
                .map(|&(at, id)| (turn_cell(at, yaw), id))
                .collect(),
        )
    }

    /// The highest block id it holds.
    pub fn highest(&self) -> Matter {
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
        serde_json::json!({
            "key":key,
            "file":file, "hash":format!("{:016x}",choice.hash),
            "turns":self.yaw(plan_turn), "cells":choice.cells.len(),
            "from":choice.lo, "to":choice.hi,
        })
    }

    /// The file a roll picks and how it is turned.
    pub(super) fn chosen(&self, roll: u32, plan_turn: u8) -> (&str, u8) {
        let choice = self.choose(roll);
        let stamp = choice.prefab.stamp.as_ref();
        (stamp.map_or(&choice.key, |s| &s.path), self.yaw(plan_turn))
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

    pub fn cells(&self, roll: u32, plan_turn: u8) -> impl Iterator<Item = ([i32; 3], Matter)> {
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
    if let Ok(doc) = serde_json::from_str::<Value>(text) {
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
                    .insert(format!("{path}#{i}"), (prefab.hash >> (16 * i)) as Matter);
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

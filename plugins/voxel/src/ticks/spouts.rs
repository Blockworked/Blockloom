//! A pocket can feed a neighbouring stream until its next fluid update.

use super::{Block, Cell, Grid, TickRules, Ticks};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use std::collections::BTreeMap;

type Spouts = BTreeMap<Cell, (Block, u64)>;

pub(super) fn serialize<S: Serializer>(map: &Spouts, s: S) -> Result<S::Ok, S::Error> {
    map.iter().collect::<Vec<_>>().serialize(s)
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Spouts, D::Error> {
    let mut map = Spouts::new();
    for (cell, pair) in Vec::<(Cell, (Block, u64))>::deserialize(d)? {
        if map.insert(cell, pair).is_some() {
            return Err(D::Error::custom(
                "Duplicate outlet: keep one fluid per cell",
            ));
        }
    }
    Ok(map)
}

impl Ticks {
    pub(crate) fn has_spouts(&self) -> bool {
        !self.spouts.is_empty()
    }

    pub(crate) fn check_spouts(&self, rules: &TickRules, grid: &Grid) -> Result<(), String> {
        for (&cell, &(base, until)) in &self.spouts {
            if !grid.contains(cell)
                || !rules.base_of.get(&base).is_some_and(|&family| {
                    (self.now..=self.now + u64::from(rules.fluids[family].rate)).contains(&until)
                })
            {
                return Err(format!(
                    "Invalid fluid outlet at {cell:?}: restore its family and deadline"
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn spout(&self, cell: Cell) -> Option<(Block, u64)> {
        self.spouts.get(&cell).copied()
    }

    pub(crate) fn set_spout(&mut self, cell: Cell, spout: Option<(Block, u64)>) {
        if let Some(pair) = spout.filter(|(_, until)| *until >= self.now) {
            self.spouts.insert(cell, pair);
        } else {
            self.spouts.remove(&cell);
        }
    }
}

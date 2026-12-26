//! Block entities: data that lives in one cell, such as a chest's slots.
//!
//! Legacy queries and writes create a record. Inspection can read the
//! declared slots before a record exists.

use crate::grid::{Block, Grid};
use crate::registry::{EntityDef, Registry};
use blockloom_plugin_sdk::{Value, json};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Entities a world may hold.
pub const MAX_ENTITIES: usize = 16384;
/// Bytes of free-form data one entity may hold, as JSON.
const MAX_DATA: usize = 4096;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stack {
    pub item: String,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockEntity {
    pub kind: String,
    #[serde(default)]
    pub data: BTreeMap<String, Value>,
    #[serde(default)]
    pub items: Vec<Option<Stack>>,
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Entities {
    #[serde(with = "cells")]
    by_cell: BTreeMap<[i32; 3], BlockEntity>,
    #[serde(skip)]
    defs: BTreeMap<Block, EntityDef>,
}

/// JSON maps need text keys, so cells save as `[[x, y, z], entity]` pairs.
mod cells {
    use super::BlockEntity;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::BTreeMap;

    pub fn serialize<S: Serializer>(
        map: &BTreeMap<[i32; 3], BlockEntity>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        map.iter().collect::<Vec<_>>().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<BTreeMap<[i32; 3], BlockEntity>, D::Error> {
        let mut map = BTreeMap::new();
        for (cell, entity) in Vec::<([i32; 3], BlockEntity)>::deserialize(d)? {
            if map.insert(cell, entity).is_some() {
                return Err(serde::de::Error::custom(
                    "Duplicate block entities: keep one inventory per cell",
                ));
            }
        }
        Ok(map)
    }
}

fn item_name(item: &str) -> Result<(), String> {
    if item.is_empty() || item.len() > 64 {
        return Err("an item name needs 1 to 64 characters".into());
    }
    Ok(())
}

impl Entities {
    pub(crate) fn check(&self, registry: &Registry, grid: &Grid) -> Result<(), String> {
        if self.len() > MAX_ENTITIES {
            return Err(format!(
                "Too many block entities: keep at most {MAX_ENTITIES}"
            ));
        }
        for (&cell, entity) in &self.by_cell {
            entity.check(registry, grid, cell)?;
        }
        Ok(())
    }

    pub fn attach(&mut self, registry: &Registry) {
        self.defs = registry
            .defs()
            .filter_map(|d| d.entity.clone().map(|e| (d.id, e)))
            .collect();
    }

    #[cfg(feature = "engine")]
    pub fn contains_key(&self, p: &[i32; 3]) -> bool {
        self.by_cell.contains_key(p)
    }
    pub fn len(&self) -> usize {
        self.by_cell.len()
    }

    /// A snapshot must never reserve a row or repair a conflicting one.
    pub(super) fn inspect(&self, cell: [i32; 3], block: Block) -> Result<Value, String> {
        let def = self
            .defs
            .get(&block)
            .ok_or("No block entity at this cell: choose a block with an entity definition")?;
        let empty;
        let entity = match self.peek(cell) {
            Some(row) if row.kind == def.kind => row,
            Some(_) => return Err(
                "Block entity kind conflicts with the saved record: restore the matching block definition".into()
            ),
            None => {
                empty = BlockEntity::empty(def);
                &empty
            }
        };
        Ok(
            json!({"kind":entity.kind, "data":entity.data, "items":entity.items,
            "contents":entity.contents()}),
        )
    }

    /// The entity at a cell, made fresh when the block there carries one.
    pub fn at(&mut self, cell: [i32; 3], block: Block) -> Result<&mut BlockEntity, String> {
        let def = self
            .defs
            .get(&block)
            .ok_or("no block entity lives in that cell")?;
        if self.by_cell.get(&cell).is_some_and(|e| e.kind != def.kind) {
            self.by_cell.remove(&cell);
        }
        if !self.by_cell.contains_key(&cell) && self.by_cell.len() >= MAX_ENTITIES {
            return Err(format!(
                "a world holds at most {MAX_ENTITIES} block entities"
            ));
        }
        Ok(self
            .by_cell
            .entry(cell)
            .or_insert_with(|| BlockEntity::empty(def)))
    }

    /// Drops entities in the box whose block no longer carries their kind.
    pub fn reconcile(
        &mut self,
        lo: [i32; 3],
        hi: [i32; 3],
        block_at: impl Fn([i32; 3]) -> Block,
    ) -> Vec<([i32; 3], BlockEntity)> {
        let gone: Vec<_> = self
            .by_cell
            .iter()
            .filter(|(c, e)| {
                (0..3).all(|a| (lo[a]..=hi[a]).contains(&c[a]))
                    && self
                        .defs
                        .get(&block_at(**c))
                        .is_none_or(|d| d.kind != e.kind)
            })
            .map(|(c, _)| *c)
            .collect();
        gone.into_iter()
            .map(|c| (c, self.by_cell.remove(&c).unwrap()))
            .collect()
    }

    pub fn clear(&mut self) {
        self.by_cell.clear();
    }

    pub(crate) fn peek(&self, cell: [i32; 3]) -> Option<&BlockEntity> {
        self.by_cell.get(&cell)
    }

    /// Lifts the entity at a cell out, to ride elsewhere.
    pub fn take_at(&mut self, cell: [i32; 3]) -> Option<BlockEntity> {
        self.by_cell.remove(&cell)
    }

    /// Sets an entity down at a cell, as it was.
    pub fn put_at(&mut self, cell: [i32; 3], entity: BlockEntity) {
        self.by_cell.insert(cell, entity);
    }
}

impl BlockEntity {
    fn empty(def: &EntityDef) -> Self {
        Self {
            kind: def.kind.clone(),
            data: BTreeMap::new(),
            items: vec![None; def.slots],
        }
    }

    fn limit(&self, registry: &Registry, block: Block) -> Option<(u32, u32)> {
        let def = registry.get(block)?.entity.as_ref()?;
        let limit = registry.inventory_limit(&self.kind, self.items.len())?;
        (def.kind == self.kind).then_some((def.stack, limit))
    }

    pub(crate) fn stack_limit(&self, registry: &Registry, block: Block) -> Result<u32, String> {
        self.limit(registry, block)
            .map(|(current, layout)| current.min(layout))
            .ok_or_else(|| {
                "Unknown inventory layout: restore the matching block definitions".into()
            })
    }

    pub(crate) fn check(
        &self,
        registry: &Registry,
        grid: &Grid,
        cell: [i32; 3],
    ) -> Result<(), String> {
        let Some((_, limit)) = self.limit(registry, grid.get(cell)) else {
            return Err(format!(
                "Invalid entity at {cell:?}: restore its block, kind and slots"
            ));
        };
        if self.data.keys().any(|key| key.is_empty() || key.len() > 64)
            || blockloom_plugin_sdk::json!(self.data).to_string().len() > MAX_DATA
        {
            return Err(format!(
                "Invalid entity data at {cell:?}: use short keys and at most {MAX_DATA} bytes"
            ));
        }
        for stack in self.items.iter().flatten() {
            if item_name(&stack.item).is_err() || !(1..=limit).contains(&stack.count) {
                return Err(format!(
                    "Invalid inventory at {cell:?}: restore named stacks of 1 to {limit} items"
                ));
            }
        }
        Ok(())
    }

    pub fn set_data(&mut self, key: &str, value: Value) -> Result<(), String> {
        if key.is_empty() || key.len() > 64 {
            return Err("a data key needs 1 to 64 characters".into());
        }
        let old = self.data.insert(key.to_string(), value);
        if blockloom_plugin_sdk::json!(self.data).to_string().len() > MAX_DATA {
            match old {
                Some(old) => self.data.insert(key.to_string(), old),
                None => self.data.remove(key),
            };
            return Err(format!(
                "a block entity holds at most {MAX_DATA} bytes of data"
            ));
        }
        Ok(())
    }

    /// Adds into matching stacks, then empty slots; answers what didn't fit.
    pub fn add(&mut self, item: &str, mut count: u32, stack: u32) -> Result<u32, String> {
        item_name(item)?;
        for pass in 0..2 {
            for slot in &mut self.items {
                if count == 0 {
                    return Ok(0);
                }
                match slot {
                    Some(s) if pass == 0 && s.item == item && s.count < stack => {
                        let n = count.min(stack - s.count);
                        s.count += n;
                        count -= n;
                    }
                    None if pass == 1 => {
                        let n = count.min(stack);
                        *slot = Some(Stack {
                            item: item.to_string(),
                            count: n,
                        });
                        count -= n;
                    }
                    _ => {}
                }
            }
        }
        Ok(count)
    }

    /// Takes up to `count`, last slots first; answers how many it took.
    pub fn take(&mut self, item: &str, mut count: u32) -> u32 {
        let wanted = count;
        for slot in self.items.iter_mut().rev() {
            if let Some(s) = slot
                && s.item == item
            {
                let n = count.min(s.count);
                s.count -= n;
                count -= n;
                if s.count == 0 {
                    *slot = None;
                }
            }
        }
        wanted - count
    }

    pub fn count(&self, item: &str) -> u32 {
        self.items
            .iter()
            .flatten()
            .filter(|s| item.is_empty() || s.item == item)
            .map(|s| s.count)
            .sum()
    }

    /// What it held, as `item xN` pairs.
    pub fn contents(&self) -> String {
        self.items
            .iter()
            .flatten()
            .map(|s| format!("{} x{}", s.item, s.count))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chest() -> (Registry, Entities) {
        let reg = Registry::parse(&[
            r#"{"name":"chest","id":40,"entity":{"kind":"chest","slots":3,"stack":10}}"#
                .to_string(),
        ])
        .unwrap();
        let mut e = Entities::default();
        e.attach(&reg);
        (reg, e)
    }

    #[test]
    fn inspection_at_capacity_can_read_both_stored_and_unclaimed_slots() {
        let (_, mut e) = chest();
        for i in 0..MAX_ENTITIES {
            e.at([(i % 128) as i32, 0, (i / 128) as i32], 40).unwrap();
        }
        let next = [128, 0, 0];
        let empty = e.inspect(next, 40).unwrap();
        assert_eq!(empty["items"], json!([null, null, null]));
        assert_eq!(empty["data"], json!({}));
        assert_eq!(e.len(), MAX_ENTITIES);
        assert!(e.at(next, 40).is_err());
        e.at([0; 3], 40).unwrap().add("stick", 7, 10).unwrap();
        assert_eq!(e.inspect([0; 3], 40).unwrap()["contents"], "stick x7");
        assert_eq!(e.len(), MAX_ENTITIES);
    }

    #[test]
    fn inspection_preserves_saved_slots_and_does_not_repair_or_expose_a_conflict() {
        let (_, mut e) = chest();
        let at = [-1, 0, 0];
        e.at(at, 40)
            .unwrap()
            .set_data("label", "private".into())
            .unwrap();
        let before = e.peek(at).unwrap().clone();
        let def = e.defs.get_mut(&40).unwrap();
        def.slots = 1;
        assert_eq!(
            e.inspect(at, 40).unwrap()["items"],
            json!([null, null, null])
        );
        e.defs.get_mut(&40).unwrap().kind = "other".into();
        let why = e.inspect(at, 40).unwrap_err();
        assert!(why.contains("conflicts") && !why.contains("private"));
        assert!(e.inspect(at, 1).is_err());
        assert_eq!(e.peek(at), Some(&before));
    }

    #[test]
    fn a_chest_fills_its_stacks_then_its_slots_and_gives_back_what_it_held() {
        let (reg, mut entities) = chest();
        assert!(entities.at([1, 1, 1], 1).is_err(), "stone carries nothing");
        let chest = entities.at([1, 1, 1], 40).unwrap();
        let stack = chest.stack_limit(&reg, 40).unwrap();
        assert_eq!(chest.add("apple", 15, stack).unwrap(), 0);
        assert_eq!(
            chest.add("stick", 20, stack).unwrap(),
            10,
            "one slot of ten left"
        );
        assert_eq!(chest.count("apple"), 15);
        assert_eq!(chest.take("apple", 12), 12);
        assert_eq!(chest.count(""), 13);
        chest.set_data("owner", "ada".into()).unwrap();
        assert!(chest.set_data("big", "x".repeat(5000).into()).is_err());
        assert_eq!(entities.reconcile([0; 3], [2; 3], |_| 40).len(), 0);
        let gone = entities.reconcile([0; 3], [2; 3], |_| 0);
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].1.contents(), "apple x3, stick x10");
        assert_eq!(gone[0].1.data["owner"], "ada");
        let saved = blockloom_plugin_sdk::json!({"e": entities.at([0, 0, 0], 40).map(|_| ()).ok()});
        assert!(saved["e"].is_null());
        let text = blockloom_plugin_sdk::serde_json::to_string(&entities).unwrap();
        let back: Entities = blockloom_plugin_sdk::serde_json::from_str(&text).unwrap();
        assert_eq!(back.len(), 1);
    }
}

//! Stable keys and budgets for graph references to authored stamps.

use super::{Prefabs, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) const MAX_FILES: usize = 64;
pub(crate) const MAX_BYTES: usize = 1 << 20;

fn is_stamp(value: &Value) -> bool {
    value["file"]
        .as_str()
        .is_some_and(|p| p.ends_with(".blockstamp"))
}

fn bind(v: &mut Value, input: &Prefabs, output: &mut Prefabs) -> Result<u32, String> {
    let path = v["file"]
        .as_str()
        .filter(|_| is_stamp(v))
        .ok_or("Mixed prefab list: use only .blockstamp files in a stamp choice")?;
    let key = match v.get("id") {
        None => path.to_string(),
        Some(Value::String(id))
            if (1..=64).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)) =>
        {
            format!("@stamp/{id}")
        }
        _ => {
            return Err(format!(
                "Invalid stamp id for {path}: use 1 to 64 letters, digits, dashes, dots or underscores"
            ));
        }
    };
    let weight = match v.get("weight") {
        None => 1,
        Some(weight) => weight
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| {
                format!("Invalid weight for {path}: choose a positive 32-bit integer")
            })?,
    };
    let prefab = input
        .get(path)
        .filter(|p| p.stamp.is_some())
        .ok_or_else(|| format!("Missing stamp {path}: restore the file or fix its reference"))?;
    if let Some(old) = output.insert(key.clone(), prefab.clone())
        && !Arc::ptr_eq(prefab, &old)
    {
        return Err(format!(
            "Duplicate stamp id {key}: give different files different ids"
        ));
    }
    if output.values().filter(|p| p.stamp.is_some()).count() > MAX_FILES {
        return Err(format!(
            "Too many stamp references: use at most {MAX_FILES} distinct keys"
        ));
    }
    v["file"] = Value::String(key);
    Ok(weight)
}

fn visit(v: &mut Value, input: &Prefabs, output: &mut Prefabs) -> Result<(), String> {
    if v["type"] == "prefab" {
        if is_stamp(v) {
            bind(v, input, output)?;
        } else if let Some(list) = v.get_mut("files").and_then(Value::as_array_mut)
            && list.iter().any(is_stamp)
        {
            if list.len() > MAX_FILES {
                return Err(format!(
                    "Too many stamp options: choose at most {MAX_FILES} files"
                ));
            }
            let mut total = 0u32;
            for item in &mut *list {
                total = total
                    .checked_add(bind(item, input, output)?)
                    .ok_or("Stamp weights overflow: reduce the total to a 32-bit integer")?;
            }
            list.sort_by(|a, b| a["file"].as_str().cmp(&b["file"].as_str()));
            if list.windows(2).any(|p| p[0]["file"] == p[1]["file"]) {
                return Err(
                    "Repeated stamp in a choice: combine its weights in a single entry".into(),
                );
            }
        }
    }
    match v {
        Value::Object(m) => m
            .values_mut()
            .try_for_each(|child| visit(child, input, output)),
        Value::Array(a) => a
            .iter_mut()
            .try_for_each(|child| visit(child, input, output)),
        _ => Ok(()),
    }
}

/// Normalize only stamp choices. A legacy world's file order is part of its seed.
pub(in crate::graphgen) fn resolve(
    doc: &mut Value,
    input: &Prefabs,
) -> Result<Option<Prefabs>, String> {
    if !input.values().any(|p| p.stamp.is_some()) {
        return Ok(None);
    }
    let mut output = input.clone();
    output.retain(|_, p| p.stamp.is_none());
    visit(doc, input, &mut output)?;
    let stamps = output.values().filter_map(|p| p.stamp.as_ref());
    check_budget(stamps.clone().count(), stamps.map(|s| s.text.len()).sum())?;
    Ok(Some(output))
}

pub(crate) fn check_budget(count: usize, bytes: usize) -> Result<(), String> {
    if count > MAX_FILES || bytes > MAX_BYTES {
        return Err(format!(
            "Stamp budget exceeded: keep the graph within {MAX_FILES} stamps and {MAX_BYTES} bytes"
        ));
    }
    Ok(())
}

impl crate::graphgen::Graph {
    pub(crate) fn has_stamps(&self) -> bool {
        self.prefabs.values().any(|p| p.stamp.is_some())
    }

    pub(crate) fn stamp_files(&self) -> BTreeMap<&str, &str> {
        self.prefabs
            .iter()
            .filter_map(|(key, p)| {
                p.stamp
                    .as_ref()
                    .map(|stamp| (key.as_str(), stamp.text.as_str()))
            })
            .collect()
    }

    /// Recompile only the project's recipe with the checkpoint's immutable stamp data.
    pub(crate) fn with_stamps(&self, world: &crate::World, saved: &Value) -> Result<Self, String> {
        let files = saved
            .as_object()
            .filter(|m| !m.is_empty() && m.len() == self.stamp_files().len())
            .ok_or("Incomplete stamp manifest: restore a matching checkpoint")?;
        check_budget(
            files.len(),
            files.values().map(|v| v.as_str().map_or(0, str::len)).sum(),
        )?;
        let mut prefabs = self.prefabs.clone();
        for (key, prefab) in &mut prefabs {
            let Some(source) = &prefab.stamp else {
                continue;
            };
            let text = files.get(key).and_then(Value::as_str).ok_or_else(|| {
                format!("Missing saved stamp {key}: restore a matching checkpoint")
            })?;
            *prefab = Arc::new(crate::edit::prefab_stamp(world, &source.path, |_| {
                Ok(text.into())
            })?);
        }
        let seed = world.settings.seed;
        let (mut graph, used) = crate::graphgen::compile(
            &self.kept,
            seed,
            &|name| world.registry.state_id(name),
            &prefabs,
        )?;
        graph.id = crate::graphgen::preview::digest(&self.kept, seed, &used);
        graph.ignored = self.ignored.clone();
        graph.kept = self.kept.clone();
        Ok(graph)
    }
}

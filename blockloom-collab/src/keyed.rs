//! The two shapes everything else is stored as: string registers in a
//! `LoroMap` (last writer wins per key) and ordered id lists in a
//! `LoroMovableList`. Writers only emit ops for what actually changed, so an
//! untouched field never competes with a concurrent edit.

use loro::{LoroMap, LoroMovableList, LoroValue, ValueOrContainer};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::HashSet;

pub(crate) fn get_str(map: &LoroMap, key: &str) -> Option<String> {
    match map.get(key)? {
        ValueOrContainer::Value(LoroValue::String(s)) => Some(s.to_string()),
        _ => None,
    }
}

/// Writes `value` under `key` only if it differs.
pub(crate) fn set_str(map: &LoroMap, key: &str, value: &str) {
    if get_str(map, key).as_deref() != Some(value) {
        map.insert(key, value).expect("map insert");
    }
}

/// Every string register of `map` in one read, for reading many fields.
pub(crate) fn strings(map: &LoroMap) -> Fields {
    match map.get_value() {
        LoroValue::Map(m) => Fields(
            m.iter()
                .filter_map(|(k, v)| match v {
                    LoroValue::String(s) => Some((k.clone(), s.to_string())),
                    _ => None,
                })
                .collect(),
        ),
        _ => Fields::default(),
    }
}

/// A map's registers as read by [`strings`].
#[derive(Default)]
pub(crate) struct Fields(pub(crate) std::collections::HashMap<String, String>);

impl Fields {
    pub(crate) fn str(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }
    pub(crate) fn json<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        serde_json::from_str(self.str(key)?).ok()
    }
    /// Keys starting with `prefix`, cut, with their raw values.
    pub(crate) fn with<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.0
            .iter()
            .filter_map(move |(k, v)| Some((k.strip_prefix(prefix)?, v.as_str())))
    }
}

pub(crate) fn set_json<T: Serialize + ?Sized>(map: &LoroMap, key: &str, value: &T) {
    set_str(
        map,
        key,
        &serde_json::to_string(value).expect("serializable"),
    );
}

pub(crate) fn get_json<T: DeserializeOwned>(map: &LoroMap, key: &str) -> Option<T> {
    serde_json::from_str(&get_str(map, key)?).ok()
}

/// Every key of `map` that starts with `prefix`, with the prefix cut off.
pub(crate) fn keys_with(map: &LoroMap, prefix: &str) -> Vec<String> {
    map.keys()
        .filter_map(|k| k.strip_prefix(prefix).map(str::to_string))
        .collect()
}

/// The ids in `list`, first occurrence only: two peers adding the same id
/// at once leaves two entries.
pub(crate) fn read_order(list: &LoroMovableList) -> Vec<String> {
    let mut seen = HashSet::new();
    raw_order(list)
        .into_iter()
        .filter(|id| seen.insert(id.clone()))
        .collect()
}

fn raw_order(list: &LoroMovableList) -> Vec<String> {
    list.to_vec()
        .into_iter()
        .map(|v| match v {
            LoroValue::String(s) => s.to_string(),
            _ => String::new(),
        })
        .collect()
}

/// Makes `list` read `desired` with as few deletes, inserts and moves as it
/// can, so a reorder of one id doesn't fight a concurrent reorder of another.
pub(crate) fn write_order(list: &LoroMovableList, desired: &[String]) {
    let want: HashSet<&String> = desired.iter().collect();
    let mut seen = HashSet::new();
    let current = raw_order(list);
    let keep: Vec<bool> = current
        .iter()
        .map(|id| want.contains(id) && seen.insert(id.clone()))
        .collect();
    let mut cur = Vec::new();
    for i in (0..current.len()).rev() {
        if !keep[i] {
            list.delete(i, 1).expect("list delete");
        }
    }
    for (i, id) in current.into_iter().enumerate() {
        if keep[i] {
            cur.push(id);
        }
    }
    let positions: Vec<Option<usize>> = desired
        .iter()
        .map(|d| cur.iter().position(|c| c == d))
        .collect();
    let stay = longest_increasing(&positions);
    for (i, d) in desired.iter().enumerate() {
        if stay[i] {
            continue;
        }
        let target = if i == 0 {
            0
        } else {
            cur.iter().position(|c| c == &desired[i - 1]).unwrap() + 1
        };
        match cur.iter().position(|c| c == d) {
            Some(j) => {
                let to = if j < target { target - 1 } else { target };
                if j != to {
                    list.mov(j, to).expect("list move");
                    let id = cur.remove(j);
                    cur.insert(to, id);
                }
            }
            None => {
                list.insert(target, d.as_str()).expect("list insert");
                cur.insert(target, d.clone());
            }
        }
    }
}

/// Which entries of `positions` form a longest strictly increasing run of
/// present positions: those can stay where they are.
pub(crate) fn longest_increasing(positions: &[Option<usize>]) -> Vec<bool> {
    // tails[k]: index into `positions` of the smallest tail of a run of k+1.
    let mut tails: Vec<usize> = Vec::new();
    let mut prev: Vec<Option<usize>> = vec![None; positions.len()];
    for (i, p) in positions.iter().enumerate() {
        let Some(p) = *p else { continue };
        let k = tails.partition_point(|&t| positions[t].unwrap() < p);
        if k > 0 {
            prev[i] = Some(tails[k - 1]);
        }
        if k == tails.len() {
            tails.push(i);
        } else {
            tails[k] = i;
        }
    }
    let mut keep = vec![false; positions.len()];
    let mut at = tails.last().copied();
    while let Some(i) = at {
        keep[i] = true;
        at = prev[i];
    }
    keep
}

#[cfg(test)]
mod tests {
    use super::*;
    use loro::LoroDoc;

    fn check(start: &[&str], end: &[&str]) {
        let doc = LoroDoc::new();
        let list = doc.get_movable_list("l");
        let s: Vec<String> = start.iter().map(|s| s.to_string()).collect();
        let e: Vec<String> = end.iter().map(|s| s.to_string()).collect();
        write_order(&list, &s);
        write_order(&list, &e);
        assert_eq!(read_order(&list), e);
    }

    #[test]
    fn reorders_to_any_target() {
        check(&["a", "b", "c"], &["b", "c", "a"]);
        check(&["a", "b", "c"], &["c", "b", "a"]);
        check(&["a", "b", "c"], &["x", "a", "c", "y"]);
        check(&[], &["a", "b"]);
        check(&["a", "b"], &[]);
        check(&["a", "b", "c", "d"], &["d", "a", "x", "b"]);
    }
}

//! Per-actor maps that remember which actors changed, so a tick can refresh
//! those rather than everyone. Only the methods here can change one, which is
//! what keeps a new writer from being missed.

use blockloom_core::sense::IdMap;
#[cfg(test)]
use std::collections::HashMap;
use std::ops::Deref;
use std::sync::atomic::{AtomicU64, Ordering};

/// Past this many, visiting everyone is as cheap as keeping the list.
const LISTED: usize = 4096;

/// A number no other call has given, so a replaced map never looks unchanged.
pub fn stamp() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The actors changed since the last `take`. Starts as everyone.
#[derive(Debug, Clone)]
pub struct Dirt {
    /// Moves with every change.
    pub stamp: u64,
    pub all: bool,
    pub ids: Vec<String>,
}

impl Default for Dirt {
    fn default() -> Self {
        Self {
            stamp: stamp(),
            all: true,
            ids: Vec::new(),
        }
    }
}

impl Dirt {
    pub fn mark(&mut self, id: &str) {
        self.stamp = stamp();
        if self.all {
            return;
        }
        if self.ids.len() >= LISTED {
            self.mark_all();
        } else if self.ids.last().is_none_or(|last| last != id) {
            self.ids.push(id.to_string());
        }
    }

    pub fn mark_all(&mut self) {
        self.stamp = stamp();
        self.all = true;
        self.ids.clear();
    }

    /// Moves what has gathered here into `into`.
    pub fn take(&mut self, into: &mut Dirt) {
        into.all |= std::mem::take(&mut self.all);
        into.ids.append(&mut self.ids);
    }

    /// Nobody marked, for gathering into.
    pub fn none() -> Self {
        Self {
            all: false,
            ..Self::default()
        }
    }
}

/// A map from actor id that records whose entry changed. Reads go straight
/// through to the map.
#[derive(Debug, Clone)]
pub struct Watched<V> {
    map: IdMap<V>,
    pub dirt: Dirt,
}

impl<V> Default for Watched<V> {
    fn default() -> Self {
        Self::from(IdMap::default())
    }
}

impl<V> From<IdMap<V>> for Watched<V> {
    fn from(map: IdMap<V>) -> Self {
        Self {
            map,
            dirt: Dirt::default(),
        }
    }
}

#[cfg(test)]
impl<V> From<HashMap<String, V>> for Watched<V> {
    fn from(map: HashMap<String, V>) -> Self {
        map.into_iter().collect()
    }
}

impl<V> FromIterator<(String, V)> for Watched<V> {
    fn from_iter<T: IntoIterator<Item = (String, V)>>(entries: T) -> Self {
        Self::from(IdMap::from_iter(entries))
    }
}

impl<V> Deref for Watched<V> {
    type Target = IdMap<V>;

    fn deref(&self) -> &Self::Target {
        &self.map
    }
}

impl<'a, V> IntoIterator for &'a Watched<V> {
    type Item = (&'a String, &'a V);
    type IntoIter = std::collections::hash_map::Iter<'a, String, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.map.iter()
    }
}

impl<V> Watched<V> {
    pub fn insert(&mut self, id: String, value: V) -> Option<V> {
        self.dirt.mark(&id);
        self.map.insert(id, value)
    }

    pub fn remove(&mut self, id: &str) -> Option<V> {
        let gone = self.map.remove(id);
        if gone.is_some() {
            self.dirt.mark(id);
        }
        gone
    }

    /// Counts as a change, whatever the caller does with it.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut V> {
        let value = self.map.get_mut(id)?;
        self.dirt.mark(id);
        Some(value)
    }

    pub fn clear(&mut self) {
        if !self.map.is_empty() {
            self.dirt.mark_all();
            self.map.clear();
        }
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&String, &mut V) -> bool) {
        let dirt = &mut self.dirt;
        self.map.retain(|id, value| {
            let kept = keep(id, value);
            if !kept {
                dirt.mark(id);
            }
            kept
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken<V>(map: &mut Watched<V>) -> (bool, Vec<String>) {
        let mut dirt = Dirt::none();
        map.dirt.take(&mut dirt);
        dirt.ids.sort();
        (dirt.all, dirt.ids)
    }

    #[test]
    fn every_way_to_change_it_marks_who_changed() {
        let mut map: Watched<u8> = [("a".to_string(), 1), ("b".to_string(), 2)]
            .into_iter()
            .collect();
        assert_eq!(taken(&mut map), (true, vec![]), "a new map is all news");
        assert_eq!(taken(&mut map), (false, vec![]));
        let before = map.dirt.stamp;
        assert_eq!(map.remove("nobody"), None);
        assert!(map.get_mut("nobody").is_none());
        assert_eq!(map.dirt.stamp, before, "a miss changes nothing");
        map.insert("c".to_string(), 3);
        *map.get_mut("a").unwrap() = 4;
        assert_ne!(map.dirt.stamp, before);
        assert_eq!(taken(&mut map).1, ["a", "c"]);
        map.retain(|id, _| id != "b");
        assert_eq!(taken(&mut map), (false, vec!["b".to_string()]));
        map.clear();
        assert_eq!(taken(&mut map), (true, vec![]));
        map.clear();
        assert_eq!(taken(&mut map), (false, vec![]), "already empty");
    }

    #[test]
    fn a_long_list_becomes_everyone() {
        let mut dirt = Dirt::none();
        for i in 0..=LISTED {
            dirt.mark(&i.to_string());
        }
        assert!(dirt.all && dirt.ids.is_empty());
    }
}

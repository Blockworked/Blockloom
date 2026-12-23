//! Which components each actor carries right now, readable both ways: what an
//! actor holds, and who holds a component. Most components are on a handful
//! of actors, so a system after one asks `carriers` (or `any`) rather than
//! walking the whole world.

use crate::watched::Dirt;
use blockloom_core::sense::IdMap;
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone, Default)]
pub struct Attached {
    /// Shared with the sensor snapshot, so a tick copies no names.
    held: IdMap<Arc<HashSet<String>>>,
    /// Component name to the ids carrying it. No entry is ever empty.
    carriers: IdMap<BTreeSet<String>>,
    dirt: Dirt,
}

impl Attached {
    pub fn dirt(&mut self) -> &mut Dirt {
        &mut self.dirt
    }

    /// Moves with every change.
    pub fn stamp(&self) -> u64 {
        self.dirt.stamp
    }

    /// Everything `actor` holds, or `None` for one not in the world.
    pub fn get(&self, actor: &str) -> Option<&Arc<HashSet<String>>> {
        self.held.get(actor)
    }

    pub fn contains_key(&self, actor: &str) -> bool {
        self.held.contains_key(actor)
    }

    /// Whether anything in the world carries `component`.
    pub fn any(&self, component: &str) -> bool {
        self.carriers.contains_key(component)
    }

    /// Who carries `component`, in id order.
    pub fn carriers(&self, component: &str) -> impl Iterator<Item = &String> {
        self.carriers.get(component).into_iter().flatten()
    }

    pub fn holds(&self, actor: &str, component: &str) -> bool {
        // A component nobody has answers without looking the actor up.
        self.any(component)
            && self
                .held
                .get(actor)
                .is_some_and(|held| held.contains(component))
    }

    /// Files an actor with all it holds, replacing what it held before.
    pub fn insert(&mut self, actor: String, held: HashSet<String>) {
        self.insert_shared(actor, Arc::new(held));
    }

    pub fn insert_shared(&mut self, actor: String, held: Arc<HashSet<String>>) {
        self.remove(&actor);
        for component in held.iter() {
            self.file(&actor, component);
        }
        self.dirt.mark(&actor);
        self.held.insert(actor, held);
    }

    pub fn remove(&mut self, actor: &str) {
        let Some(held) = self.held.remove(actor) else {
            return;
        };
        self.dirt.mark(actor);
        for component in held.iter() {
            self.unfile(actor, component);
        }
    }

    pub fn attach(&mut self, actor: &str, component: &str) {
        let held = self.held.entry(actor.to_string()).or_default();
        if !held.contains(component) {
            Arc::make_mut(held).insert(component.to_string());
            self.dirt.mark(actor);
            self.file(actor, component);
        }
    }

    pub fn detach(&mut self, actor: &str, component: &str) {
        if let Some(held) = self.held.get_mut(actor)
            && held.contains(component)
        {
            Arc::make_mut(held).remove(component);
            self.dirt.mark(actor);
            self.unfile(actor, component);
        }
    }

    /// Takes `component` off everyone but `actor`.
    pub fn detach_others(&mut self, actor: &str, component: &str) {
        let others: Vec<String> = self
            .carriers(component)
            .filter(|id| *id != actor)
            .cloned()
            .collect();
        for other in others {
            self.detach(&other, component);
        }
    }

    fn file(&mut self, actor: &str, component: &str) {
        match self.carriers.get_mut(component) {
            Some(ids) => {
                ids.insert(actor.to_string());
            }
            None => {
                self.carriers
                    .insert(component.to_string(), BTreeSet::from([actor.to_string()]));
            }
        }
    }

    fn unfile(&mut self, actor: &str, component: &str) {
        if let Some(ids) = self.carriers.get_mut(component) {
            ids.remove(actor);
            if ids.is_empty() {
                self.carriers.remove(component);
            }
        }
    }
}

impl FromIterator<(String, HashSet<String>)> for Attached {
    fn from_iter<T: IntoIterator<Item = (String, HashSet<String>)>>(actors: T) -> Self {
        let mut all = Self::default();
        for (actor, held) in actors {
            all.insert(actor, held);
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> HashSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    fn who(all: &Attached, component: &str) -> Vec<String> {
        all.carriers(component).cloned().collect()
    }

    /// The index has to say what the sets do after any mix of edits.
    fn agrees(all: &Attached) {
        let mut expect: IdMap<BTreeSet<String>> = IdMap::default();
        for (actor, held) in &all.held {
            for component in held.iter() {
                expect
                    .entry(component.clone())
                    .or_default()
                    .insert(actor.clone());
            }
        }
        assert_eq!(all.carriers, expect);
    }

    #[test]
    fn the_index_follows_every_edit() {
        let mut all: Attached = [
            ("b".to_string(), set(&["Place", "Camera"])),
            ("a".to_string(), set(&["Place", "Brain"])),
        ]
        .into_iter()
        .collect();
        assert_eq!(who(&all, "Place"), ["a", "b"]);
        assert!(all.holds("a", "Brain") && !all.holds("b", "Brain"));
        agrees(&all);
        all.attach("a", "Camera");
        all.attach("a", "Camera");
        all.detach_others("a", "Camera");
        assert_eq!(who(&all, "Camera"), ["a"]);
        agrees(&all);
        all.insert("a".to_string(), set(&["Place"]));
        assert!(!all.any("Brain") && !all.any("Camera"));
        agrees(&all);
        all.detach("nobody", "Place");
        all.detach("b", "Place");
        all.remove("a");
        assert!(!all.any("Place"));
        assert!(all.contains_key("b") && !all.contains_key("a"));
        agrees(&all);
    }

    #[test]
    fn an_edit_leaves_a_shared_copy_alone() {
        let mut all = Attached::default();
        all.attach("a", "Place");
        let seen = all.get("a").unwrap().clone();
        all.attach("a", "Body");
        assert!(!seen.contains("Body"));
        assert!(all.holds("a", "Body"));
    }
}

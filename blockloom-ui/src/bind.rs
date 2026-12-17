//! Bindings that wake on a write instead of reading every source each tick.
//! A source is marked when something writes it; `flush` converts only the
//! widgets bound to marked sources and hands each converted value back.
//!
//! A player rarely knows the exact source a write hit: a variable written by
//! one actor may be the global another actor's binding reads, and a
//! component write is seen as "this actor's components changed". So besides
//! [`Bindings::mark`] there is [`Bindings::mark_variable`] (every source of
//! that name, any actor) and [`Bindings::mark_actor`] (every component
//! source of that actor).

use blockloom_core::ui::{UiConverter, UiSource};
use blockloom_core::value::Evaluated;
use std::collections::HashMap;

/// One bound property: which widget (or widget and property; the player
/// chooses the key), and how the value is shown.
#[derive(Debug, Clone)]
pub struct Bound<W = usize> {
    pub widget: W,
    pub converter: UiConverter,
}

#[derive(Debug)]
pub struct Bindings<W = usize> {
    sources: HashMap<UiSource, usize>,
    keys: Vec<UiSource>,
    watchers: Vec<Vec<Bound<W>>>,
    by_name: HashMap<String, Vec<usize>>,
    by_actor: HashMap<String, Vec<usize>>,
    marked: Vec<usize>,
    pending: Vec<bool>,
}

impl<W> Default for Bindings<W> {
    fn default() -> Self {
        Self {
            sources: HashMap::new(),
            keys: Vec::new(),
            watchers: Vec::new(),
            by_name: HashMap::new(),
            by_actor: HashMap::new(),
            marked: Vec::new(),
            pending: Vec::new(),
        }
    }
}

impl<W> Bindings<W> {
    /// Binds a widget to a source and marks the source, so the next flush
    /// shows its current value.
    pub fn bind(&mut self, source: UiSource, bound: Bound<W>) {
        let slot = self.slot(source);
        self.watchers[slot].push(bound);
        self.mark_slot(slot);
    }

    /// Forgets every binding, as before rebuilding from a changed document.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Called by whatever writes the source; unbound sources cost a lookup.
    pub fn mark(&mut self, source: &UiSource) {
        if let Some(&slot) = self.sources.get(source) {
            self.mark_slot(slot);
        }
    }

    /// Marks every variable source called `name`, whichever actor it reads.
    pub fn mark_variable(&mut self, name: &str) {
        let Some(slots) = self.by_name.get(name) else {
            return;
        };
        for &slot in slots {
            if !self.pending[slot] {
                self.pending[slot] = true;
                self.marked.push(slot);
            }
        }
    }

    /// Marks every component source on `actor`.
    pub fn mark_actor(&mut self, actor: &str) {
        let Some(slots) = self.by_actor.get(actor) else {
            return;
        };
        for &slot in slots {
            if !self.pending[slot] {
                self.pending[slot] = true;
                self.marked.push(slot);
            }
        }
    }

    /// Marks every source, for a change too broad to name (a scene load).
    pub fn mark_all(&mut self) {
        for slot in 0..self.keys.len() {
            self.mark_slot(slot);
        }
    }

    /// Converts the widgets bound to marked sources. `read` gives a source's
    /// value, or `None` when there is nothing to read yet (an actor not yet
    /// spawned); `apply` gets each bound widget and its converted value, and
    /// decides itself whether that differs from what is shown.
    pub fn flush(
        &mut self,
        mut read: impl FnMut(&UiSource) -> Option<Evaluated>,
        mut apply: impl FnMut(&W, Evaluated),
    ) {
        for slot in std::mem::take(&mut self.marked) {
            self.pending[slot] = false;
            let Some(value) = read(&self.keys[slot]) else {
                continue;
            };
            for bound in &self.watchers[slot] {
                apply(&bound.widget, bound.converter.read(value.clone()));
            }
        }
    }

    fn slot(&mut self, source: UiSource) -> usize {
        if let Some(&slot) = self.sources.get(&source) {
            return slot;
        }
        let slot = self.keys.len();
        match &source {
            UiSource::Variable { name, .. } => self.by_name.entry(name.clone()),
            UiSource::Component { actor, .. } => self.by_actor.entry(actor.clone()),
        }
        .or_default()
        .push(slot);
        self.sources.insert(source.clone(), slot);
        self.keys.push(source);
        self.watchers.push(Vec::new());
        self.pending.push(false);
        slot
    }

    fn mark_slot(&mut self, slot: usize) {
        if !self.pending[slot] {
            self.pending[slot] = true;
            self.marked.push(slot);
        }
    }
}

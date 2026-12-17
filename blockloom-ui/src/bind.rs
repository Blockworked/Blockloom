//! Bindings that wake on a write instead of reading every source each tick.
//! A source is marked when something writes it; `flush` converts only the
//! widgets bound to marked sources and hands back the ones whose text moved.

use blockloom_core::ui::{UiConverter, UiSource};
use blockloom_core::value::Evaluated;
use std::collections::HashMap;

/// One bound text property: which widget, and how the value is shown.
#[derive(Debug, Clone)]
pub struct Bound {
    pub widget: usize,
    pub converter: UiConverter,
}

#[derive(Debug, Default)]
pub struct Bindings {
    sources: HashMap<UiSource, usize>,
    keys: Vec<UiSource>,
    watchers: Vec<Vec<Bound>>,
    marked: Vec<usize>,
    pending: Vec<bool>,
}

impl Bindings {
    pub fn bind(&mut self, source: UiSource, bound: Bound) {
        let slot = self.slot(source);
        self.watchers[slot].push(bound);
        self.mark_slot(slot);
    }

    /// Called by whatever writes the source; unbound sources cost a lookup.
    pub fn mark(&mut self, source: &UiSource) {
        if let Some(&slot) = self.sources.get(source) {
            self.mark_slot(slot);
        }
    }

    /// Converts the widgets bound to marked sources. `shown` is each
    /// widget's current text; `apply` gets only the ones that changed.
    pub fn flush(
        &mut self,
        read: impl Fn(&UiSource) -> Evaluated,
        shown: impl Fn(usize) -> String,
        mut apply: impl FnMut(usize, String),
    ) {
        for slot in std::mem::take(&mut self.marked) {
            self.pending[slot] = false;
            let value = read(&self.keys[slot]);
            for bound in &self.watchers[slot] {
                let text = bound.converter.read(value.clone()).as_text();
                if shown(bound.widget) != text {
                    apply(bound.widget, text);
                }
            }
        }
    }

    fn slot(&mut self, source: UiSource) -> usize {
        if let Some(&slot) = self.sources.get(&source) {
            return slot;
        }
        let slot = self.keys.len();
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

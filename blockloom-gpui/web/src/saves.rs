//! Saved variables for a game played on the web. The page keeps every slot
//! in its own storage and hands the worker a copy when the game starts; the
//! worker answers with the whole set again whenever a block changed it.
//! Slots behave as they do on the desktop: `default` opens first, a switch
//! loads that slot into the run, and only `save variable` writes.
use std::collections::BTreeMap;

use blockloom_core::{
    project::Project,
    save::{DEFAULT_SLOT, SaveData, normalize_slot},
    vm::{Effect, Vm},
};

/// What one game may keep in the browser, every slot together.
pub const BYTES: usize = 256 * 1024;
/// How many slots one game may keep.
const SLOTS: usize = 16;

pub struct Saves {
    stored: BTreeMap<String, SaveData>,
    slot: String,
    listed: Vec<String>,
    changed: bool,
}

impl Default for Saves {
    fn default() -> Self {
        Self {
            stored: BTreeMap::new(),
            slot: DEFAULT_SLOT.to_string(),
            listed: Vec::new(),
            changed: false,
        }
    }
}

impl Saves {
    /// Takes the page's copy and loads the default slot into the run.
    /// Names the blocks could not have written are dropped.
    pub fn load(&mut self, json: &str, project: &Project, vm: &Vm) -> Result<(), &'static str> {
        const INVALID: &str = "Invalid saves: clear this game's saved data and play again";
        if json.len() > BYTES {
            return Err(INVALID);
        }
        let stored: BTreeMap<String, SaveData> =
            serde_json::from_str(json).map_err(|_| INVALID)?;
        self.stored = stored
            .into_iter()
            .filter(|(slot, _)| *slot == normalize_slot(slot))
            .take(SLOTS)
            .collect();
        self.slot = DEFAULT_SLOT.to_string();
        if let Some(data) = self.stored.get(&self.slot) {
            data.apply(project, &vm.variable_store());
        }
        self.listed = self.keys();
        self.changed = false;
        Ok(())
    }

    /// The slot this run writes to.
    pub fn slot(&self) -> &str {
        &self.slot
    }

    /// Every slot the `save slots` reporter lists.
    pub fn slots(&self) -> &[String] {
        &self.listed
    }

    /// The whole set as the page stores it, once after each change.
    pub fn take(&mut self) -> Option<String> {
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        serde_json::to_string(&self.stored).ok()
    }

    /// Applies one save block's effect. False for any other effect.
    pub fn apply(&mut self, effect: &Effect, project: &Project, vm: &Vm) -> bool {
        match effect {
            Effect::SaveVariable { actor, name, clear } => {
                let mut data = self.stored.get(&self.slot).cloned().unwrap_or_default();
                let changed = if *clear {
                    data.clear(project, actor, name)
                } else {
                    data.capture(project, &vm.variables(), actor, actor, name)
                };
                let room = self.stored.contains_key(&self.slot) || self.stored.len() < SLOTS;
                if changed && room {
                    let previous = self.stored.insert(self.slot.clone(), data);
                    let fits = serde_json::to_string(&self.stored).is_ok_and(|s| s.len() <= BYTES);
                    if fits {
                        self.changed = true;
                        if !self.listed.contains(&self.slot) {
                            self.listed.push(self.slot.clone());
                            order(&mut self.listed);
                        }
                    } else if let Some(previous) = previous {
                        self.stored.insert(self.slot.clone(), previous);
                    } else {
                        self.stored.remove(&self.slot);
                    }
                }
            }
            Effect::SwitchSaveSlot { slot, .. } => {
                let slot = normalize_slot(slot);
                if slot != self.slot {
                    if let Some(data) = self.stored.get(&slot) {
                        data.apply(project, &vm.variable_store());
                    }
                    self.listed = self.keys();
                    if !self.listed.contains(&slot) {
                        self.listed.push(slot.clone());
                        order(&mut self.listed);
                    }
                    self.slot = slot;
                }
            }
            Effect::DeleteSaveSlot { slot, .. } => {
                if self.stored.remove(&normalize_slot(slot)).is_some() {
                    self.changed = true;
                }
                self.listed = self.keys();
            }
            _ => return false,
        }
        true
    }

    fn keys(&self) -> Vec<String> {
        let mut keys: Vec<_> = self.stored.keys().cloned().collect();
        order(&mut keys);
        keys
    }
}

/// The default slot first, then the rest alphabetically, as the desktop lists them.
fn order(slots: &mut [String]) {
    slots.sort_by(|a, b| (a != DEFAULT_SLOT, a).cmp(&(b != DEFAULT_SLOT, b)));
}

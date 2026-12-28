//! Retain a visible section while its replacement moves between detail levels.
use super::{Camera, Far, Page, Value, World, json, project};
use blockloom_plugin_api::lod::{MAX_NAME_BYTES, MAX_TILES};
use std::collections::BTreeSet;

const MAX_HELD: usize = 128;

pub(crate) fn group([x, y, z]: Page) -> String {
    format!("section/{x}/{y}/{z}")
}

fn valid(names: &[String]) -> bool {
    names.len() <= MAX_TILES && names.iter().all(|name| name.len() <= MAX_NAME_BYTES)
}

pub(super) fn hold(page: Page, names: &[String], effects: &mut Vec<Value>) -> bool {
    if names.is_empty() || !valid(names) {
        return false;
    }
    effects.push(json!({"effect":"mesh_handoff","phase":"hold","group":group(page),"names":names}));
    true
}

pub(super) fn show(page: Page, names: &[String], effects: &mut Vec<Value>) {
    let names = if valid(names) { names } else { &[] };
    effects.push(json!({"effect":"mesh_handoff","phase":"show","group":group(page),"names":names}));
}

impl Far {
    pub(crate) fn in_view(&self, world: &World, page: Page) -> bool {
        self.view
            .as_ref()
            .and_then(|v| Camera::new(v).ok())
            .is_some_and(|camera| project(world, &camera, page, 1).is_some())
    }

    pub(crate) fn demote(
        &mut self,
        page: Page,
        visible: bool,
        names: &BTreeSet<String>,
        effects: &mut Vec<Value>,
    ) {
        if visible
            && self.holding.len() < MAX_HELD
            && names.len() <= MAX_TILES
            && hold(page, &names.iter().cloned().collect::<Vec<_>>(), effects)
        {
            self.holding.insert(page);
        } else if self.view.is_some() {
            show(page, &[], effects);
        }
    }

    pub(crate) fn promote(
        &mut self,
        page: Page,
        names: &BTreeSet<String>,
        effects: &mut Vec<Value>,
    ) {
        if self.handoffs && self.view.is_some() {
            self.holding.remove(&page);
            if let Some(old) = self.drawn.get(&page) {
                hold(page, &old.names, effects);
            }
            // A second edit can replace one slot or remove the last tile before upload.
            let next = if names.len() <= MAX_TILES {
                names.iter().cloned().collect()
            } else {
                Vec::new()
            };
            show(page, &next, effects);
        }
        self.remove_draw(page, effects);
    }
}

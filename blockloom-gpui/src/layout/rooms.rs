//! Edits affect the requested graph only. The backend checks the realized scene.
use blockloom_core::layout::{Intent, Link, Room, Spec, Style};

pub(super) const DIRECTIONS: [(&str, [i32; 2]); 4] = [
    ("North", [0, 1]),
    ("East", [1, 0]),
    ("South", [0, -1]),
    ("West", [-1, 0]),
];

#[derive(Clone, Copy)]
pub(super) enum Edit {
    Side([i32; 2]),
    Shortcut([i32; 2]),
    Pin,
    Style(Style),
    Optional,
    Protected,
    Flower,
    Start,
    Exit,
    Remove,
}

pub(super) struct Rooms {
    pub spec: Spec,
    pub before: Option<Spec>,
    pub selection: usize,
    disabled_intent: Option<Intent>,
    next: u32,
}

pub(super) fn link(links: &[Link], a: &str, b: &str) -> Option<usize> {
    links
        .iter()
        .position(|l| (l.a == a && l.b == b) || (l.a == b && l.b == a))
}

pub(super) fn style_label(style: Style) -> &'static str {
    match style {
        Style::Garden => "Garden",
        Style::Stone => "Stone",
        Style::Either => "Either",
    }
}

fn toggle(set: &mut Vec<String>, id: String) {
    if set.contains(&id) {
        set.retain(|key| *key != id);
    } else {
        set.push(id);
    }
}

impl Rooms {
    pub fn new(spec: Spec, before: Option<Spec>) -> Self {
        Self {
            spec,
            before,
            selection: 0,
            disabled_intent: None,
            next: 1,
        }
    }

    pub fn selected(&self) -> &Room {
        &self.spec.rooms[self.selection]
    }

    pub fn toggle_intent(&mut self) {
        // Keep all drawn passages visible when the search can't choose between them.
        if let Some(intent) = self.spec.intent.take() {
            self.spec.links.extend(intent.shortcuts.iter().cloned());
            self.disabled_intent = Some(intent);
        } else {
            let mut intent = self.disabled_intent.take().unwrap_or_default();
            intent
                .shortcuts
                .retain(|edge| self.spec.links.contains(edge));
            self.spec
                .links
                .retain(|edge| !intent.shortcuts.contains(edge));
            self.spec.intent = Some(intent);
        }
    }

    pub fn current(&self) -> Option<&Room> {
        self.before
            .as_ref()?
            .rooms
            .iter()
            .find(|r| r.id == self.selected().id)
    }

    pub fn neighbour(&self, [dx, dy]: [i32; 2]) -> (Option<&Room>, [i32; 2]) {
        let [x, y] = self.selected().cell;
        let cell = [x.saturating_add(dx), y.saturating_add(dy)];
        (self.spec.rooms.iter().find(|r| r.cell == cell), cell)
    }

    pub fn shortcut(&self, delta: [i32; 2]) -> Option<usize> {
        let room = self.neighbour(delta).0?;
        link(
            &self.spec.intent.as_ref()?.shortcuts,
            &self.selected().id,
            &room.id,
        )
    }

    pub fn passage(&self, delta: [i32; 2]) -> Option<&Link> {
        let room = self.neighbour(delta).0?;
        if let Some(i) = link(&self.spec.links, &self.selected().id, &room.id) {
            return self.spec.links.get(i);
        }
        self.spec
            .intent
            .as_ref()?
            .shortcuts
            .get(self.shortcut(delta)?)
    }

    pub fn editable(&self, edit: Edit) -> bool {
        let fresh = self.before.is_none();
        let room = self.selected();
        let spec = &self.spec;
        match edit {
            Edit::Style(_) => self.current().is_none_or(|old| !old.pinned),
            Edit::Pin | Edit::Optional | Edit::Protected => true,
            Edit::Start => fresh && spec.exit != room.id,
            Edit::Exit => fresh && spec.start != room.id,
            Edit::Flower => fresh && (spec.pickups.len() < 8 || spec.pickups.contains(&room.id)),
            Edit::Remove => fresh && !room.pinned && spec.start != room.id && spec.exit != room.id,
            Edit::Shortcut(delta) => {
                fresh
                    && spec.intent.as_ref().is_some_and(|i| {
                        self.passage(delta).is_some()
                            && (i.shortcuts.len() < 6 || self.shortcut(delta).is_some())
                    })
            }
            Edit::Side(delta) => {
                let (next, cell) = self.neighbour(delta);
                fresh
                    && (next.is_some()
                        || (spec.rooms.len() < 24 && cell.iter().all(|v| (-32..=32).contains(v))))
            }
        }
    }

    pub fn edit(&mut self, edit: Edit) {
        if !self.editable(edit) {
            return;
        }
        let id = self.selected().id.clone();
        match edit {
            Edit::Pin => self.spec.rooms[self.selection].pinned = !self.selected().pinned,
            Edit::Style(style) => self.spec.rooms[self.selection].style = style,
            Edit::Optional => toggle(&mut self.spec.optional, id),
            Edit::Protected => toggle(&mut self.spec.protected, id),
            Edit::Flower => toggle(&mut self.spec.pickups, id),
            Edit::Start => self.spec.start = id,
            Edit::Exit => self.spec.exit = id,
            Edit::Remove => {
                self.spec.rooms.remove(self.selection);
                self.spec.links.retain(|l| l.a != id && l.b != id);
                if let Some(intent) = &mut self.spec.intent {
                    intent.shortcuts.retain(|l| l.a != id && l.b != id);
                }
                self.spec.pickups.retain(|key| *key != id);
                self.spec.optional.retain(|key| *key != id);
                self.spec.protected.retain(|key| *key != id);
                self.selection = 0;
            }
            Edit::Shortcut(delta) => {
                let other = self.neighbour(delta).0.unwrap().id.clone();
                let optional = self.shortcut(delta);
                let intent = self.spec.intent.as_mut().unwrap();
                if let Some(i) = optional {
                    self.spec.links.push(intent.shortcuts.remove(i));
                } else if let Some(i) = link(&self.spec.links, &id, &other) {
                    intent.shortcuts.push(self.spec.links.remove(i));
                }
            }
            Edit::Side(delta) => {
                let (next, cell) = self.neighbour(delta);
                if let Some(room) = next {
                    let b = room.id.clone();
                    let links = if self.shortcut(delta).is_some() {
                        &mut self.spec.intent.as_mut().unwrap().shortcuts
                    } else {
                        &mut self.spec.links
                    };
                    match link(links, &id, &b) {
                        None => links.push(Link {
                            a: id,
                            b,
                            gate: false,
                        }),
                        Some(i) if links[i].gate => {
                            links.remove(i);
                        }
                        Some(i) => links[i].gate = true,
                    }
                } else {
                    let b = loop {
                        let key = format!("room{}", self.next);
                        self.next += 1;
                        if !self.spec.rooms.iter().any(|r| r.id == key) {
                            break key;
                        }
                    };
                    self.selection = self.spec.rooms.len();
                    self.spec.rooms.push(Room {
                        id: b.clone(),
                        cell,
                        pinned: false,
                        style: Style::Either,
                    });
                    self.spec.links.push(Link {
                        a: id,
                        b,
                        gate: false,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Edit::*, Rooms, link};
    use blockloom_core::layout::{Spec, Style};

    #[test]
    fn add_and_remove_slot_without_recycling_or_dangling_roles() {
        let mut draft = Rooms::new(Spec::default(), None);
        let original = draft.spec.clone();
        draft.edit(Side([0, -1]));
        let first = draft.selected().id.clone();
        draft.edit(Optional);
        draft.edit(Protected);
        draft.edit(Flower);
        draft.edit(Remove);
        assert_eq!(draft.spec, original);
        draft.edit(Side([0, -1]));
        assert_ne!(draft.selected().id, first);
    }

    #[test]
    fn shared_side_cycles_from_either_room() {
        let mut draft = Rooms::new(Spec::default(), None);
        draft.edit(Side([0, -1]));
        let id = draft.selected().id.clone();
        draft.edit(Side([0, 1]));
        let index = link(&draft.spec.links, "entry", &id).unwrap();
        assert!(draft.spec.links[index].gate);
        draft.selection = 0;
        draft.edit(Side([0, -1]));
        assert!(link(&draft.spec.links, "entry", &id).is_none());
        draft.edit(Side([0, -1]));
        let index = link(&draft.spec.links, "entry", &id).unwrap();
        assert!(!draft.spec.links[index].gate);
    }

    #[test]
    fn disabling_intent_preserves_passages_and_never_revives_removed_rooms() {
        let mut draft = Rooms::new(Spec::default(), None);
        let original = draft.spec.clone();
        draft.edit(Side([0, -1]));
        draft.edit(Shortcut([0, 1]));
        draft.edit(Side([0, 1]));
        assert!(draft.passage([0, 1]).unwrap().gate);
        assert_eq!(draft.spec.links, original.links);
        let optional = draft.spec.clone();
        draft.toggle_intent();
        assert_eq!(draft.spec.links.len(), original.links.len() + 1);
        draft.toggle_intent();
        assert_eq!(draft.spec, optional);
        draft.toggle_intent();
        draft.edit(Remove);
        draft.toggle_intent();
        assert_eq!(draft.spec, original);
    }

    #[test]
    fn opening_a_copy_preserves_roles_and_original_pin_until_next_revision() {
        let before = Spec::default();
        let mut draft = Rooms::new(before.clone(), Some(before.clone()));
        draft.edit(Pin);
        draft.edit(Style(Style::Stone));
        draft.edit(Flower);
        draft.edit(Side([1, 0]));
        draft.edit(Remove);
        draft.edit(Pin);
        assert_eq!(draft.spec, before);
    }
}

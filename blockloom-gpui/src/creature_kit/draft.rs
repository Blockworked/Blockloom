//! Local edits and alternatives never touch the open project.
use blockloom_core::creature_kit::family::{Family, Part, Role, Socket};
use std::collections::BTreeSet;

#[derive(Clone)]
struct Entry {
    family: Family,
    selected: Option<u32>,
}

pub(super) struct Draft {
    pub family: Family,
    pub selected: Option<u32>,
    pub reroll: BTreeSet<u32>,
    pub alternative: Option<Family>,
    pub before: bool,
    pub attempts: u8,
    undo: Vec<Entry>,
    redo: Vec<Entry>,
}

impl Draft {
    pub fn new(family: Family) -> Self {
        Self {
            selected: family.parts.first().map(|p| p.id),
            family,
            reroll: BTreeSet::new(),
            alternative: None,
            before: false,
            attempts: 0,
            undo: vec![],
            redo: vec![],
        }
    }

    pub fn editable(&self) -> bool {
        self.alternative.is_none()
    }
    pub fn can_undo(&self) -> bool {
        self.editable() && !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        self.editable() && !self.redo.is_empty()
    }

    pub fn focus(&self) -> Option<&Part> {
        self.selected.and_then(|id| self.family.part(id))
    }
    pub fn shown(&self) -> &Family {
        if self.before {
            &self.family
        } else {
            self.alternative.as_ref().unwrap_or(&self.family)
        }
    }
    fn current(&self) -> Entry {
        Entry {
            family: self.family.clone(),
            selected: self.selected,
        }
    }
    fn restore(&mut self, entry: Entry) {
        self.family = entry.family;
        self.selected = entry.selected;
        self.reroll.retain(|&id| self.family.part(id).is_some());
    }
    pub fn undo(&mut self) {
        if self.can_undo() {
            self.redo.push(self.current());
            let entry = self.undo.pop().unwrap();
            self.restore(entry);
        }
    }
    pub fn redo(&mut self) {
        if self.can_redo() {
            self.undo.push(self.current());
            let entry = self.redo.pop().unwrap();
            self.restore(entry);
        }
    }
    pub fn edit(
        &mut self,
        apply: impl FnOnce(&mut Family, &mut Option<u32>) -> Result<(), String>,
    ) -> Result<(), String> {
        if !self.editable() {
            return Err("Comparing variants: use or reject the proposal before editing".into());
        }
        let mut after = self.current();
        apply(&mut after.family, &mut after.selected)?;
        if after.family != self.family {
            if self.undo.len() >= 100 {
                self.undo.remove(0);
            }
            self.undo.push(self.current());
            self.redo.clear();
            self.restore(after);
        }
        Ok(())
    }
    pub fn part(&mut self, apply: impl FnOnce(&mut Part)) -> Result<(), String> {
        self.edit(|family, id| {
            let p = family
                .parts
                .iter_mut()
                .find(|p| Some(p.id) == *id)
                .ok_or("No part: select one first")?;
            apply(p);
            Ok(())
        })
    }
    pub fn add(&mut self, role: Role, socket: Socket) -> Result<(), String> {
        self.edit(|family, id| {
            *id = Some(family.add(*id, role, socket)?);
            Ok(())
        })
    }
    pub fn mirror(&mut self) -> Result<(), String> {
        self.edit(|family, id| {
            *id = Some(family.mirror(id.ok_or("No part: select a side plate")?)?);
            Ok(())
        })
    }
    pub fn remove(&mut self) -> Result<(), String> {
        self.edit(|family, id| {
            let part = id.ok_or("No part: select one first")?;
            let parent = family.part(part).and_then(|p| p.parent);
            family.remove(part)?;
            *id = parent;
            Ok(())
        })
    }
    pub fn propose(&mut self, seed: u32) -> Result<(), String> {
        let other = self.family.propose(seed, &self.reroll)?;
        if self.family.changes(&other).is_empty() {
            return Err(
                "No unlocked changes: select another part, release a lock or try another seed"
                    .into(),
            );
        }
        self.attempts = 0;
        self.alternative = Some(other);
        self.before = false;
        Ok(())
    }
    /// Offer the first eligible graph. Exact seed draws remain available, including failures.
    pub fn find_fit(&mut self) -> Result<(), String> {
        let start = self
            .alternative
            .as_ref()
            .ok_or("No proposal: generate one first")?
            .seed;
        for i in 1..=8 {
            let other = self.family.propose(start.wrapping_add(i), &self.reroll)?;
            if !self.family.changes(&other).is_empty() && other.qualify().is_ok() {
                self.alternative = Some(other);
                self.attempts = i as u8;
                self.before = false;
                return Ok(());
            }
        }
        Err(format!(
            "No fit in the next 8 seeds after {start}: adjust a part, marking or opening. Kept seed {start}."
        ))
    }

    pub fn reject(&mut self) {
        self.alternative = None;
        self.before = false;
    }
    pub fn use_variant(&mut self) -> Result<(), String> {
        let proposal = self
            .alternative
            .as_ref()
            .ok_or("Missing variant: generate an alternative")?;
        proposal.qualify()?;
        let accepted = self.alternative.take().unwrap();
        self.before = false;
        self.edit(|family, _| {
            *family = accepted;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::creature_kit::family::{Action, Pattern};
    #[test]
    fn compare_refuse_accept_undo_and_redo_protected_edits() {
        let mut d = Draft::new(Family::blank());
        d.family.key = "00000000000000000000000000000001".into();
        d.add(Role::Anchor, Socket::Top).unwrap();
        d.add(Role::Plate, Socket::Top).unwrap();
        d.add(Role::Plate, Socket::Left).unwrap();
        d.part(|p| p.lock_mark = true).unwrap();
        d.mirror().unwrap();
        d.selected = Some(2);
        d.add(Role::Grip, Socket::Top).unwrap();
        d.selected = Some(2);
        d.add(Role::Eye, Socket::Front).unwrap();
        d.edit(|f, _| {
            f.action = Action::Lift;
            Ok(())
        })
        .unwrap();
        let orig = d.family.clone();
        d.reroll.insert(3);
        let seed = (0..100).find(|&seed| d.propose(seed).is_ok()).unwrap();
        let proposed = d.shown().clone();
        assert_eq!(proposed.part(3).unwrap().pattern, Pattern::Chevron);
        assert_eq!(orig.part(4), proposed.part(4));
        d.before = true;
        assert_eq!(d.shown(), &orig);
        d.reject();
        assert_eq!(d.family, orig);
        d.propose(seed).unwrap();
        d.use_variant().unwrap();
        assert_eq!(d.family, proposed);
        d.undo();
        assert_eq!(d.family, orig);
        d.redo();
        assert_eq!(d.family, proposed);
        d.propose(u32::MAX)
            .or_else(|_| d.propose(u32::MAX - 1))
            .unwrap();
        let start = d.shown().seed;
        d.find_fit().unwrap();
        let next = d.shown();
        assert_eq!(next.seed, start.wrapping_add(d.attempts.into()));
        assert_eq!(next, &d.family.propose(next.seed, &d.reroll).unwrap());
        assert!(next.qualify().is_ok());
        assert_eq!(d.family, proposed);
        d.reject();
        d.edit(|f, _| {
            f.habitat.gap = 12;
            Ok(())
        })
        .unwrap();
        assert!((0..100).any(|s| d.propose(s).is_ok()));
        assert!(d.use_variant().is_err());
        let failed = d.alternative.clone();
        assert!(d.find_fit().unwrap_err().contains("8 seeds"));
        assert_eq!(d.alternative, failed);
        d.reject();
        d.undo();
        assert_eq!(d.family, proposed);
    }
}

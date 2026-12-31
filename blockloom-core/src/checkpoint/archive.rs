//! A save witnesses a fact at a particular cut. A later import records knowledge only.

use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Access {
    #[default]
    Closed,
    Read,
    Import,
}

/// A family-scoped accepted occurrence. Turns can coincide on unrelated branches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventId {
    pub sequence: u64,
    family: [u8; 16],
}

impl Ticket {
    pub(super) fn event(&self, sequence: u64) -> EventId {
        let family = uuid::Uuid::parse_str(&self.family).expect("validated family");
        EventId {
            sequence,
            family: family.into_bytes(),
        }
    }
}

/// One accepted semantic effect, independently of later saves and head changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub id: EventId,
    pub point: Point,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub id: EventId,
    pub point: Point,
    pub access: Access,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub id: EventId,
    pub recipient: Point,
    pub source: Record,
}

const DENIED: &str = "Archive unavailable: check the room and recording permissions";

impl<S: Snapshot> Book<S> {
    fn witness(&self, source: Record) -> Result<&Cut<S>> {
        self.branch(source.point.branch)?
            .saved(source.point.turn)
            .filter(|c| c.record == Some(source))
            .ok_or_else(|| "Unknown recording: choose a saved event".into())
    }

    pub(super) fn validate_history(&self) -> Result<()> {
        let bad = "Invalid event provenance: restore a verified copy";
        let mut used = BTreeSet::new();
        let mut events = BTreeMap::new();
        let mut last_birth = 0;
        let family = self.ticket.event(0).family;
        for revision in self.custody.revisions() {
            if !used.insert(revision) {
                return Err(bad.into());
            }
        }
        for b in &self.branches {
            let (mut acquired, mut effect) = match b.origin {
                Origin::Root if b.born == 0 => (None, None),
                Origin::Fork(p) => {
                    let parent = self.branch(p.branch)?.saved(p.turn).ok_or(bad)?;
                    if b.born <= last_birth
                        || b.born > self.ticket.revision
                        || self
                            .custody
                            .issued_at()
                            .is_some_and(|stamp| b.born >= stamp.revision)
                        || b.born <= parent.record.ok_or(bad)?.id.sequence
                        || !used.insert(b.born)
                    {
                        return Err(bad.into());
                    }
                    (parent.note, parent.state.effect())
                }
                _ => return Err(bad.into()),
            };
            last_birth = b.born;
            let (mut turn, mut previous) = (0, b.born);
            if b.head().is_some_and(|h| h.record.is_some()) {
                return Err(bad.into());
            }
            for (index, cut) in b.checkpoints.iter().chain(b.head()).enumerate() {
                if (acquired.is_some() && cut.note != acquired)
                    || (effect.is_some() && cut.state.effect() != effect)
                {
                    return Err(bad.into());
                }
                let mut fresh = [None; 2];
                if acquired.is_none()
                    && let Some(note) = cut.note
                {
                    self.witness(note.source)?;
                    if note.source.access != Access::Import
                        || note.id.sequence <= note.source.id.sequence
                        || note.recipient.branch == note.source.point.branch
                    {
                        return Err(bad.into());
                    }
                    acquired = Some(note);
                    fresh[0] = Some(Event {
                        id: note.id,
                        point: note.recipient,
                    });
                }
                if effect.is_none() {
                    effect = cut.state.effect();
                    fresh[1] = effect;
                }
                fresh.sort_unstable_by_key(|event| event.map(|e| e.point.turn));
                for event in fresh.into_iter().flatten() {
                    if event.id.family != family
                        || event.id.sequence > self.ticket.revision
                        || event.point.branch != b.id
                        || event.point.turn <= turn
                        || event.point.turn > cut.turn
                        || event.point.turn - turn > event.id.sequence.saturating_sub(previous)
                        || !used.insert(event.id.sequence)
                    {
                        return Err(bad.into());
                    }
                    events.insert(event.id.sequence, (event.point, true));
                    turn = event.point.turn;
                    previous = event.id.sequence;
                }
                if index < b.checkpoints.len() {
                    let event = cut.record.ok_or(bad)?;
                    if event.point
                        != (Point {
                            branch: b.id,
                            turn: cut.turn,
                        })
                        || event.id.family != family
                        || event.id.sequence > self.ticket.revision
                        || cut.turn - turn >= event.id.sequence.saturating_sub(previous)
                        || !used.insert(event.id.sequence)
                    {
                        return Err(bad.into());
                    }
                    events.insert(event.id.sequence, (event.point, false));
                    previous = event.id.sequence;
                    turn = cut.turn;
                } else if cut.turn - turn > self.ticket.revision.saturating_sub(previous) {
                    return Err(bad.into());
                }
            }
        }
        self.custody.check_events(
            events,
            custody::Stamp {
                revision: self.ticket.revision,
                point: self.point(self.selected).ok_or(bad)?,
            },
            self.branches
                .iter()
                .filter_map(|b| Some((b.id.number(), self.point(b.id)?)))
                .collect(),
        )
    }

    pub(super) fn observed(&self, note: Observation, fact: &str, access: Access) -> Result<bool> {
        if access != Access::Import
            || note.source.access != Access::Import
            || self.live(self.selected)?.note != Some(note)
        {
            return Err(DENIED.into());
        }
        self.witness(note.source)?.state.observed(fact)
    }

    pub(super) fn import(&mut self, event: Record, revision: u64) -> Result<()> {
        if event.access != Access::Import {
            return Err(DENIED.into());
        }
        self.witness(event)?;
        if self.selected == event.point.branch {
            return Err("Same branch: inspect another branch's recording".into());
        }
        let Status::Live(head) = &mut self.branches[self.selected.0 as usize - 1].status else {
            unreachable!()
        };
        if head.note.is_some() {
            return Err("Observation already held: inspect the existing note".into());
        }
        head.turn = head
            .turn
            .checked_add(1)
            .ok_or("No more turns: choose a different branch")?;
        head.note = Some(Observation {
            id: self.ticket.event(revision),
            recipient: Point {
                branch: self.selected,
                turn: head.turn,
            },
            source: event,
        });
        Ok(())
    }
}

impl<S: Snapshot> Session<S> {
    /// Set only by the trusted host from current project or pack policy. Closed on every open.
    pub fn set_access(&mut self, access: Access) {
        self.access = if self.requires_reopen() {
            Access::Closed
        } else {
            access
        };
    }

    pub fn recordings(&self) -> impl Iterator<Item = Record> + '_ {
        self.branches()
            .iter()
            .flat_map(|b| b.checkpoints.iter())
            .filter_map(|c| c.record)
            .filter(|r| self.access != Access::Closed && r.access != Access::Closed)
    }

    pub fn inspect(&self, record: Record) -> Result<&S> {
        if self.access == Access::Closed || record.access == Access::Closed {
            return Err(DENIED.into());
        }
        Ok(&self.book.witness(record)?.state)
    }

    pub fn observation(&self) -> Option<Observation> {
        self.head().note.filter(|_| self.access == Access::Import)
    }
}

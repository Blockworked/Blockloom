//! Offline forks for stopped, self-contained rooms. Only the selected head can advance.
//! Each head and checkpoint owns a complete value. One atomic publication also selects it.

mod disk;
pub mod living;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::path::Path;

type Result<T> = std::result::Result<T, String>;

/// A deterministic, canonical value codec. All effects must settle inside a turn.
/// Bump PROFILE for a change of game, rules, assets with gameplay meaning or schema.
pub trait Snapshot: Serialize + DeserializeOwned + Eq {
    const PROFILE: &'static str;
    type Action: Serialize;

    /// Reject inconsistent or incomplete state, including pending work.
    fn validate(&self, at: Point, inherited: Option<&Self>) -> Result<()>;
    /// Refuse retirement while the room still owes work.
    fn can_retire(&self) -> Result<()> {
        Ok(())
    }

    /// Operates on a private copy. No external effects or mutable handles.
    fn advance(&mut self, action: Self::Action, at: Point) -> Result<()>;
}

/// Within one family, numbers are allocated once in creation order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchId(u64);

impl BranchId {
    pub fn number(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub branch: BranchId,
    pub turn: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Origin {
    Root,
    Fork(Point),
}

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cut<S> {
    pub turn: u64,
    pub state: S,
}

#[derive(PartialEq, Serialize, Deserialize)]
enum Status<S> {
    Live(Cut<S>),
    Retired,
}

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Branch<S> {
    pub id: BranchId,
    pub name: String,
    pub origin: Origin,
    status: Status<S>,
    pub checkpoints: Vec<Cut<S>>,
}

impl<S> Branch<S> {
    pub fn head(&self) -> Option<&Cut<S>> {
        match &self.status {
            Status::Live(cut) => Some(cut),
            Status::Retired => None,
        }
    }

    fn saved(&self, turn: u64) -> Option<&Cut<S>> {
        let i = self
            .checkpoints
            .binary_search_by_key(&turn, |c| c.turn)
            .ok()?;
        self.checkpoints.get(i)
    }
}

/// Send the ticket displayed when the player chose the action, even after reconnect.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ticket {
    family: String,
    revision: u64,
}

#[derive(Serialize)]
pub enum Change<A> {
    Play(A),
    Save,
    Fork { from: Point, name: String },
    Select(BranchId),
    Delete(BranchId),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Applied,
    AlreadyApplied,
}

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book<S> {
    format: u32,
    profile: String,
    ticket: Ticket,
    last_request: Option<[u8; 32]>,
    selected: BranchId,
    branches: Vec<Branch<S>>,
}

fn check_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.trim() != name
        || name.chars().count() > 32
        || name.chars().any(char::is_control)
    {
        return Err("Invalid branch name: use 1 to 32 visible characters".into());
    }
    Ok(())
}

impl<S: Snapshot> Book<S> {
    fn branch(&self, id: BranchId) -> Result<&Branch<S>> {
        let index = usize::try_from(id.0).ok().and_then(|n| n.checked_sub(1));
        index
            .and_then(|i| self.branches.get(i))
            .filter(|b| b.id == id)
            .ok_or_else(|| "Unknown branch: check the family and branch number".into())
    }

    fn live(&self, id: BranchId) -> Result<&Cut<S>> {
        self.branch(id)?
            .head()
            .ok_or_else(|| "Branch deleted: choose a live branch".into())
    }

    fn validate(&self) -> Result<()> {
        if self.format != 1 || self.profile != S::PROFILE || self.profile.is_empty() {
            return Err(
                "Unsupported checkpoint: open it with the matching game and version".into(),
            );
        }
        let valid_family = uuid::Uuid::parse_str(&self.ticket.family)
            .is_ok_and(|id| id.get_version_num() == 4 && id.to_string() == self.ticket.family);
        if !valid_family || self.last_request.is_some() != (self.ticket.revision != 0) {
            return Err("Invalid checkpoint identity: restore a verified copy".into());
        }
        self.live(self.selected)?;
        let bad = "Invalid checkpoint history: restore a verified copy";
        let mut min_revision = 0u64;
        for (i, b) in self.branches.iter().enumerate() {
            if b.id.0 != i as u64 + 1 {
                return Err(bad.into());
            }
            check_name(&b.name)?;
            // Strict birth order rules out cycles, including through retired parents.
            let source = match b.origin {
                Origin::Root if i == 0 => None,
                Origin::Fork(p) if p.branch.0 < b.id.0 => {
                    min_revision = min_revision.checked_add(1).ok_or(bad)?;
                    Some(self.branch(p.branch)?.saved(p.turn).ok_or(bad)?)
                }
                _ => return Err(bad.into()),
            };
            let mut previous = None;
            for cut in &b.checkpoints {
                if previous.is_some_and(|t| t >= cut.turn) {
                    return Err(bad.into());
                }
                previous = Some(cut.turn);
                min_revision = min_revision.checked_add(1).ok_or(bad)?;
            }
            if let Some(head) = b.head() {
                if previous.is_some_and(|t| t > head.turn)
                    || b.saved(head.turn)
                        .is_some_and(|cut| cut.state != head.state)
                {
                    return Err(bad.into());
                }
                min_revision = min_revision.checked_add(head.turn).ok_or(bad)?;
            } else {
                min_revision = min_revision
                    .checked_add(previous.unwrap_or(0))
                    .and_then(|n| n.checked_add(1))
                    .ok_or(bad)?;
            }
            for cut in b.checkpoints.iter().chain(b.head()) {
                cut.state.validate(
                    Point {
                        branch: b.id,
                        turn: cut.turn,
                    },
                    source.map(|s| &s.state),
                )?;
                if cut.turn == 0 && source.is_some_and(|s| s.state != cut.state) {
                    return Err(bad.into());
                }
            }
        }
        if min_revision > self.ticket.revision {
            return Err(bad.into());
        }
        Ok(())
    }

    fn apply(&mut self, change: Change<S::Action>) -> Result<()> {
        let index = self.selected.0 as usize - 1;
        match change {
            Change::Play(action) => {
                let Status::Live(head) = &mut self.branches[index].status else {
                    unreachable!()
                };
                head.turn = head
                    .turn
                    .checked_add(1)
                    .ok_or("Turn limit reached: fork a checkpoint")?;
                head.state.advance(
                    action,
                    Point {
                        branch: self.selected,
                        turn: head.turn,
                    },
                )?;
            }
            Change::Save => {
                let head = self.live(self.selected)?;
                if self.branches[index].saved(head.turn).is_some() {
                    return Err("Already saved: fork this checkpoint or play another turn".into());
                }
                let copy = disk::copy(head)?;
                self.branches[index].checkpoints.push(copy);
            }
            Change::Fork { from, name } => {
                check_name(&name)?;
                let parent = self.branch(from.branch)?;
                if parent.head().is_none() {
                    return Err("Parent deleted: fork a live branch".into());
                }
                let cut = parent
                    .saved(from.turn)
                    .ok_or("Checkpoint missing: save before forking")?;
                let state = disk::copy(&cut.state)?;
                self.selected = BranchId(self.branches.len() as u64 + 1);
                self.branches.push(Branch {
                    id: self.selected,
                    name,
                    origin: Origin::Fork(from),
                    status: Status::Live(Cut { turn: 0, state }),
                    checkpoints: Vec::new(),
                });
            }
            Change::Select(id) => {
                self.live(id)?;
                self.selected = id;
            }
            Change::Delete(id) => {
                if self.selected == id {
                    return Err("Active branch: switch away before deleting it".into());
                }
                self.live(id)?.state.can_retire()?;
                let pinned: std::collections::BTreeSet<_> = self
                    .branches
                    .iter()
                    .filter_map(|b| match b.origin {
                        Origin::Fork(p) if p.branch == id => Some(p.turn),
                        _ => None,
                    })
                    .collect();
                let b = &mut self.branches[id.0 as usize - 1];
                b.status = Status::Retired;
                b.checkpoints.retain(|c| pinned.contains(&c.turn));
            }
        }
        Ok(())
    }
}

/// Holds the exclusive native writer lock until dropped. Creation is always explicit.
pub struct Session<S> {
    disk: disk::Store,
    book: Book<S>,
}

impl<S: Snapshot> Session<S> {
    pub fn create(dir: &Path, name: &str, initial: S) -> Result<Self> {
        let root = BranchId(1);
        let book = Book {
            format: 1,
            profile: S::PROFILE.into(),
            ticket: Ticket {
                family: uuid::Uuid::new_v4().to_string(),
                revision: 0,
            },
            last_request: None,
            selected: root,
            branches: vec![Branch {
                id: root,
                name: name.into(),
                origin: Origin::Root,
                status: Status::Live(Cut {
                    turn: 0,
                    state: initial,
                }),
                checkpoints: Vec::new(),
            }],
        };
        let disk = disk::Store::create(dir, &book)?;
        Ok(Self { disk, book })
    }

    pub fn open(dir: &Path) -> Result<Self> {
        let disk = disk::Store::open(dir)?;
        let book = disk.read()?;
        Ok(Self { disk, book })
    }

    pub fn ticket(&self) -> Ticket {
        self.book.ticket.clone()
    }
    pub fn branches(&self) -> &[Branch<S>] {
        &self.book.branches
    }
    pub fn active(&self) -> &Branch<S> {
        &self.book.branches[self.book.selected.0 as usize - 1]
    }
    pub fn head(&self) -> &Cut<S> {
        self.active().head().expect("validated selection")
    }

    /// A lost reply can be retried exactly until another command commits.
    pub fn commit(&mut self, expected: &Ticket, change: Change<S::Action>) -> Result<Outcome> {
        use sha2::{Digest, Sha256};
        let request: [u8; 32] =
            Sha256::digest(serde_json::to_vec(&(expected, &change)).map_err(|e| e.to_string())?)
                .into();
        let mut next = self.disk.current(&self.book)?;
        if expected != &next.ticket {
            if next.last_request == Some(request) {
                return Ok(Outcome::AlreadyApplied);
            }
            return Err("Stale checkpoint request: refresh the selected branch".into());
        }
        next.apply(change)?;
        next.ticket.revision = expected
            .revision
            .checked_add(1)
            .ok_or("Revision limit reached: start a new family")?;
        next.last_request = Some(request);
        self.disk.publish(&self.book, &next)?;
        self.book = next;
        Ok(Outcome::Applied)
    }
}

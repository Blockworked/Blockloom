//! Offline forks for stopped, self-contained rooms. Only the selected head can advance.
//! Each head and checkpoint owns a complete value. One atomic publication also selects it.

mod archive;
pub use archive::{Access, Event, EventId, Observation, Record};
pub mod custody;
use custody::{Custody, Phase, Transfer};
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
    /// Check monotone provider state against earlier marks on this branch.
    fn follows(
        &self,
        _earlier: Option<&Self>,
        _from: u64,
        _to: u64,
        _import: Option<u64>,
    ) -> Result<()> {
        Ok(())
    }

    /// Read one declared fact from an authorized, immutable witness.
    fn observed(&self, _fact: &str) -> Result<bool> {
        Err("Unsupported observation: use a fact declared by the room".into())
    }

    /// Refuse retirement while the room still owes work.
    fn can_retire(&self) -> Result<()> {
        Ok(())
    }

    /// Count mandatory provider steps, each growing the encoded head by at most 128 bytes.
    fn pending_steps(&self) -> u8 {
        0
    }

    /// Qualify a stopped arrival location, never a live physics body.
    fn landing(&self) -> Result<()> {
        Err("No courier endpoint: use a room with an authored landing".into())
    }

    /// Operates on a private copy. No external effects or mutable handles.
    fn advance(&mut self, action: Self::Action, at: Event) -> Result<()>;
    /// This profile permits a single permanent branch-local payout.
    fn effect(&self) -> Option<Event> {
        None
    }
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
    record: Option<Record>,
    note: Option<Observation>,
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
    born: u64,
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
    Decide {
        note: Observation,
        fact: String,
        yes: A,
        no: A,
    },
    Import(Record),
    Travel(Transfer),
    Fork {
        from: Point,
        name: String,
    },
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
    custody: Custody,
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
            let mut prior: Option<&Cut<S>> = None;
            for cut in b.checkpoints.iter().chain(b.head()) {
                cut.state.validate(
                    Point {
                        branch: b.id,
                        turn: cut.turn,
                    },
                    source.map(|s| &s.state),
                )?;
                let earlier = prior.or(source);
                let from = prior.map_or(0, |last| last.turn);
                let imported = cut
                    .note
                    .filter(|_| earlier.is_none_or(|last| last.note.is_none()))
                    .map(|note| note.recipient.turn);
                if imported.is_some_and(|turn| turn <= from || turn > cut.turn) {
                    return Err(bad.into());
                }
                cut.state
                    .follows(earlier.map(|c| &c.state), from, cut.turn, imported)?;
                prior = Some(cut);
                if cut.turn == 0 && source.is_some_and(|s| s.state != cut.state) {
                    return Err(bad.into());
                }
            }
        }
        if min_revision > self.ticket.revision {
            return Err(bad.into());
        }
        if self.custody.revision() > self.ticket.revision {
            return Err(bad.into());
        }
        self.custody.validate(self.selected, |id| self.point(id))?;
        match self.custody.phase() {
            Phase::Ready => {
                let to = self.custody.destination().ok_or(bad)?;
                self.live(to.branch)?.state.landing()?;
                self.live(self.selected)?.state.landing()?;
            }
            Phase::Transit | Phase::Activated => self.live(self.selected)?.state.landing()?,
            _ => {}
        }
        self.validate_history()
    }

    fn point(&self, branch: BranchId) -> Option<Point> {
        Some(Point {
            branch,
            turn: self.live(branch).ok()?.turn,
        })
    }

    // Binding ends free selection. No live room may depend on it to clear a landing.
    fn check_endpoints(&self) -> Result<()> {
        let mut other = false;
        for branch in &self.branches {
            if let Some(head) = branch.head() {
                head.state.landing().map_err(|_| {
                    format!(
                        "Blocked branch #{}: move to a clear landing there before binding",
                        branch.id.number()
                    )
                })?;
                other |= branch.id != self.selected;
            }
        }
        if !other {
            return Err("No other destination: save and fork first".into());
        }
        Ok(())
    }

    fn play(&mut self, action: S::Action, revision: u64) -> Result<()> {
        let Status::Live(head) = &mut self.branches[self.selected.0 as usize - 1].status else {
            unreachable!()
        };
        head.turn = head
            .turn
            .checked_add(1)
            .ok_or("Turn limit reached: fork a checkpoint")?;
        head.state.advance(
            action,
            Event {
                id: self.ticket.event(revision),
                point: Point {
                    branch: self.selected,
                    turn: head.turn,
                },
            },
        )
    }

    fn apply(&mut self, change: Change<S::Action>, access: Access, revision: u64) -> Result<()> {
        let index = self.selected.0 as usize - 1;
        match change {
            Change::Travel(transfer) => {
                if transfer == Transfer::Bind {
                    self.check_endpoints()?;
                } else if matches!(transfer, Transfer::Depart { .. }) {
                    self.live(self.selected)?.state.landing()?;
                }
                if matches!(transfer, Transfer::Ready | Transfer::Activate) {
                    let to = self
                        .custody
                        .destination()
                        .ok_or("No transit: depart first")?;
                    self.live(to.branch)?.state.landing()?;
                }
                let mut custody = self.custody.clone();
                self.selected =
                    custody.apply(transfer, self.selected, |id| self.point(id), revision)?;
                self.custody = custody;
            }
            Change::Play(action) => self.play(action, revision)?,
            Change::Decide {
                note,
                fact,
                yes,
                no,
            } => {
                let observed = self.observed(note, &fact, access)?;
                self.play(if observed { yes } else { no }, revision)?;
            }
            Change::Import(record) => self.import(record, revision)?,
            Change::Save => {
                let head = self.live(self.selected)?;
                if self.branches[index].saved(head.turn).is_some() {
                    return Err("Already saved: fork this checkpoint or play another turn".into());
                }
                let mut copy = disk::copy(head)?;
                copy.record = Some(Record {
                    id: self.ticket.event(revision),
                    point: Point {
                        branch: self.selected,
                        turn: head.turn,
                    },
                    access,
                });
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
                let note = cut.note;
                self.selected = BranchId(self.branches.len() as u64 + 1);
                self.branches.push(Branch {
                    id: self.selected,
                    name,
                    origin: Origin::Fork(from),
                    born: revision,
                    status: Status::Live(Cut {
                        turn: 0,
                        state,
                        note,
                        record: None,
                    }),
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
                let mut pinned: std::collections::BTreeSet<_> = self
                    .branches
                    .iter()
                    .filter_map(|b| match b.origin {
                        Origin::Fork(p) if p.branch == id => Some(p.turn),
                        _ => None,
                    })
                    .collect();
                for cut in self
                    .branches
                    .iter()
                    .flat_map(|b| b.checkpoints.iter().chain(b.head()))
                {
                    if let Some(note) = cut.note
                        && note.source.point.branch == id
                    {
                        pinned.insert(note.source.point.turn);
                    }
                }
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
    access: Access,
    travel: bool,
    armed: bool,
    ready: bool,
    uncertain: bool,
}

impl<S: Snapshot> Session<S> {
    pub fn create(dir: &Path, name: &str, initial: S) -> Result<Self> {
        Self::create_if(dir, name, initial, || true)
    }

    pub fn create_if(
        dir: &Path,
        name: &str,
        initial: S,
        current: impl Fn() -> bool,
    ) -> Result<Self> {
        disk::permitted(&current)?;
        let root = BranchId(1);
        let book = Book {
            format: 1,
            profile: S::PROFILE.into(),
            ticket: Ticket {
                family: uuid::Uuid::new_v4().to_string(),
                revision: 0,
            },
            last_request: None,
            custody: Custody::default(),
            selected: root,
            branches: vec![Branch {
                id: root,
                name: name.into(),
                origin: Origin::Root,
                born: 0,
                status: Status::Live(Cut {
                    turn: 0,
                    state: initial,
                    record: None,
                    note: None,
                }),
                checkpoints: Vec::new(),
            }],
        };
        let disk = disk::Store::create(dir, &book, &current)?;
        Ok(Self {
            disk,
            book,
            access: Access::Closed,
            travel: false,
            armed: false,
            ready: false,
            uncertain: false,
        })
    }

    pub fn open(dir: &Path) -> Result<Self> {
        let disk = disk::Store::open(dir)?;
        let book = disk.read()?;
        Ok(Self {
            disk,
            book,
            access: Access::Closed,
            travel: false,
            armed: false,
            ready: false,
            uncertain: false,
        })
    }

    pub fn custody(&self) -> &Custody {
        &self.book.custody
    }
    pub fn access(&self) -> Access {
        self.access
    }
    pub fn travel_enabled(&self) -> bool {
        self.travel && !self.uncertain
    }
    pub fn enable_travel(&mut self, enabled: bool) {
        self.travel = enabled;
        if !enabled {
            self.armed = false;
            self.ready = false;
        }
    }
    pub fn requires_reopen(&self) -> bool {
        self.uncertain
    }
    pub fn controlled(&self) -> bool {
        !self.uncertain
            && (!self.custody().bound()
                || (self.armed && self.custody().controlled() && self.travel))
    }
    pub fn spendable(&self) -> bool {
        self.controlled() && self.custody().spendable()
    }
    pub fn check_bind(&self) -> Result<()> {
        if !self.travel_enabled() || self.custody().bound() {
            return Err("Cannot bind: check travel permissions and the current holder".into());
        }
        self.book.check_endpoints()
    }
    pub fn ready(&self) -> bool {
        !self.uncertain && self.ready && self.travel && self.custody().phase() == Phase::Ready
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
        self.commit_if(expected, change, || true)
    }

    /// Recheck the caller's independent lease after staging, immediately before publication.
    pub fn commit_if(
        &mut self,
        expected: &Ticket,
        change: Change<S::Action>,
        current: impl Fn() -> bool,
    ) -> Result<Outcome> {
        disk::permitted(&current)?;
        use sha2::{Digest, Sha256};
        if self.uncertain {
            return Err("Checkpoint outcome uncertain: reopen before continuing".into());
        }
        if matches!(change, Change::Import(_) | Change::Decide { .. })
            && self.access != Access::Import
        {
            return Err("Import denied: enable archive and observation access".into());
        }
        if !self.travel && (matches!(change, Change::Travel(_)) || self.custody().bound()) {
            return Err("Transfer disabled: restore the room permission".into());
        }
        let request: [u8; 32] =
            Sha256::digest(serde_json::to_vec(&(expected, &change)).map_err(|e| e.to_string())?)
                .into();
        let mut next = self.disk.current(&self.book).inspect_err(|_| {
            self.uncertain = true;
            self.access = Access::Closed;
        })?;
        if expected != &next.ticket {
            if next.last_request == Some(request) {
                disk::permitted(&current)?;
                return Ok(Outcome::AlreadyApplied);
            }
            return Err("Stale checkpoint request: refresh the selected branch".into());
        }

        next.ticket.revision = expected
            .revision
            .checked_add(1)
            .ok_or("Revision limit reached: start a new family")?;
        let transfer = match &change {
            Change::Travel(t) => Some(*t),
            _ => None,
        };
        match transfer {
            Some(Transfer::Activate) if !self.ready() => {
                return Err("Stale landing: check the destination again".into());
            }
            Some(
                Transfer::Ready | Transfer::Cancel | Transfer::Acknowledge | Transfer::Activate,
            ) => (),
            _ if !self.controlled() => {
                return Err(
                    "Input suspended: finish transit and acknowledge the new installation".into(),
                );
            }
            None if self.custody().bound()
                && matches!(
                    change,
                    Change::Select(_) | Change::Delete(_) | Change::Fork { .. }
                ) =>
            {
                return Err(
                    "Courier owns this family: use travel between existing branches".into(),
                );
            }
            _ => (),
        }
        next.apply(change, self.access, next.ticket.revision)?;
        next.last_request = Some(request);
        if let Err(error) = self.disk.publish(&self.book, &next, &current) {
            if self.disk.current(&self.book).is_err() {
                self.uncertain = true;
                self.access = Access::Closed;
                return Err(format!(
                    "Checkpoint outcome uncertain ({error}): reopen before continuing"
                ));
            }
            return Err(error);
        }
        if let Some(t) = transfer {
            self.ready = t == Transfer::Ready;
            self.armed = next.custody.controlled();
        }
        self.book = next;
        Ok(Outcome::Applied)
    }
}

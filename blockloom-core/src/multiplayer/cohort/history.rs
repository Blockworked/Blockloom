use super::*;
use std::collections::{BTreeMap, VecDeque};

pub type Run = [u8; 16];

/// Stable across reconnects. The lease authorizes writes and is never part of the dedupe key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CommandId {
    pub run: Run,
    pub seat: u8,
    pub sequence: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OccurrenceId {
    pub run: Run,
    pub number: u64,
}

/// One authenticated invitation names one permanent player in this public match.
/// Ownership changes fence new writes without invalidating sealed command IDs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lease {
    pub term: u64,
    pub generation: u64,
}

impl Lease {
    pub fn next_host(self) -> Result<Self, String> {
        Ok(Self {
            term: self
                .term
                .checked_add(1)
                .ok_or("Host counter exhausted: start a new match")?,
            generation: 1,
        })
    }
    pub fn next_assignment(self) -> Result<Self, String> {
        Ok(Self {
            term: self.term,
            generation: self
                .generation
                .checked_add(1)
                .ok_or("Seat counter exhausted: restart the host")?,
        })
    }
    pub(super) fn follows(self, old: Self) -> bool {
        self.term > 0
            && self.generation > 0
            && (self.term > old.term
                || (self.term == old.term && self.generation >= old.generation))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub run: Run,
    pub seat: u8,
    pub sequence: u64,
    pub lease: Lease,
    /// Last sealed tick observed by the sender. Only the host chooses the application tick.
    pub observed: u64,
    pub input: Input,
}

impl Command {
    pub fn id(self) -> CommandId {
        CommandId {
            run: self.run,
            seat: self.seat,
            sequence: self.sequence,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    pub manifest: Hash,
    pub run: Run,
    pub lease: Lease,
    pub high: [u64; 2],
    pub state: State,
    pub event_cursor: u64,
    pub state_hash: Hash,
    pub prefix: Hash,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub run: Run,
    pub lease: Lease,
    pub tick: u64,
    /// Seat order is the accepted ordinal. None means an explicit neutral step.
    pub accepted: [Option<Command>; 2],
    /// Occurrence identity is (run, events_before + 1 + ordinal).
    pub events_before: u64,
    pub effects: Vec<Effect>,
    pub state_hash: Hash,
    pub prefix: Hash,
}

impl Receipt {
    /// The accepted ordinal is the seat's slot, even if an earlier slot is neutral.
    pub fn accepted_at(&self, id: CommandId) -> Option<(u64, u8)> {
        self.accepted
            .get(usize::from(id.seat))?
            .filter(|cmd| cmd.id() == id)
            .map(|_| (self.tick, id.seat))
    }

    pub fn occurrence(&self, ordinal: usize) -> Option<(OccurrenceId, Effect)> {
        let effect = *self.effects.get(ordinal)?;
        let number = self
            .events_before
            .checked_add(ordinal as u64)?
            .checked_add(1)?;
        Some((
            OccurrenceId {
                run: self.run,
                number,
            },
            effect,
        ))
    }

    pub fn anchor(&self) -> Hash {
        hash(b"checkpoint", &[&self.state_hash, &self.prefix])
    }

    pub fn input_bytes(&self) -> Vec<u8> {
        let mut out = self.run.to_vec();
        out.extend(self.lease.term.to_le_bytes());
        out.extend(self.lease.generation.to_le_bytes());
        out.extend(self.tick.to_le_bytes());
        for cmd in self.accepted {
            out.push(cmd.is_some() as u8);
            if let Some(c) = cmd {
                out.extend(c.run);
                out.push(c.seat);
                out.extend(c.sequence.to_le_bytes());
                out.extend(c.lease.term.to_le_bytes());
                out.extend(c.lease.generation.to_le_bytes());
                out.extend(c.observed.to_le_bytes());
                out.extend([c.input.dx as u8, c.input.dy as u8, c.input.dash as u8]);
            }
        }
        out
    }

    pub fn effect_bytes(&self) -> Vec<u8> {
        let mut out = self.events_before.to_le_bytes().to_vec();
        out.extend((self.effects.len() as u64).to_le_bytes());
        for &e in &self.effects {
            match e {
                Effect::Cross { seat, from, to } => {
                    out.extend([1, seat, from.x, from.y, to.x, to.y])
                }
                Effect::Collect { seat, at } => out.extend([2, seat, at.x, at.y]),
                Effect::Win { seat } => out.extend([3, seat]),
                Effect::Dash { seat } => out.extend([4, seat]),
                Effect::Restart => out.push(5),
                Effect::Sluice { wet } => out.extend([6, wet.into()]),
            }
        }
        out
    }
}

impl Checkpoint {
    pub fn new(arena: &Arena, manifest: Hash, run: Run) -> Result<Self, String> {
        let mut cp = Self {
            manifest,
            run,
            lease: Lease::default(),
            high: [0; 2],
            state: arena.initial()?,
            event_cursor: 0,
            state_hash: [0; 32],
            prefix: [0; 32],
        };
        cp.state_hash = cp.digest();
        cp.prefix = hash(b"origin", &[&manifest, &run, &cp.state_hash]);
        Ok(cp)
    }

    fn digest(&self) -> Hash {
        hash(
            b"state",
            &[
                &self.manifest,
                &self.run,
                &self.lease.term.to_le_bytes(),
                &self.lease.generation.to_le_bytes(),
                &self.high[0].to_le_bytes(),
                &self.high[1].to_le_bytes(),
                &self.state.canonical(),
                &self.event_cursor.to_le_bytes(),
            ],
        )
    }

    pub fn anchor(&self) -> Hash {
        hash(b"checkpoint", &[&self.state_hash, &self.prefix])
    }

    pub fn validate(&self, arena: &Arena, manifest: Hash, anchor: Hash) -> Result<(), String> {
        arena.validate()?;
        if self.manifest != manifest
            || !arena.valid_state(&self.state)
            || self.digest() != self.state_hash
            || self.anchor() != anchor
            || (self.state.tick == 0 && *self != Self::new(arena, manifest, self.run)?)
            || (self.state.tick > 0 && !self.lease.follows(Lease::default()))
        {
            return Err("Incompatible arena checkpoint: request a fresh matching baseline".into());
        }
        Ok(())
    }

    fn advance(
        &self,
        arena: &Arena,
        lease: Lease,
        accepted: [Option<Command>; 2],
    ) -> Result<(Self, Receipt), String> {
        if !lease.follows(self.lease) {
            return Err("Stale writer: rejoin the match".into());
        }
        let mut next = *self;
        next.lease = lease;
        let mut inputs = [Input::default(); 2];
        for (i, c) in accepted.iter().enumerate() {
            let Some(c) = c else { continue };
            if c.run != self.run
                || c.lease != lease
                || c.seat as usize != i
                || !c.input.valid()
                || c.sequence <= self.high[i]
                || c.sequence - self.high[i] > WINDOW as u64
                || c.observed > self.state.tick
                || self.state.tick - c.observed >= WINDOW as u64
            {
                return Err("Invalid accepted input: request a new baseline".into());
            }
            next.high[i] = c.sequence;
            inputs[i] = c.input;
        }
        let effects = arena.step(&mut next.state, inputs)?;
        next.event_cursor = self
            .event_cursor
            .checked_add(effects.len() as u64)
            .ok_or("Event counter exhausted: start a new match")?;
        next.state_hash = next.digest();
        let mut frame = Receipt {
            run: self.run,
            lease,
            tick: next.state.tick,
            accepted,
            events_before: self.event_cursor,
            effects,
            state_hash: next.state_hash,
            prefix: [0; 32],
        };
        next.prefix = hash(
            b"prefix",
            &[
                &self.manifest,
                &self.prefix,
                &frame.input_bytes(),
                &next.state_hash,
                &frame.effect_bytes(),
            ],
        );
        frame.prefix = next.prefix;
        Ok((next, frame))
    }

    /// Run the rules independently. Never copy a peer's resulting state into an accepted tick.
    pub fn replay(&self, arena: &Arena, row: &Receipt) -> Result<Self, String> {
        self.validate(arena, self.manifest, self.anchor())?;
        self.replay_validated(arena, row)
    }

    pub(super) fn replay_validated(&self, arena: &Arena, row: &Receipt) -> Result<Self, String> {
        if row.run != self.run
            || self.state.tick.checked_add(1) != Some(row.tick)
            || row.events_before != self.event_cursor
        {
            return Err("Discontinuous arena tape: install a complete baseline".into());
        }
        let (next, actual) = self.advance(arena, row.lease, row.accepted)?;
        let stage = if actual.effects != row.effects {
            "ordered effects"
        } else if actual.state_hash != row.state_hash {
            "state"
        } else if actual.prefix != row.prefix {
            "prefix"
        } else {
            return Ok(next);
        };
        Err(format!(
            "Arena tick {} differs in {stage}: compare the accepted tapes",
            row.tick
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    Pending,
    Duplicate(Box<Receipt>),
    Conflict,
    Expired,
    Denied,
    Rebase,
}

/// Replay and deduplication share the same sealed suffix. Queued proposals have no finality.
pub struct Authority {
    arena: Arena,
    base: Checkpoint,
    sealed: Checkpoint,
    recent: VecDeque<Receipt>,
    pending: [BTreeMap<u64, Command>; 2],
    pub(super) lease: Lease,
}

impl Authority {
    pub fn restore(
        arena: Arena,
        manifest: Hash,
        base: Checkpoint,
        anchor: Hash,
        tail: impl IntoIterator<Item = Receipt>,
    ) -> Result<Self, String> {
        base.validate(&arena, manifest, anchor)?;
        let mut host = Self {
            arena,
            base,
            sealed: base,
            recent: VecDeque::new(),
            pending: Default::default(),
            lease: base.lease,
        };
        for (i, row) in tail.into_iter().enumerate() {
            if i >= 2 * WINDOW {
                return Err("Arena tape too large: use a recent checkpoint".into());
            }
            let cp = host.sealed.replay_validated(&host.arena, &row)?;
            host.install(cp, row)?;
        }
        host.lease = host.sealed.lease.next_host()?;
        Ok(host)
    }
    pub fn sealed(&self) -> Checkpoint {
        self.sealed
    }
    pub fn lease(&self) -> Lease {
        self.lease
    }
    pub fn history(&self) -> (Checkpoint, &VecDeque<Receipt>) {
        (self.base, &self.recent)
    }
    pub fn fence(&mut self) -> Result<(), String> {
        self.lease = self.lease.next_assignment()?;
        self.pending = Default::default();
        Ok(())
    }
    /// The seat comes from the authenticated transport, never from the command.
    pub fn submit(&mut self, seat: usize, c: Command) -> Admission {
        if seat >= 2
            || c.seat as usize != seat
            || c.run != self.sealed.run
            || !c.input.valid()
            || c.sequence == 0
        {
            return Admission::Denied;
        }
        let high = self.sealed.high[seat];
        if c.sequence <= high {
            for row in self.recent.iter().rev() {
                if row.accepted_at(c.id()).is_some() {
                    return if row.accepted[seat] == Some(c) {
                        Admission::Duplicate(Box::new(row.clone()))
                    } else {
                        Admission::Conflict
                    };
                }
            }
            return Admission::Expired;
        }
        if c.lease != self.lease {
            return Admission::Denied;
        }
        if c.sequence - high > WINDOW as u64
            || c.observed > self.sealed.state.tick
            || self.sealed.state.tick - c.observed > WINDOW as u64 - (c.sequence - high)
        {
            return Admission::Rebase;
        }
        let prior = self.pending[seat].entry(c.sequence).or_insert(c);
        if prior != &c {
            Admission::Conflict
        } else {
            Admission::Pending
        }
    }

    fn install(&mut self, cp: Checkpoint, row: Receipt) -> Result<(), String> {
        if self.recent.len() == WINDOW {
            self.base = self
                .base
                .replay_validated(&self.arena, self.recent.front().unwrap())?;
            self.recent.pop_front();
        }
        self.recent.push_back(row);
        self.sealed = cp;
        Ok(())
    }

    /// On a store error the caller must stop the match before publishing anything.
    pub fn seal(
        &mut self,
        store: impl FnOnce(&Receipt) -> Result<(), String>,
    ) -> Result<&Receipt, String> {
        let accepted = std::array::from_fn(|i| self.pending[i].first_key_value().map(|(_, c)| *c));
        let (cp, row) = self.sealed.advance(&self.arena, self.lease, accepted)?;
        store(&row)?;
        self.install(cp, row)?;
        for (queue, c) in self.pending.iter_mut().zip(accepted) {
            if let Some(c) = c {
                queue.remove(&c.sequence);
            }
        }
        Ok(self.recent.back().unwrap())
    }
}

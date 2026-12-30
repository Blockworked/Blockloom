use super::*;
use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    pub seat: u8,
    pub lease: Lease,
    pub checkpoint: Checkpoint,
    pub anchor: Hash,
}

impl Authority {
    pub fn baseline(&self, seat: u8) -> Baseline {
        let checkpoint = self.sealed();
        Baseline {
            seat,
            lease: self.lease(),
            checkpoint,
            anchor: checkpoint.anchor(),
        }
    }
}

/// The renderer can only see one speculative position. Scores and cues are sealed.
pub struct Replica {
    rules: Rules,
    seat: usize,
    lease: Lease,
    confirmed: Checkpoint,
    tentative: VecDeque<(Command, State)>,
    delivered: VecDeque<Receipt>,
}

impl Replica {
    pub fn install(rules: Rules, manifest: Hash, b: Baseline) -> Result<Self, String> {
        b.checkpoint.validate(&rules.arena, manifest, b.anchor)?;
        if b.seat > 1 || !b.lease.follows(b.checkpoint.lease) {
            return Err("Invalid player assignment: rejoin with the current invite".into());
        }
        Ok(Self {
            rules,
            seat: b.seat as usize,
            lease: b.lease,
            confirmed: b.checkpoint,
            tentative: VecDeque::with_capacity(WINDOW),
            delivered: VecDeque::with_capacity(WINDOW),
        })
    }

    pub fn rebase(&mut self, b: Baseline) -> Result<(), String> {
        let next = &b.checkpoint;
        if b.seat as usize != self.seat
            || next.run != self.confirmed.run
            || next.state.tick < self.confirmed.state.tick
            || (next.state.tick == self.confirmed.state.tick && *next != self.confirmed)
            || (next.state.tick > self.confirmed.state.tick && !next.lease.follows(self.lease))
            || next.event_cursor < self.confirmed.event_cursor
            || match (self.confirmed.state.sluice, next.state.sluice) {
                (None, None) => false,
                (Some(old), Some(pair)) => !pair.follows(
                    old,
                    self.confirmed.state.tick,
                    next.state.tick - self.confirmed.state.tick,
                    self.rules.arena.sluice_ticks,
                    next.event_cursor - self.confirmed.event_cursor,
                    self.rules.arena.filling(&self.confirmed.state),
                ),
                _ => true,
            }
            || (0..2).any(|i| next.high[i] < self.confirmed.high[i])
            || !b.lease.follows(self.lease)
            || b.lease == self.lease
        {
            return Err("Stale baseline: use the current match invite".into());
        }
        *self = Self::install(self.rules.clone(), self.confirmed.manifest, b)?;
        Ok(())
    }

    pub fn confirmed(&self) -> Checkpoint {
        self.confirmed
    }
    pub fn depth(&self) -> usize {
        self.tentative.len()
    }
    pub fn local(&self) -> Option<Cell> {
        self.tentative
            .back()
            .filter(|_| self.rules.profile == Profile::Rollback)
            .map(|(_, s)| s.position[self.seat])
    }

    fn predict(&self, mut start: State, input: Input) -> Result<State, String> {
        if self.rules.profile == Profile::Rollback {
            let mut inputs = [Input::default(); 2];
            inputs[self.seat] = input;
            self.rules.arena.step(&mut start, inputs)?;
        }
        Ok(start)
    }

    pub fn propose(&mut self, input: Input) -> Result<Command, String> {
        if !input.valid() || self.depth() >= WINDOW {
            return Err("Invalid or full input history: request a fresh baseline".into());
        }
        let seq = self.confirmed.high[self.seat]
            .checked_add(self.depth() as u64 + 1)
            .ok_or("Sequence exhausted: start a new match")?;
        let cmd = Command {
            run: self.confirmed.run,
            seat: self.seat as u8,
            lease: self.lease,
            observed: self.confirmed.state.tick,
            sequence: seq,
            input,
        };
        let pre = self
            .tentative
            .back()
            .map_or(self.confirmed.state, |(_, s)| *s);
        let next = self.predict(pre, input)?;
        self.tentative.push_back((cmd, next));
        Ok(cmd)
    }

    /// Verify a contiguous batch before exposing even its first effect. A gap needs a new cut.
    pub fn receive(&mut self, rows: &[Receipt]) -> Result<Vec<Effect>, String> {
        if rows.len() > WINDOW {
            return Err("Too many receipts: request a fresh baseline".into());
        }
        let mut cp = self.confirmed;
        let mut fresh = Vec::new();
        let mut effects = Vec::new();
        for row in rows {
            if row.lease != self.lease || cp.run != row.run {
                return Err("Stale receipt: rejoin the match".into());
            }
            if row.tick <= cp.state.tick {
                if self.delivered.contains(row) || fresh.contains(&row) {
                    continue;
                }
                return Err("Conflicting or expired receipt: request a fresh baseline".into());
            }
            cp = cp.replay_validated(&self.rules.arena, row)?;
            if let Some(c) = row.accepted[self.seat] {
                let index = (c.sequence - self.confirmed.high[self.seat] - 1) as usize;
                if self.tentative.get(index).is_none_or(|(sent, _)| sent != &c) {
                    return Err("Accepted input differs: compare the player's tape".into());
                }
            }
            effects.extend_from_slice(&row.effects);
            fresh.push(row);
        }
        if fresh.is_empty() {
            return Ok(effects);
        }
        let n = (cp.high[self.seat] - self.confirmed.high[self.seat]) as usize;
        // The sealed checkpoint is the pre-state of the first surviving guess.
        let mut predicted = cp.state;
        let mut rebuilt = VecDeque::with_capacity(WINDOW);
        for &(cmd, _) in self.tentative.iter().skip(n) {
            predicted = self.predict(predicted, cmd.input)?;
            rebuilt.push_back((cmd, predicted));
        }
        self.tentative = rebuilt;
        self.confirmed = cp;
        for row in fresh {
            if self.delivered.len() == WINDOW {
                self.delivered.pop_front();
            }
            self.delivered.push_back(row.clone());
        }
        Ok(effects)
    }
}

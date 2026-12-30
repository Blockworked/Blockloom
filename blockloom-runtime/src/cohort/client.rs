use super::*;

pub(super) struct Player {
    link: Guest,
    rules: Rules,
    manifest: sim::Hash,
    replica: Option<sim::Replica>,
    assignment: Option<(usize, sim::Lease)>,
    due: Instant,
    refreshing: bool,
    pub failed: bool,
}

impl Player {
    pub fn new(link: Guest, rules: Rules, manifest: sim::Hash) -> Self {
        Self {
            link,
            rules,
            manifest,
            replica: None,
            assignment: None,
            due: Instant::now(),
            refreshing: false,
            failed: false,
        }
    }

    #[cfg(test)]
    pub(super) fn cut(&self) -> Option<sim::Checkpoint> {
        self.replica.as_ref().map(sim::Replica::confirmed)
    }

    #[cfg(test)]
    pub(super) fn diagnostics(&self) -> (usize, blockloom_net::TransportStats) {
        (
            self.replica.as_ref().map_or(0, sim::Replica::depth),
            self.link.stats(),
        )
    }

    fn refresh(&mut self, game: &mut MatchView) -> Result<(), String> {
        self.link.send(&encode(&Request::Refresh(game.lease))?)?;
        game.seat = None;
        game.local = None;
        game.input = default();
        game.status = "Resynchronizing".into();
        self.refreshing = true;
        Ok(())
    }

    fn apply(&mut self, game: &mut MatchView, rows: &mut Vec<sim::Receipt>) -> Result<(), String> {
        if rows.is_empty() {
            return Ok(());
        }
        if rows.len() > sim::WINDOW {
            rows.clear();
            return self.refresh(game);
        }
        let replica = self
            .replica
            .as_mut()
            .ok_or("Missing baseline: rejoin the match")?;
        game.effects.extend(replica.receive(rows)?);
        rows.clear();
        game.confirmed = replica.confirmed().state;
        Ok(())
    }

    pub fn poll(&mut self, game: &mut MatchView) -> Result<(), String> {
        let mut rows = Vec::new();
        for frame in self.link.poll()? {
            let reply = decode(&frame)?;
            match reply {
                Reply::Install(b) => {
                    if !self.refreshing {
                        self.apply(game, &mut rows)?;
                    }
                    if let Some(replica) = &mut self.replica {
                        replica.rebase(b.clone())?;
                    } else {
                        self.replica = Some(sim::Replica::install(
                            self.rules.clone(),
                            self.manifest,
                            b.clone(),
                        )?);
                    }
                    game.confirmed = b.checkpoint.state;
                    game.local = None;
                    game.input = default();
                    game.seat = None;
                    game.lease = b.lease;
                    game.rearm = true;
                    self.refreshing = false;
                    game.status = "Waiting for both players".into();
                    self.assignment = Some((b.seat as usize, b.lease));
                    self.link.send(&encode(&Request::Installed {
                        lease: b.lease,
                        anchor: b.anchor,
                    })?)?;
                }
                Reply::Ready(lease) if self.assignment.is_some_and(|(_, l)| l == lease) => {
                    game.seat = self.assignment.map(|(i, _)| i);
                    game.input = default();
                    game.status = "Playing".into();
                    self.due = Instant::now();
                }
                Reply::Tick(row) if !self.refreshing => rows.push(row),
                Reply::Tick(_) | Reply::Historical(_) => (),
                Reply::Rejected { id, reason } => {
                    return Err(format!(
                        "Input {} refused ({reason:?}): rejoin with a current invite",
                        id.sequence
                    ));
                }
                Reply::Ready(_) => return Err("Stale start: rejoin with a current invite".into()),
            }
        }
        self.apply(game, &mut rows)?;
        if game.seat.is_none() {
            return Ok(());
        }
        let replica = self.replica.as_mut().unwrap();
        let now = Instant::now();
        for _ in 0..4 {
            if self.due > now {
                break;
            }
            if replica.depth() == sim::WINDOW
                || now.duration_since(self.due) > STEP * sim::WINDOW as u32
            {
                return self.refresh(game);
            }
            let cmd = replica.propose(game.input)?;
            self.link.send(&encode(&Request::Move(cmd))?)?;
            game.input.dash = false;
            self.due += STEP;
            if self.due > now {
                game.input = default();
            }
        }
        game.local = replica.local();
        Ok(())
    }
}

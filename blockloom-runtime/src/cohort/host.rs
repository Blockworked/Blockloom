use super::*;

pub(super) struct Room {
    link: Host,
    store: store::MatchStore,
    connected: [bool; 2],
    installed: [bool; 2],
    due: Instant,
    active: bool,
}

impl Room {
    pub fn open(dir: &Path, link: Host, arena: Arena, manifest: sim::Hash) -> Result<Self, String> {
        Ok(Self {
            link,
            store: store::MatchStore::open(dir, arena, manifest)?,
            connected: [false; 2],
            installed: [false; 2],
            due: Instant::now(),
            active: false,
        })
    }
    pub fn invite(&self, i: usize) -> String {
        self.link.invite(i)
    }
    #[cfg(test)]
    pub(super) fn cut(&self) -> sim::Checkpoint {
        self.store.host().sealed()
    }
    #[cfg(test)]
    pub(super) fn latest(&self) -> &sim::Receipt {
        self.store.host().history().1.back().unwrap()
    }
    #[cfg(test)]
    pub(super) fn stats(&self, seat: usize) -> Option<blockloom_net::TransportStats> {
        self.link.stats(seat)
    }
    pub fn tick(&self) -> u64 {
        self.store.host().sealed().state.tick
    }

    fn send(&mut self, i: usize, r: Reply) -> Result<(), String> {
        if self.link.send(i, &encode(&r)?).is_err() {
            self.connected[i] = false;
            self.active = false;
            self.installed[i] = false;
        }
        Ok(())
    }

    fn baseline(&mut self) -> Result<(), String> {
        self.store.fence()?;
        self.installed = [false; 2];
        self.active = false;
        for i in 0..2 {
            if self.connected[i] {
                self.send(i, Reply::Install(self.store.host().baseline(i as u8)))?;
            }
        }
        Ok(())
    }

    fn handle(&mut self, seat: usize, req: Request) -> Result<(), String> {
        let host = self.store.host();
        match req {
            Request::Installed { lease, anchor } if lease == host.lease() && !self.active => {
                if host.sealed().anchor() != anchor {
                    self.link.kick(seat);
                } else {
                    self.installed[seat] = true;
                }
            }
            Request::Refresh(lease) if lease == host.lease() => self.baseline()?,
            Request::Move(cmd) if self.active => match self.store.submit(seat, cmd) {
                sim::Admission::Pending => (),
                sim::Admission::Duplicate(old) => self.send(seat, Reply::Historical(*old))?,
                sim::Admission::Rebase => self.baseline()?,
                refusal => {
                    let reason = match refusal {
                        sim::Admission::Conflict => Rejection::Conflict,
                        sim::Admission::Expired => Rejection::Expired,
                        _ => Rejection::Denied,
                    };
                    self.send(
                        seat,
                        Reply::Rejected {
                            id: cmd.id(),
                            reason,
                        },
                    )?;
                }
            },
            _ => (),
        }
        Ok(())
    }

    pub fn poll(&mut self) -> Result<(), String> {
        let mut changed = false;
        for event in self.link.poll() {
            match event {
                HostEvent::Joined(i) => {
                    self.connected[i] = true;
                    changed = true;
                }
                HostEvent::Left(i) => {
                    self.connected[i] = false;
                    changed = true;
                }
                HostEvent::Data(i, data) if !changed => {
                    if let Ok(request) = decode(&data) {
                        self.handle(i, request)?;
                    } else {
                        self.link.kick(i);
                        self.connected[i] = false;
                        changed = true;
                    }
                }
                _ => (),
            }
        }
        if changed {
            return self.baseline();
        }
        if !self.active && self.installed == [true; 2] && self.connected == [true; 2] {
            self.active = true;
            self.due = Instant::now() + STEP;
            for i in 0..2 {
                self.send(i, Reply::Ready(self.store.host().lease()))?;
            }
        }
        if self.active && Instant::now() >= self.due {
            let row = self.store.seal()?.clone();
            for i in 0..2 {
                self.send(i, Reply::Tick(row.clone()))?;
            }
            self.due += STEP;
            if self.due.elapsed() > STEP * 4 {
                self.due = Instant::now() + STEP;
            }
        }
        Ok(())
    }
}

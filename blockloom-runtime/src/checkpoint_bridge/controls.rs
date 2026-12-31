use super::*;

impl<S: Stage> Game<S> {
    pub(super) fn staged(&self) -> Option<&S> {
        let to = self.session.custody().destination()?;
        if !self.session.ready() {
            return None;
        }
        Some(
            &self.session.branches()[to.branch.number() as usize - 1]
                .head()?
                .state,
        )
    }

    pub(super) fn display(&self) -> &S {
        self.archive
            .and_then(|r| self.session.inspect(r).ok())
            .unwrap_or(&self.session.head().state)
    }

    pub(super) fn point(&self, branch: BranchId) -> Result<Point, String> {
        let head = self
            .session
            .branches()
            .iter()
            .find(|b| b.id == branch)
            .and_then(|b| b.head())
            .ok_or("Unavailable destination: choose a live branch")?;
        Ok(Point {
            branch,
            turn: head.turn,
        })
    }

    pub(super) fn depart(&self, branch: BranchId) -> Result<Change<Action>, String> {
        Ok(Change::Travel(Transfer::Depart {
            from: self.point(self.session.active().id)?,
            to: self.point(branch)?,
        }))
    }

    pub(super) fn allow_input(&self, cmd: &str) -> Result<(), String> {
        if self.archive.is_some() && !matches!(cmd, "archive" | "close" | "import" | "key") {
            return Err("Read-only recording: close the archive to play".into());
        }
        if self.session.custody().bound() && matches!(cmd, "fork" | "switch" | "delete") {
            if cmd != "fork" && !self.session.custody().controlled() {
                return Err("Input suspended: finish transit and acknowledge the landing".into());
            }
            return Err(BOUND.into());
        }
        if S::SCENE
            && !matches!(cmd, "open" | "key" | "point" | "dialogue")
            && !blockloom_core::checkpoint_room::scene::COMMANDS.contains(&cmd)
        {
            return Err("Unavailable command: use a scene key or history control".into());
        }
        Ok(())
    }

    pub(super) fn bound(
        &mut self,
        key: &str,
        input: Binding,
    ) -> Result<Option<Change<Action>>, String> {
        match input {
            Binding::Command(cmd) => self.intent(&cmd),
            Binding::Scene(input) => {
                self.allow_input("dialogue")?;
                scene::choose(self, key, input).map(Some)
            }
            Binding::Decision { fact, yes, no } => {
                self.allow_input("decision")?;
                let note = self
                    .session
                    .observation()
                    .ok_or("No authorized note: import a recording before using this key")?;
                let action = |name: &str| match name {
                    "left" => Ok(Action::Left),
                    "right" => Ok(Action::Right),
                    "cut" => Ok(Action::Break),
                    "advance" => Ok(Action::Advance),
                    _ => Err("Invalid decision: choose a local action"),
                };
                Ok(Some(Change::Decide {
                    note,
                    fact,
                    yes: action(&yes)?,
                    no: action(&no)?,
                }))
            }
        }
    }

    pub(super) fn intent(&mut self, cmd: &str) -> Result<Option<Change<Action>>, String> {
        self.allow_input(cmd)?;
        let other = || {
            self.other(self.session.active().id)
                .ok_or("Only one branch: save and fork first")
        };
        let change = match cmd {
            "archive" => {
                if !self.session.controlled() {
                    return Err("Transit in progress: finish and acknowledge the landing".into());
                }
                let mut records = self.session.recordings();
                let first = records
                    .next()
                    .ok_or("No recordings: enable archive and save a checkpoint")?;
                let mut current = first;
                if let Some(showing) = self.archive {
                    while current != showing {
                        current = records
                            .next()
                            .ok_or("Recording unavailable: close the archive")?;
                    }
                    current = records.next().unwrap_or(first);
                }
                self.archive = Some(current);
                return Ok(None);
            }
            "evidence" => {
                if !self.session.controlled() {
                    return Err("Transit in progress: acknowledge the landing first".into());
                }
                let note = self.session.observation().ok_or("No note: import a permitted recording first")?;
                self.session.inspect(note.source)?;
                self.archive = Some(note.source);
                return Ok(None);
            }
            "previous_point" | "next_point" => {
                let cuts = &self.session.active().checkpoints;
                let i = cuts.iter().position(|c| Some(c.turn) == self.bookmark)
                    .ok_or("No checkpoint: press S to save one first")?;
                let step = if cmd == "previous_point" { cuts.len() - 1 } else { 1 };
                self.bookmark = Some(cuts[(i + step) % cuts.len()].turn);
                return Ok(None);
            }
            "delete" => return Err("Deletion requires confirmation: choose a branch in the window or use delete=NUMBER".into()),
            "close" => {
                self.archive = None;
                return Ok(None);
            }
            "import" => Change::Import(self.archive.ok_or("No source: inspect a recording first")?),
            "left" => Change::Play(Action::Left),
            "right" => Change::Play(Action::Right),
            "cut" => Change::Play(Action::Break),
            "advance" => Change::Play(Action::Advance),
            "save" => Change::Save,
            "fork" => self.fork(format!("Branch {}", self.session.branches().len() + 1))?,
            "switch" => Change::Select(other()?),
            "bind" => Change::Travel(Transfer::Bind),
            "depart" => self.depart(other()?)?,
            "ready" => Change::Travel(Transfer::Ready),
            "activate" => Change::Travel(Transfer::Activate),
            "acknowledge" => Change::Travel(Transfer::Acknowledge),
            "cancel" => Change::Travel(Transfer::Cancel),
            "spend" => Change::Travel(Transfer::Spend),
            _ => return Err("Unknown command: check the checkpoint room controls".into()),
        };
        Ok(Some(change))
    }

    pub(super) fn queue(&mut self, cmd: &str) {
        match self.intent(cmd) {
            Ok(change) => self.command = change,
            Err(error) => self.error = Some(error),
        }
    }
}

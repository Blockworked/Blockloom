//! The editor's side of co-editing. The editor keeps editing its own
//! `Project` as it does today; [`Session::local_edit`] records each
//! committed edit in the shared document, and [`Session::incoming`] turns
//! another editor's updates into a [`Change`] the editor applies like any
//! other (not undoable: it wasn't this person's edit).

use crate::{MergeReport, Replica, Report};
use blockloom_core::change::{self, Change};
use blockloom_core::project::Project;
use loro::{UndoManager, VersionVector};

/// How a local edit joins this person's undo history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Starts a new undo step.
    New,
    /// Joins the step in progress (a run of keystrokes).
    Join,
    /// Not undoable (housekeeping, a load from disk).
    Quiet,
}

/// Commits with this origin stay out of undo.
const QUIET: &str = "quiet";

pub struct Session {
    replica: Replica,
    /// This person's own edits only: undo never reverts a teammate's.
    undo: UndoManager,
    grouping: bool,
    /// The project as last written to or read from the document.
    shadow: Project,
    /// What has been handed to [`Session::outgoing`] already.
    sent: VersionVector,
}

/// Another editor's updates, ready to apply.
#[derive(Debug, Default)]
pub struct Incoming {
    /// Brings the editor's project to the merged one. Empty if nothing changed.
    pub change: Change,
    pub merge: MergeReport,
}

impl Session {
    /// Starts sharing `project`. Others join from [`Session::snapshot`].
    pub fn host(project: &Project, peer: u64) -> Self {
        let replica = Replica::new(project, peer);
        // What the document reads back: the project with repeated ids renamed.
        let mut shadow = project.clone();
        crate::unique_ids(&mut shadow);
        let sent = replica.version();
        let undo = undo_for(&replica);
        Self {
            replica,
            undo,
            grouping: false,
            shadow,
            sent,
        }
    }

    /// Joins a shared project. `local` is this editor's copy of the same
    /// project, if it has one, for what isn't shared (terrain, the open
    /// scene). The change brings `local` to the shared project.
    pub fn join(
        snapshot: &[u8],
        local: &Project,
        peer: u64,
    ) -> Result<(Self, Change, Report), String> {
        let replica = Replica::from_snapshot(snapshot, peer)?;
        let (shadow, report) = replica.project(local);
        let change = change::diff(local, &shadow);
        let sent = replica.version();
        let undo = undo_for(&replica);
        Ok((
            Self {
                replica,
                undo,
                grouping: false,
                shadow,
                sent,
            },
            change,
            report,
        ))
    }

    pub fn snapshot(&self) -> Vec<u8> {
        self.replica.snapshot()
    }

    /// The project as the editor should have it.
    pub fn project(&self) -> &Project {
        &self.shadow
    }

    /// Records the editor's project as this person's next undo step. Call
    /// it after each commit, and before [`Session::incoming`] so nothing
    /// uncommitted is overwritten. Answers whether anything changed.
    pub fn local_edit(&mut self, project: &Project) -> bool {
        self.local_step(project, Step::New)
    }

    /// [`Session::local_edit`], saying how it joins the undo history.
    pub fn local_step(&mut self, project: &Project, step: Step) -> bool {
        let change = change::diff(&self.shadow, project);
        if change.is_empty() {
            return false;
        }
        match step {
            Step::New => {
                self.end_group();
                self.grouping = self.undo.group_start().is_ok();
            }
            Step::Join if self.grouping => {}
            Step::Join => self.grouping = self.undo.group_start().is_ok(),
            Step::Quiet => {
                self.end_group();
                self.replica.doc().set_next_commit_origin(QUIET);
            }
        }
        self.replica.commit_change(project, &change);
        change.apply(&mut self.shadow, true);
        true
    }

    fn end_group(&mut self) {
        if std::mem::take(&mut self.grouping) {
            self.undo.group_end();
        }
    }

    pub fn can_undo(&self) -> bool {
        self.undo.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.undo.can_redo()
    }

    /// Undoes (`back`) or redoes this person's last step, leaving
    /// teammates' edits alone. The change brings the editor's project along.
    pub fn step(&mut self, back: bool) -> Result<Option<Change>, String> {
        self.end_group();
        let did = if back {
            self.undo.undo()
        } else {
            self.undo.redo()
        }
        .map_err(|e| format!("Couldn't {}: {e}", if back { "undo" } else { "redo" }))?;
        if !did {
            return Ok(None);
        }
        let (merged, _) = self.replica.project(&self.shadow);
        let change = change::diff(&self.shadow, &merged);
        self.shadow = merged;
        Ok(Some(change))
    }

    /// This person's edits not yet sent, as one update for the others.
    pub fn outgoing(&mut self) -> Option<Vec<u8>> {
        let now = self.replica.version();
        if now == self.sent {
            return None;
        }
        let bytes = self.replica.updates_since(&self.sent);
        self.sent = now;
        Some(bytes)
    }

    /// Takes in another editor's update.
    pub fn incoming(&mut self, bytes: &[u8]) -> Result<Incoming, String> {
        let merge = self.replica.merge(bytes)?;
        let (merged, report) = self.replica.project(&self.shadow);
        let change = change::diff(&self.shadow, &merged);
        self.shadow = merged;
        // What came in needn't go back out; our own unsent edits still do.
        let me = self.replica.doc().peer_id();
        for (peer, counter) in self.replica.version().iter() {
            if *peer != me {
                self.sent.insert(*peer, *counter);
            }
        }
        Ok(Incoming {
            change,
            merge: MergeReport {
                read: report,
                ..merge
            },
        })
    }
}

fn undo_for(replica: &Replica) -> UndoManager {
    let mut undo = UndoManager::new(replica.doc());
    undo.add_exclude_origin_prefix(QUIET);
    undo.set_max_undo_steps(crate::UNDO_STEPS);
    undo
}

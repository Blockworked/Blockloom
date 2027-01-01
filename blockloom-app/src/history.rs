//! The editor's document tracking: undo over [`Change`]s rather than
//! whole-project copies, and the record of what changed since the last
//! save and the last snapshot the frontend got.
//!
//! Commands keep editing `open.project` directly. [`Tracker::commit`] diffs
//! it against the last committed copy, so every edit becomes one change
//! however it was made.

use blockloom_collab::Step;
use blockloom_collab::lan::CoEdit;
use blockloom_core::change::{self, Change};
use blockloom_core::file_step::FileStep;
use blockloom_core::project::Project;
use blockstitch_core::editor::EditSession;
use std::collections::BTreeSet;

/// A bounded undo/redo stack of changes, coalescing a run of keystrokes in
/// one session into one step.
#[derive(Default)]
pub(crate) struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    session: Option<EditSession>,
    /// An open batch: every recorded change joins one step.
    group: Option<Group>,
}

#[derive(Debug)]
struct Entry {
    change: Change,
    layout: Option<Box<crate::commands::layout::Inverse>>,
    /// Files outside the document that changed with it.
    files: Option<Box<FileStep>>,
}

impl From<Change> for Entry {
    fn from(change: Change) -> Self {
        Self {
            change,
            layout: None,
            files: None,
        }
    }
}

/// A batch of edits that undo as one step.
#[derive(Default, Debug)]
struct Group {
    /// The batch's step is on top of the undo stack.
    recorded: bool,
    /// What a rollback puts back: the redo steps the batch cleared and the
    /// oldest undo step it pushed past the limit.
    redo: Vec<Entry>,
    evicted: Option<Entry>,
}

impl History {
    pub(crate) fn next_change(&self, back: bool) -> Option<&Change> {
        let entry = if back { &self.undo } else { &self.redo }.last()?;
        Some(&entry.change)
    }

    pub(crate) fn link_layout(&mut self, inverse: crate::commands::layout::Inverse) {
        // The layout can advance a pin without changing the room actors.
        if self.undo.is_empty() {
            self.record(Change::default(), None);
        }
        if let Some(entry) = self.undo.last_mut() {
            entry.layout = Some(Box::new(inverse));
        }
    }

    /// Files that changed with the last edit go back and forth with it.
    /// `recorded` says that edit was one of the document's too.
    pub(crate) fn link_files(&mut self, step: FileStep, recorded: bool) {
        if !recorded || self.undo.is_empty() {
            self.record(Change::default(), None);
        }
        if let Some(entry) = self.undo.last_mut() {
            entry.files = Some(Box::new(step));
        }
    }

    pub(crate) fn files_step(&self, back: bool) -> Option<&FileStep> {
        let entry = if back { &self.undo } else { &self.redo }.last()?;
        entry.files.as_deref()
    }

    pub(crate) fn layout_step(
        &self,
        back: bool,
    ) -> Option<(&Change, &crate::commands::layout::Inverse)> {
        let entry = if back { &self.undo } else { &self.redo }.last()?;
        Some((&entry.change, entry.layout.as_deref()?))
    }

    pub(crate) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub(crate) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }
    pub(crate) fn end_session(&mut self) {
        self.session = None;
    }

    /// Records an undoable change; one in the session already in progress
    /// joins the step it started.
    fn record(&mut self, change: Change, session: Option<EditSession>) {
        if let Some(group) = &mut self.group {
            self.session = None;
            if group.recorded {
                let top = self.undo.pop().expect("a recorded batch has a step");
                self.undo.push(top.change.then(change).into());
            } else {
                group.redo = std::mem::take(&mut self.redo);
                if self.undo.len() >= crate::state::UNDO_STACK_LIMIT {
                    group.evicted = Some(self.undo.remove(0));
                }
                self.undo.push(change.into());
                group.recorded = true;
            }
            return;
        }
        let joins = session.is_some() && self.session == session;
        self.redo.clear();
        match self.undo.pop() {
            Some(top) if joins => self.undo.push(top.change.then(change).into()),
            top => {
                self.undo.extend(top);
                if self.undo.len() >= crate::state::UNDO_STACK_LIMIT {
                    self.undo.remove(0);
                }
                self.undo.push(change.into());
            }
        }
        self.session = session;
    }
}

/// Which files a save still owes the disk.
#[derive(Default, Debug)]
pub(crate) struct Unsaved {
    pub(crate) everything: bool,
    pub(crate) index: bool,
    pub(crate) scenes: BTreeSet<String>,
}

impl Unsaved {
    pub(crate) fn is_empty(&self) -> bool {
        !self.everything && !self.index && self.scenes.is_empty()
    }
    fn add(&mut self, change: &Change) {
        self.index |= change.touches_index();
        match change.touched_scenes() {
            Some(scenes) => self.scenes.extend(scenes),
            None => self.everything = true,
        }
    }
}

/// What the frontend hasn't been sent yet, per scene: actor ids, or all.
#[derive(Default, Debug)]
pub(crate) struct Unpublished {
    pub(crate) everything: bool,
    pub(crate) project: bool,
    pub(crate) actors: std::collections::BTreeMap<String, Option<BTreeSet<String>>>,
}

impl Unpublished {
    fn add(&mut self, change: &Change) {
        if change.whole.is_some() {
            self.everything = true;
            return;
        }
        self.project |= change.header.is_some()
            || change.scene_order.is_some()
            || change
                .scenes
                .iter()
                .any(|s| s.settings.is_some() || s.order.is_some());
        for scene in &change.scenes {
            let entry = self
                .actors
                .entry(scene.id.clone())
                .or_insert_with(|| Some(BTreeSet::new()));
            match (change.touched_actors(&scene.id), entry.as_mut()) {
                (Some(ids), Some(set)) => set.extend(ids),
                _ => *entry = None,
            }
        }
    }
}

/// The committed copy and everything that keys off it.
#[derive(Default)]
pub(crate) struct Tracker {
    /// A stopped portal draft expires on every document change, even an undo before autosave.
    pub(crate) portal_revision: Option<String>,
    /// Advances on edits and history movement, including undo to identical bytes.
    pub(crate) generation: u64,
    /// The document as of the last commit. `None` until the first one,
    /// which then counts as changing everything.
    shadow: Option<Project>,
    /// The next commit's change is undoable, in this session.
    mark: Option<Option<EditSession>>,
    pub(crate) history: History,
    pub(crate) unsaved: Unsaved,
    pub(crate) unpublished: Unpublished,
    /// What the world hasn't been sent: `None` means it needs the whole
    /// document.
    runtime: Option<Change>,
    /// Editing with others: commits go to them, and undo is this person's
    /// own steps in the shared document instead of `history`.
    pub(crate) coedit: Option<CoEdit>,
}

impl Tracker {
    /// Takes what the world is owed. `None`: send it everything.
    pub(crate) fn take_runtime(&mut self) -> Option<Change> {
        self.runtime.replace(Change::default())
    }

    /// The world's copy can't be trusted any more (a run, a new world).
    pub(crate) fn runtime_stale(&mut self) {
        self.runtime = None;
    }

    /// The world was just sent the committed copy.
    pub(crate) fn runtime_synced(&mut self) {
        self.runtime = Some(Change::default());
    }

    fn owe_runtime(&mut self, change: &Change) {
        if let Some(owed) = self.runtime.take() {
            self.runtime = Some(owed.then(change.clone()));
        }
    }

    /// Takes `project` as committed without recording anything: what a
    /// fresh open or a load from disk does.
    pub(crate) fn reset(&mut self, project: &Project) {
        self.portal_revision = crate::commands::portals::new_revision();
        self.generation = self.generation.wrapping_add(1);
        self.shadow = Some(project.clone());
        self.mark = None;
        self.history.clear();
        self.unsaved = Unsaved::default();
        self.unpublished = Unpublished {
            everything: true,
            ..Unpublished::default()
        };
        self.runtime = None;
    }

    /// Marks the next commit undoable. Whatever changed before this is
    /// committed first, so it isn't folded into the step.
    pub(crate) fn checkpoint(&mut self, project: &Project, session: Option<EditSession>) {
        self.commit(project);
        self.mark = Some(session);
    }

    pub(crate) fn in_group(&self) -> bool {
        self.history.group.is_some()
    }

    /// Opens a batch: undoable edits from here to [`end_group`](Self::end_group)
    /// undo as one step. Commit what came before first, so it stays apart.
    pub(crate) fn begin_group(&mut self) {
        self.mark = None;
        self.history.session = None;
        self.history.group = Some(Group::default());
    }

    /// Closes the batch, keeping its edits. Answers whether it recorded a
    /// step; `None` when the batch was broken by an undo, redo or reload.
    pub(crate) fn end_group(&mut self) -> Option<bool> {
        self.history.group.take().map(|group| group.recorded)
    }

    /// Closes the batch and takes its step back off `project`, leaving the
    /// history as it was before the batch. Answers whether there was a step
    /// to take back; `None` when the batch was broken and so can't be rolled
    /// back as one.
    pub(crate) fn rollback_group(&mut self, project: &mut Project) -> Option<bool> {
        let group = self.history.group.take()?;
        if !group.recorded {
            return Some(false);
        }
        let entry = self.history.undo.pop()?;
        entry.change.apply(project, false);
        if let Some(oldest) = group.evicted {
            self.history.undo.insert(0, oldest);
        }
        self.history.redo = group.redo;
        self.history.session = None;
        self.mark = None;
        self.follow(project);
        Some(true)
    }

    /// Diffs `project` against the committed copy and files the result.
    /// The last committed copy of the project.
    pub(crate) fn shadow(&self) -> Option<&Project> {
        self.shadow.as_ref()
    }

    pub(crate) fn commit(&mut self, project: &Project) -> Option<Change> {
        let step = self.pending_step();
        let mark = self.mark.take();
        let Some(shadow) = &mut self.shadow else {
            self.shadow = Some(project.clone());
            self.unsaved.everything = true;
            self.unpublished.everything = true;
            return None;
        };
        let change = change::diff(shadow, project);
        if change.is_empty() {
            return None;
        }
        self.portal_revision = crate::commands::portals::new_revision();
        self.generation = self.generation.wrapping_add(1);
        change.apply(shadow, true);
        self.unsaved.add(&change);
        self.unpublished.add(&change);
        self.owe_runtime(&change);
        if let Some(coedit) = &mut self.coedit {
            // A failed send closes the link; the next poll reports it.
            let _ = coedit.local_step(project, step);
            self.history.session = mark.flatten();
        } else if let Some(session) = mark {
            self.history.record(change.clone(), session);
        } else if self.history.session.is_some() {
            // An unrecorded change ends any run of keystrokes.
            self.history.session = None;
        }
        Some(change)
    }

    /// Undoes (`back`) or redoes one step on `project`. Answers whether
    /// there was one.
    pub(crate) fn step(&mut self, project: &mut Project, back: bool) -> bool {
        self.commit(project);
        if let Some(coedit) = &mut self.coedit {
            let Ok(Some(change)) = coedit.step(back) else {
                return false;
            };
            change.apply(project, true);
            self.mark = None;
            self.follow(project);
            return true;
        }
        let (from, to) = if back {
            (&mut self.history.undo, &mut self.history.redo)
        } else {
            (&mut self.history.redo, &mut self.history.undo)
        };
        let Some(entry) = from.pop() else {
            return false;
        };
        entry.change.apply(project, !back);
        to.push(entry);
        self.history.session = None;
        // A step mid-batch would fold later edits into an older step.
        self.history.group = None;
        self.mark = None;
        self.follow(project);
        true
    }

    /// Files, the frontend and the world catch up with a `project` that
    /// history already moved.
    fn follow(&mut self, project: &Project) {
        self.portal_revision = crate::commands::portals::new_revision();
        self.generation = self.generation.wrapping_add(1);
        let shadow_change = self
            .shadow
            .as_ref()
            .map(|shadow| change::diff(shadow, project));
        if let (Some(shadow), Some(applied)) = (&mut self.shadow, shadow_change) {
            applied.apply(shadow, true);
            self.unsaved.add(&applied);
            self.unpublished.add(&applied);
            self.owe_runtime(&applied);
        }
    }

    /// How the next commit joins this person's undo history.
    fn pending_step(&self) -> Step {
        match &self.mark {
            None => Step::Quiet,
            Some(session) if session.is_some() && self.history.session == *session => Step::Join,
            Some(_) => Step::New,
        }
    }

    /// Applies a teammate's change: theirs, so never undoable here.
    pub(crate) fn remote(&mut self, project: &mut Project, change: &Change) {
        self.commit(project);
        change.apply(project, true);
        self.follow(project);
    }

    pub(crate) fn can_step(&self, back: bool) -> bool {
        match &self.coedit {
            Some(coedit) => coedit.can_step(back),
            None if back => self.history.can_undo(),
            None => self.history.can_redo(),
        }
    }

    /// Takes what the frontend is owed, leaving nothing owed.
    pub(crate) fn take_unpublished(&mut self) -> Unpublished {
        std::mem::take(&mut self.unpublished)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::project::Actor;
    use blockloom_core::scene::{Mode, Visual};

    fn project() -> Project {
        let mut p = Project::starter("History", Mode::TwoD);
        p.add_actor(Actor::new(
            "A",
            Visual::Circle {
                color: "#fff".into(),
                radius: 4.0,
            },
        ));
        p
    }

    #[test]
    fn undo_and_redo_walk_the_changes() {
        let mut p = project();
        let mut t = Tracker::default();
        t.reset(&p);
        let start = p.clone();
        t.checkpoint(&p, None);
        p.actors[0].name = "B".into();
        t.commit(&p);
        let renamed = p.clone();
        assert!(t.history.can_undo());
        assert!(t.step(&mut p, true));
        assert_eq!(p, start);
        assert!(t.step(&mut p, false));
        assert_eq!(p, renamed);
        assert!(!t.step(&mut p, false));
    }

    #[test]
    fn a_session_coalesces_and_unmarked_changes_stay_out_of_history() {
        let mut p = project();
        let mut t = Tracker::default();
        t.reset(&p);
        let start = p.clone();
        let session = Some(EditSession::Comment {
            comment_id: "c".into(),
        });
        for name in ["x", "xy", "xyz"] {
            t.checkpoint(&p, session.clone());
            p.actors[0].name = name.into();
            t.commit(&p);
        }
        assert_eq!(t.history.undo.len(), 1);
        t.step(&mut p, true);
        assert_eq!(p, start);
        // Not marked: committed, saved and published, but not undoable.
        p.name = "Elsewhere".into();
        t.commit(&p);
        assert!(t.unsaved.index);
        assert_eq!(t.history.undo.len(), 0);
    }

    /// Three marked edits, as three commands in a batch would make them.
    fn three_edits(t: &mut Tracker, p: &mut Project) {
        for name in ["B", "C", "D"] {
            t.checkpoint(p, None);
            p.actors[0].name = name.into();
            t.commit(p);
        }
    }

    #[test]
    fn a_batch_undoes_and_redoes_as_one_step() {
        let mut p = project();
        let mut t = Tracker::default();
        t.reset(&p);
        t.checkpoint(&p, None);
        p.name = "Before".into();
        t.commit(&p);
        let before = p.clone();
        t.begin_group();
        three_edits(&mut t, &mut p);
        let after = p.clone();
        assert_eq!(t.end_group(), Some(true));
        assert_eq!(
            t.history.undo.len(),
            2,
            "the earlier edit stays its own step"
        );
        assert!(t.step(&mut p, true));
        assert_eq!(p, before);
        assert!(t.step(&mut p, false));
        assert_eq!(p, after);
        // Edits after the batch are separate steps again.
        t.checkpoint(&p, None);
        p.actors[0].name = "E".into();
        t.commit(&p);
        assert_eq!(t.history.undo.len(), 3);
    }

    #[test]
    fn a_rolled_back_batch_leaves_no_trace() {
        let mut p = project();
        let mut t = Tracker::default();
        t.reset(&p);
        t.checkpoint(&p, None);
        p.name = "Before".into();
        t.commit(&p);
        t.checkpoint(&p, None);
        p.name = "Undone".into();
        t.commit(&p);
        t.step(&mut p, true);
        let before = p.clone();
        t.begin_group();
        three_edits(&mut t, &mut p);
        t.commit(&p);
        assert!(!t.history.can_redo(), "a batch clears redo while it runs");
        assert_eq!(t.rollback_group(&mut p), Some(true));
        assert_eq!(p, before);
        assert_eq!(t.shadow(), Some(&before), "the committed copy follows");
        assert_eq!(t.history.undo.len(), 1);
        assert!(
            t.step(&mut p, false),
            "the redo the batch cleared comes back"
        );
        assert_eq!(p.name, "Undone");
        // An empty batch has nothing to take back.
        let before = p.clone();
        t.begin_group();
        assert_eq!(t.rollback_group(&mut p), Some(false));
        assert_eq!(p, before);
    }

    #[test]
    fn an_undo_mid_batch_breaks_it_instead_of_merging_steps() {
        let mut p = project();
        let mut t = Tracker::default();
        t.reset(&p);
        t.checkpoint(&p, None);
        p.name = "Before".into();
        t.commit(&p);
        t.begin_group();
        three_edits(&mut t, &mut p);
        assert!(t.step(&mut p, true));
        t.checkpoint(&p, None);
        p.actors[0].name = "Z".into();
        t.commit(&p);
        assert_eq!(t.end_group(), None);
        assert_eq!(t.rollback_group(&mut p), None);
        assert_eq!(t.history.undo.len(), 2, "Z is a step of its own");
    }
}

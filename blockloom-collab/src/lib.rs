//! Prototype co-editing (Research study 088, option 3): a Blockloom project
//! as a Loro document. Each editor records its edits with
//! [`Replica::commit`], swaps updates with another replica, and reads the
//! merged project back with [`Replica::project`].

mod graph;
mod keyed;
#[cfg(feature = "lan")]
pub mod lan;
mod replica;
mod session;

pub use replica::{Conflict, MergeReport, Replica};
pub use session::{Incoming, Session, Step};

/// Undo steps each editor keeps, as the editor does on its own.
pub const UNDO_STEPS: usize = 50;

/// What reading the merged document found that a person should hear about.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Report {
    /// Blocks placed inside something that was deleted at the same time.
    pub orphaned: Vec<String>,
    /// Block ids that appeared twice; the first was kept.
    pub duplicates: Vec<String>,
    /// Variables, lists or dicts both sides added under one name, read as one.
    pub merged_names: Vec<String>,
    /// Records that didn't parse back.
    pub invalid: Vec<String>,
}

impl Report {
    pub fn is_clean(&self) -> bool {
        self.orphaned.is_empty() && self.duplicates.is_empty() && self.invalid.is_empty()
    }
}

/// Whether any actor repeats a strand or block id.
pub fn has_repeated_ids(project: &blockloom_core::project::Project) -> bool {
    project.scenes.iter().flat_map(|s| &s.actors).any(|actor| {
        let mut strands = std::collections::HashSet::new();
        let mut blocks = std::collections::HashSet::new();
        let mut repeat = false;
        for strand in &actor.graph.strands {
            repeat |= !strands.insert(strand.id.as_str());
        }
        actor
            .graph
            .walk_instructions(&mut |i| repeat |= !blocks.insert(i.id.clone()));
        repeat
    })
}

/// Gives repeated strand or block ids within one actor a new id
/// (`<id>~<n>`), since the document finds blocks by id. The same project
/// always gets the same new ids. Returns how many were renamed.
pub fn unique_ids(project: &mut blockloom_core::project::Project) -> usize {
    let mut renamed = 0;
    for scene in &mut project.scenes {
        for actor in &mut scene.actors {
            let mut seen = std::collections::HashSet::new();
            let mut fresh = |id: &mut String, seen: &mut std::collections::HashSet<String>| {
                if seen.insert(id.clone()) {
                    return;
                }
                let mut n = 2;
                while seen.contains(&format!("{id}~{n}")) {
                    n += 1;
                }
                *id = format!("{id}~{n}");
                seen.insert(id.clone());
                renamed += 1;
            };
            let mut strand_ids = std::collections::HashSet::new();
            for strand in &mut actor.graph.strands {
                let strand = std::sync::Arc::make_mut(strand);
                fresh(&mut strand.id, &mut strand_ids);
                for top in &mut strand.instructions {
                    top.walk_mut(&mut |ins| fresh(&mut ins.id, &mut seen));
                }
            }
        }
    }
    renamed
}

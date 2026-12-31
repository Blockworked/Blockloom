//! Which [`Wardrobe`] a project has. The runtime opens it when a living world
//! begins and the editor when it checks a family, so both say the same.
//!
//! No kit can be read here yet. Whoever adds that answers [`open`] with a
//! wardrobe that reads the editions in the project's own files.

use super::body::{Occasion, Wardrobe};
use crate::scene::Visual;
use std::path::Path;
use std::sync::Arc;

/// The wardrobe of the project in this folder. It may keep what it has read,
/// by the edition and what was asked for, never by who asked. There is no
/// folder for a project that was never saved.
pub fn open(_project: Option<&Path>) -> Arc<dyn Wardrobe + Send + Sync> {
    Arc::new(Bare)
}

/// Has nothing to wear, and says so.
pub struct Bare;

impl Wardrobe for Bare {
    fn wear(&self, on: &Occasion) -> Result<Visual, String> {
        Err(format!(
            "This Blockloom can't read creature kits, so {} is plain: use a version that can",
            on.slot
        ))
    }
}

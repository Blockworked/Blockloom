//! Which [`Wardrobe`] a project has. The runtime opens it when a living world
//! begins and the editor when it checks a family, so both say the same.
//!
//! Looks come from the project's own files, through study 530's
//! [`appearance`](crate::creature_kit::appearance). Only the edition a recipe
//! names is ever read, and never a newer one.

use super::body::{Occasion, Wardrobe};
use crate::creature_kit::appearance::{Closet, Fit, KitRef};
use crate::scene::Visual;
use std::path::Path;
use std::sync::Arc;

/// The wardrobe of the project in this folder. This reads nothing yet: an edition
/// is read when somebody first asks for it, and then kept for all who open the same
/// folder until its files change. A folder is empty in a web page and on Android,
/// and there is none for a project that was never saved.
pub fn open(project: Option<&Path>) -> Arc<dyn Wardrobe + Send + Sync> {
    match project {
        Some(dir) => Arc::new(Worn(Closet::new(dir))),
        None => Arc::new(Unsaved),
    }
}

struct Worn(Closet);

impl Wardrobe for Worn {
    /// Who asks stays out of it, so a birth on trial is dressed for good.
    fn wear(&self, on: &Occasion) -> Result<Visual, String> {
        let kit = KitRef::read(&on.kit.family, &on.kit.profile, &on.kit.digest)?;
        let role = serde_json::to_value(on.role).map_err(|e| e.to_string())?;
        self.0.fit(
            &kit,
            &Fit {
                slot: on.slot,
                function: on.function.parse()?,
                role: role.as_str().unwrap_or_default(),
                reflected: on.reflected,
                size_mm: on.size,
            },
        )
    }
}

struct Unsaved;

impl Wardrobe for Unsaved {
    fn wear(&self, _: &Occasion) -> Result<Visual, String> {
        Err("This project has no folder to keep looks in: save it first".into())
    }
}

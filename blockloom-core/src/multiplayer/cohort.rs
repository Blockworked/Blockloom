//! Public 60 Hz integer matches. There are no world queries, scripts or external effects.
use crate::project::Project;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

mod arena;
mod history;
mod replica;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod store;
pub use arena::{Arena, Cell, Effect, Input, State};
pub use history::*;
pub use replica::*;

pub const WINDOW: usize = 120;
pub type Hash = [u8; 32];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Profile {
    Confirmed,
    Rollback,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub profile: Profile,
    pub arena: Arena,
}

impl Rules {
    pub fn validate_project(&self, project: &Project) -> Result<(), String> {
        self.arena.validate()?;
        let [scene] = project.scenes.as_slice() else {
            return Err("The arena needs one scene: use a new empty 2D project".into());
        };
        if scene.world.mode.is_3d() || !scene.actors.is_empty() || scene.world.fixed_rate != 60.0 {
            return Err("Unsupported arena scene: use an empty 2D scene at 60 Hz".into());
        }
        if !project.systems.is_empty()
            || !project.plugin_resources.is_empty()
            || project.simulation.is_some()
            || !project.living.is_default()
            || project.workbench.is_enabled()
            || !project.globals.is_empty()
            || !project.global_lists.is_empty()
            || !project.global_dicts.is_empty()
        {
            return Err("Unsupported arena dependencies: remove game systems, shared stores, plugins, Workbench and other simulations".into());
        }
        Ok(())
    }

    /// Exact same executable only. The version covers tick phases, RNG and the effect vocabulary.
    pub fn manifest(
        &self,
        project: &Project,
        executable: Hash,
        content: &str,
    ) -> Result<Hash, String> {
        project.multiplayer.validate()?;
        self.validate_project(project)?;
        if project.multiplayer.cohort.as_ref() != Some(self) {
            return Err("Match rules differ: reopen the saved arena".into());
        }
        let mut bytes = vec![match self.profile {
            Profile::Confirmed => 1,
            Profile::Rollback => 2,
        }];
        bytes.extend([self.arena.target, self.arena.cooperative as u8]);
        bytes.extend(self.arena.seed.to_le_bytes());
        bytes.extend(self.arena.gate_period.to_le_bytes());
        bytes.extend([self.arena.rows.len() as u8, self.arena.rows[0].len() as u8]);
        for row in &self.arena.rows {
            bytes.extend(row.as_bytes());
        }
        // Preserve the original manifest and canonical state for instant pads.
        if self.arena.sluice_ticks != 0 {
            bytes.extend(b"pump-pair-v1");
            bytes.push(self.arena.sluice_ticks);
        }
        Ok(hash(
            b"linux-x64/arena1/60hz/2-seats/120/sha256-draw1",
            &[
                project.id.as_bytes(),
                project.scenes[0].id.as_bytes(),
                &bytes,
                &executable,
                content.as_bytes(),
            ],
        ))
    }
}

fn hash(tag: &[u8], parts: &[&[u8]]) -> Hash {
    let mut h = Sha256::new();
    h.update(b"blockloom/cohort/v1\0");
    for part in std::iter::once(tag).chain(parts.iter().copied()) {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part);
    }
    h.finalize().into()
}

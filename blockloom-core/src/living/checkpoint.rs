//! One save envelope for a settled field and the plugin that owns its geometry.
use super::state::PAIRED_FORMAT;
use super::world::{Saved, World, digest_of};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MAX_PARTICIPANT_BYTES: usize = 16 * 1024 * 1024;

/// A proposed change of carried mass. The old field stays authoritative until readback.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CargoChange {
    pub owner: String,
    pub tick: u64,
    pub site_mask: u32,
    pub before: u32,
    pub after: u32,
    pub capacity: u32,
    pub grams_per_unit: u32,
}

pub(super) struct PendingCargo {
    pub change: CargoChange,
    pub trial: crate::matter::Field,
}

/// The session tick is evidence about this cut. Never reuse it as a live pose.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Participant {
    pub plugin: String,
    pub owner: [u8; 32],
    pub fixed_tick: u64,
    pub remainder: u64,
    pub payload: String,
    checksum: [u8; 32],
}

impl Participant {
    /// Pin the project, branch, slot, participant build, resources and fixed rate.
    pub fn owner(key: &impl Serialize) -> Result<[u8; 32], String> {
        let bytes = serde_json::to_vec(key).map_err(|e| e.to_string())?;
        Ok(Sha256::digest(bytes).into())
    }

    fn checksum(&self, save: &Saved) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(digest_of(&save.state));
        hash.update(self.owner);
        hash.update(self.fixed_tick.to_le_bytes());
        hash.update(self.remainder.to_le_bytes());
        hash.update(self.payload.as_bytes());
        hash.finalize().into()
    }
}

impl Saved {
    pub(super) fn check_participant(&self) -> Result<(), String> {
        let plugin = self
            .spec
            .materials
            .as_ref()
            .map(|m| m.checkpoint_plugin.as_str())
            .unwrap_or_default();
        if plugin.is_empty() && self.participant.is_none() && self.state.format != PAIRED_FORMAT {
            return Ok(());
        }
        if !plugin.is_empty()
            && self.state.format == PAIRED_FORMAT
            && self.state.clock == self.state.tick
            && let Some(p) = &self.participant
            && p.plugin == plugin
            && p.fixed_tick != 0
            && !p.payload.is_empty()
            && p.payload.len() <= MAX_PARTICIPANT_BYTES
            && p.checksum(self) == p.checksum
        {
            return Ok(());
        }
        Err("Missing or mismatched material checkpoint: restore both owners from the same settled save".into())
    }
}

impl World {
    /// The caller must have read back the participant in the same fixed step.
    pub fn save_with_plugin(
        &mut self,
        plugin: &str,
        owner: [u8; 32],
        fixed_tick: u64,
        remainder: u64,
        payload: String,
    ) -> Result<Saved, String> {
        if !self.settled() || self.restored.is_some() || self.state().format != PAIRED_FORMAT {
            return Err("Field or participant unavailable: wait for both owners to settle".into());
        }
        if payload.len() > MAX_PARTICIPANT_BYTES {
            return Err(
                "Plugin checkpoint exceeds 16 MiB: reduce the size of the saved world".into(),
            );
        }
        let mut save = self.save();
        let mut p = Box::new(Participant {
            plugin: plugin.into(),
            owner,
            fixed_tick,
            remainder,
            payload,
            checksum: [0; 32],
        });
        p.checksum = p.checksum(&save);
        save.participant = Some(p);
        save.check_participant()?;
        Ok(save)
    }

    /// Take once on opening, before the first live step.
    pub fn take_participant(&mut self) -> Option<Box<Participant>> {
        self.restored.take()
    }
}

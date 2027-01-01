//! The authored room and its permissions. A project never carries a player history.

mod rules;
pub mod scene;
pub use rules::*;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scenario {
    #[default]
    Bridge,
    Supply,
    Scene,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub scenario: Scenario,
    pub archive: bool,
    pub import: bool,
    pub travel: bool,
    pub export_archive: bool,
}

/// Bind the preview to the saved input table and the exact editor lease.
pub fn preview_receipt(
    prepared: &crate::project::Project,
    pid: u32,
    session: &str,
    revision: u64,
) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    validate(prepared)?;
    if !prepared.systems.is_empty() || session.is_empty() || pid == 0 || revision == 0 {
        return Err("Incomplete room preview: save and reopen in the owning editor".into());
    }
    let recipe =
        serde_json::to_vec(&(pid, session, revision, prepared)).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", Sha256::digest(recipe)))
}

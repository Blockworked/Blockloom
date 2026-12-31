//! The authored room and its permissions. A project never carries a player history.

mod rules;
pub use rules::*;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scenario {
    #[default]
    Bridge,
    Supply,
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

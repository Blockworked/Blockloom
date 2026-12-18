//! A plugin pilot seat bound to a host-owned player.

use serde::{Deserialize, Serialize};

/// What a plugin asks the world to do with a seated player.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PilotAction {
    /// Seat `actor` on the named member seat and disable its controller.
    #[default]
    Mount,
    /// Stand `actor` up at the seat's exit, refusing a blocked path.
    Dismount,
    /// The seat or member was lost: try a safe exit, without clipping.
    Eject,
}

/// One pilot-seat lifecycle effect from a plugin member.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PilotEffect {
    pub action: PilotAction,
    /// The plugin member carrying the seat.
    pub body: String,
    /// The member incarnation the lease was issued against.
    #[serde(default)]
    pub incarnation: u64,
    #[serde(default)]
    pub seat: String,
    #[serde(default)]
    pub actor: String,
    #[serde(default)]
    pub lease: u64,
    /// Seated actor transform anchor in the body frame, metres from origin.
    #[serde(default)]
    pub anchor: [f32; 3],
    /// Exit offset from the anchor in the body frame, metres.
    #[serde(default)]
    pub exit: [f32; 3],
}

impl PilotEffect {
    pub fn check(&self) -> Result<(), String> {
        if self.body.is_empty() || self.body.len() > 128 {
            return Err("a pilot body needs a name of 1 to 128 characters".to_string());
        }
        if self.actor.is_empty() || self.actor.len() > 128 {
            return Err("a pilot effect needs an actor".to_string());
        }
        if self.seat.is_empty() || self.seat.len() > 64 {
            return Err("a pilot effect needs a seat name".to_string());
        }
        if self.action != PilotAction::Eject && (self.incarnation == 0 || self.lease == 0) {
            return Err("a pilot mount or dismount needs an incarnation and lease".to_string());
        }
        if self
            .anchor
            .iter()
            .chain(&self.exit)
            .any(|value| !value.is_finite())
        {
            return Err("a pilot seat anchor and exit must be finite".to_string());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pilot_effects_check_identity_and_numbers() {
        let mut effect = PilotEffect {
            action: PilotAction::Mount,
            body: "assembly/1".into(),
            incarnation: 1,
            seat: "driver".into(),
            actor: "a1".into(),
            lease: 1,
            anchor: [0.0, 1.0, 0.0],
            exit: [1.5, 0.0, 0.0],
        };
        assert_eq!(effect.check(), Ok(()));
        effect.lease = 0;
        assert!(effect.check().unwrap_err().contains("lease"));
        effect.lease = 1;
        effect.anchor[0] = f32::NAN;
        assert!(effect.check().unwrap_err().contains("finite"));
    }
}

//! Where a screen is drawn: flat on the window, or on a panel in a 3D world
//! that stands somewhere, rides an actor or follows a headset player.

use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};

/// What a screen's panel hangs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum UiPlace {
    /// Flat over the game. On a headset, a panel that keeps itself in view.
    #[default]
    Window,
    /// A spot in the world.
    World,
    /// An actor, moving and turning with it.
    Actor,
    /// The headset player's head. Flat on the window without a headset.
    Head,
    /// The headset player's left controller. Flat without a headset.
    LeftHand,
    /// The headset player's right controller. Flat without a headset.
    RightHand,
}

impl UiPlace {
    /// Blocks' words for the places, in the order the block lists them.
    pub const NAMES: [(&'static str, UiPlace); 6] = [
        ("window", UiPlace::Window),
        ("world", UiPlace::World),
        ("actor", UiPlace::Actor),
        ("head", UiPlace::Head),
        ("left hand", UiPlace::LeftHand),
        ("right hand", UiPlace::RightHand),
    ];

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        Self::NAMES
            .into_iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(text))
            .map(|(_, place)| place)
    }

    /// Whether only a headset player has it.
    pub fn worn(self) -> bool {
        matches!(self, UiPlace::Head | UiPlace::LeftHand | UiPlace::RightHand)
    }
}

/// A screen's place in the world. Its front faces +Z, towards somebody who
/// looks along -Z. 3D scenes only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct UiSpace {
    /// What the screen is on.
    pub on: UiPlace,
    /// The actor it rides.
    #[schema(actor, show_if = "on=Actor")]
    pub actor: String,
    /// Where its middle is, from what it is on.
    #[schema(unit = "m", hide_if = "on=Window")]
    pub position: [f32; 3],
    /// How it is turned, from what it is on.
    #[schema(unit = "deg", hide_if = "on=Window")]
    pub rotation: [f32; 3],
    /// How wide it is. Its height follows its resolution.
    #[schema(unit = "m", min = 0.01, max = 100, hide_if = "on=Window")]
    pub width: f32,
    /// The pixels its widgets are laid out in.
    #[schema(unit = "px", hide_if = "on=Window")]
    pub resolution: [u32; 2],
    /// How far round it bends towards whoever looks at it, like a curved
    /// monitor. Its width is along the curve; 0 is flat.
    #[schema(unit = "deg", min = 0, max = 180, step = 5, hide_if = "on=Window")]
    pub curve: f32,
    /// Catches up with the head after it turns away, instead of sticking to
    /// it, which is easier to wear.
    #[schema(show_if = "on=Head")]
    pub follow: bool,
    /// Turns to whoever looks at it.
    #[schema(hide_if = "on=Window")]
    pub face_player: bool,
    /// Shows through walls and anything else in front of it.
    #[schema(hide_if = "on=Window")]
    pub on_top: bool,
    /// Takes clicks, from the mouse or a pointing controller.
    #[schema(hide_if = "on=Window")]
    pub clickable: bool,
}

impl Default for UiSpace {
    fn default() -> Self {
        Self {
            on: UiPlace::Window,
            actor: String::new(),
            position: [0.0; 3],
            rotation: [0.0; 3],
            width: 1.0,
            resolution: [960, 720],
            curve: 0.0,
            follow: true,
            face_player: false,
            on_top: false,
            clickable: true,
        }
    }
}

/// The most pixels a panel has on a side.
const MAX_SIDE: u32 = 4096;

impl UiSpace {
    pub fn is_window(&self) -> bool {
        self.on == UiPlace::Window
    }

    /// Its resolution, within what a GPU can draw.
    pub fn pixels(&self) -> [u32; 2] {
        self.resolution.map(|side| side.clamp(16, MAX_SIDE))
    }

    /// How far round it bends, in radians. None for a flat one.
    pub fn bend(&self) -> Option<f32> {
        (self.curve.is_finite() && self.curve >= 1.0).then(|| self.curve.min(180.0).to_radians())
    }

    /// Its width and height in metres.
    pub fn size(&self) -> [f32; 2] {
        let [w, h] = self.pixels();
        let width = if self.width.is_finite() {
            self.width.clamp(0.01, 100.0)
        } else {
            1.0
        };
        [width, width * h as f32 / w as f32]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_keeps_its_resolutions_shape() {
        let space = UiSpace {
            width: 2.0,
            resolution: [1000, 500],
            ..UiSpace::default()
        };
        assert_eq!(space.size(), [2.0, 1.0]);
    }

    #[test]
    fn a_broken_size_is_still_drawable() {
        let space = UiSpace {
            width: f32::NAN,
            resolution: [0, 1_000_000],
            ..UiSpace::default()
        };
        assert_eq!(space.pixels(), [16, MAX_SIDE]);
        assert!(space.size().iter().all(|side| side.is_finite()));
        let bent = |curve| {
            UiSpace {
                curve,
                ..space.clone()
            }
            .bend()
        };
        assert_eq!(bent(f32::NAN), None);
        assert_eq!(bent(900.0), Some(std::f32::consts::PI));
    }

    #[test]
    fn blocks_name_every_place() {
        for (name, place) in UiPlace::NAMES {
            assert_eq!(UiPlace::parse(&name.to_uppercase()), Some(place));
        }
        assert_eq!(UiPlace::parse("knee"), None);
    }
}

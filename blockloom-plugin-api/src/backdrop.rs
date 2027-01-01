//! A picture a plugin computes and the world shows behind everything.

use serde::{Deserialize, Serialize};

pub const MAX_SIDE: u32 = 4096;

/// Shows one of the plugin's GPU buffers where the sky would be.
///
/// The buffer holds a word per pixel, rows from the top: nine bits each of
/// red, green and blue from the lowest up, then a shared exponent in the top
/// five, so a color is its nine bits times `2^(exponent - 24)`. The picture
/// belongs to the view it was made for, so a camera that turned since still
/// sees it in place.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Backdrop {
    pub buffer: String,
    pub width: u32,
    pub height: u32,
    pub forward: [f32; 3],
    pub up: [f32; 3],
    /// Degrees from the bottom of the picture to the top.
    pub fov_y: f32,
    /// How bright a pixel of one is, in nits.
    #[serde(default = "nits")]
    pub intensity: f32,
}

fn nits() -> f32 {
    1000.0
}

impl Backdrop {
    pub fn words(&self) -> u32 {
        self.width * self.height
    }

    /// The picture's right, up and forward, each of length one.
    pub fn basis(&self) -> Option<[[f32; 3]; 3]> {
        let forward = unit(self.forward)?;
        let right = unit(cross(forward, self.up))?;
        Some([right, cross(right, forward), forward])
    }

    pub fn check(&self) -> Result<(), String> {
        if self.buffer.is_empty() || self.buffer.len() > 128 {
            return Err("a backdrop needs the name of one of the plugin's buffers".into());
        }
        let side = 1..=MAX_SIDE;
        if !side.contains(&self.width) || !side.contains(&self.height) {
            return Err(format!("a backdrop is 1 to {MAX_SIDE} pixels a side"));
        }
        if self.basis().is_none() {
            return Err("a backdrop needs a forward and an up that are not along one line".into());
        }
        if !(1.0..=170.0).contains(&self.fov_y) {
            return Err("a backdrop's fov_y is 1 to 170 degrees".into());
        }
        if !self.intensity.is_finite() || self.intensity < 0.0 {
            return Err("a backdrop's intensity is a number from 0 up".into());
        }
        Ok(())
    }
}

/// Puts an actor somewhere, or shows or hides it, as a script would.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActorChange {
    pub actor: String,
    #[serde(default)]
    pub position: Option<[f32; 3]>,
    #[serde(default)]
    pub visible: Option<bool>,
}

impl ActorChange {
    pub fn check(&self) -> Result<(), String> {
        if self.actor.is_empty() || self.actor.len() > 128 {
            return Err("an actor change needs an actor".into());
        }
        if self.position.iter().flatten().any(|v| !v.is_finite()) {
            return Err(format!("{}: a position is three plain numbers", self.actor));
        }
        Ok(())
    }
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f32; 3]) -> Option<[f32; 3]> {
    let length = a.iter().map(|v| v * v).sum::<f32>().sqrt();
    (length.is_finite() && length > 1e-6).then(|| a.map(|v| v / length))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backdrop() -> Backdrop {
        serde_json::from_value(serde_json::json!({
            "buffer": "view", "width": 4, "height": 2,
            "forward": [0, 0, -2], "up": [0, 1, 0], "fov_y": 60,
        }))
        .unwrap()
    }

    #[test]
    fn a_backdrop_has_a_right_handed_view_and_names_what_is_wrong() {
        let good = backdrop();
        good.check().unwrap();
        assert_eq!(good.words(), 8);
        assert_eq!(good.intensity, 1000.0);
        assert_eq!(
            good.basis().unwrap(),
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]]
        );
        for (bad, word) in [
            (
                Backdrop {
                    buffer: String::new(),
                    ..good.clone()
                },
                "buffers",
            ),
            (
                Backdrop {
                    width: 0,
                    ..good.clone()
                },
                "pixels",
            ),
            (
                Backdrop {
                    up: [0.0, 0.0, 1.0],
                    ..good.clone()
                },
                "line",
            ),
            (
                Backdrop {
                    fov_y: 0.0,
                    ..good.clone()
                },
                "fov_y",
            ),
            (
                Backdrop {
                    intensity: f32::NAN,
                    ..good.clone()
                },
                "intensity",
            ),
        ] {
            let why = bad.check().unwrap_err();
            assert!(why.contains(word), "{why}");
        }
    }
}

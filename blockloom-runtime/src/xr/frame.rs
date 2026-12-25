//! One frame of a browser's headset, as the page writes it down: `xr.js` beside
//! `blockloom_core::web_build` fills the same numbers in the same order.

use super::hands::Held;
use crate::xr::Hand;
use bevy::prelude::*;
use bevy_mod_xr::camera::Fov;

/// How `xr.js` lays a frame out.
const EYE: usize = 11;
const HAND: usize = 23;
const START: usize = 6;
pub const LENGTH: usize = START + 2 * EYE + 2 * HAND;

/// This frame, as the page handed it over.
#[derive(Resource)]
pub struct Frame(pub [f32; LENGTH]);

impl Default for Frame {
    fn default() -> Self {
        Self([0.0; LENGTH])
    }
}

impl Frame {
    /// Whether the headset is showing the game.
    pub fn on(&self) -> bool {
        self.0[0] > 0.0
    }

    /// Whether it knows where the player is looking from this frame.
    pub fn seen(&self) -> bool {
        self.0[0] > 1.0
    }

    pub fn size(&self) -> UVec2 {
        UVec2::new(self.0[1] as u32, self.0[2] as u32)
    }

    pub fn floor(&self) -> Option<f32> {
        (self.0[3] > 0.0).then_some(self.0[4])
    }

    /// How long each picture is up, where the browser says.
    pub fn picture_ms(&self) -> Option<f32> {
        (self.0[5] > 0.0).then(|| 1000.0 / self.0[5])
    }

    fn pose(&self, at: usize) -> Transform {
        let turn = Vec4::from_slice(&self.0[at + 3..at + 7]).try_normalize();
        Transform::from_translation(Vec3::from_slice(&self.0[at..at + 3]))
            .with_rotation(turn.map_or(Quat::IDENTITY, Quat::from_vec4))
    }

    pub fn eye(&self, index: usize) -> (Transform, Fov) {
        let at = START + index * EYE;
        let [left, right, down, up] = [0, 1, 2, 3].map(|edge| self.0[at + 7 + edge].atan());
        (
            self.pose(at),
            Fov {
                angle_left: left,
                angle_right: right,
                angle_down: down,
                angle_up: up,
            },
        )
    }

    fn slot(hand: Hand) -> usize {
        START + 2 * EYE + if hand == Hand::Right { HAND } else { 0 }
    }

    /// Where a hand is held and where it points, while the headset sees it.
    pub fn hand(&self, hand: Hand) -> Option<(Transform, Transform)> {
        let at = Self::slot(hand);
        (self.0[at] > 0.0).then(|| (self.pose(at + 1), self.pose(at + 8)))
    }

    pub fn held(&self, hand: Hand) -> Held {
        let at = Self::slot(hand) + 15;
        let on = |i: usize| self.0[at + i] > 0.5;
        Held {
            on: on(0),
            stick: Vec2::new(self.0[at + 1], self.0[at + 2]),
            stick_click: on(3),
            trigger: self.0[at + 4],
            squeeze: self.0[at + 5],
            lower: on(6),
            upper: on(7),
            // The browser keeps the menu button for itself.
            menu: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_reads_as_the_page_wrote_it() {
        let mut frame = Frame::default();
        assert!(!frame.on() && !frame.seen() && frame.floor().is_none());
        assert!(frame.hand(Hand::Left).is_none());
        for (at, value) in frame.0.iter_mut().enumerate() {
            *value = at as f32;
        }
        // Eleven to an eye, and twenty-three to a hand after both eyes.
        assert_eq!(frame.size(), UVec2::new(1, 2));
        assert_eq!(frame.floor(), Some(4.0));
        assert_eq!(frame.picture_ms(), Some(200.0));
        assert_eq!(frame.eye(0).0.translation, Vec3::new(6.0, 7.0, 8.0));
        assert_eq!(frame.eye(1).1.angle_left, 24f32.atan());
        let (grip, aim) = frame.hand(Hand::Right).unwrap();
        assert_eq!(grip.translation, Vec3::new(52.0, 53.0, 54.0));
        assert_eq!(aim.translation, Vec3::new(59.0, 60.0, 61.0));
        let held = frame.held(Hand::Right);
        assert_eq!(held.stick, Vec2::new(67.0, 68.0));
        assert_eq!((held.trigger, held.squeeze), (70.0, 71.0));
        assert_eq!(LENGTH, 74);
    }
}

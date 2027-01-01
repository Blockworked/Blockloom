//! Worlds whose ground curves on its own (research study 527).
//!
//! A 3D scene opts in with its `geometry` setting. From then on one
//! [`Ground`] answers every question about where things are: how far, what is
//! in the way, what can be seen, and how far something carried along turned.
//! The formulas are in `blockloom-curved`; this ties them to scenes.
//!
//! An actor's Transform keeps what its author typed. In a curved world that
//! reads as: `x` and `z` give the true distance and direction from the
//! scene's middle, `y` is ordinary height, and its turn is measured against
//! the direction north was carried straight out from the middle.

pub mod check;
pub mod frame;
pub mod free;
pub mod ground;
pub mod motion;
pub mod needle;
pub mod rooms;
pub mod route;
pub mod setup;
pub mod space;

#[cfg(test)]
mod motion_tests;
#[cfg(test)]
mod tests;

use blockloom_curved::{Place, Space};
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

pub use blockloom_curved as kernel;

/// How the ground of a scene curves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum Curve {
    /// The ordinary engine, untouched.
    #[default]
    Off,
    /// The curved world's own rules with no curve: what to compare against.
    Flat,
    /// Like the outside of a ball: straight ways draw together.
    Spherical,
    /// Like a saddle everywhere: straight ways spread apart.
    Hyperbolic,
}

/// How much of a scene curves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum Fills {
    /// The ground, with ordinary height over it.
    #[default]
    Ground,
    /// All of space, the same in every direction: up curves as sideways does.
    Space,
}

pub const NOT_CURVED: &str =
    "This scene isn't a curved world: set its Geometry to Flat, Spherical or Hyperbolic";

/// The scene's geometry setting.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Geometry {
    /// Off is the ordinary engine. Flat walks the curved world's rules
    /// without a curve.
    pub curve: Curve,
    /// The ground alone, with ordinary height, or all of space.
    #[schema(
        label = "What curves",
        show_if = "curve in [Flat, Spherical, Hyperbolic]"
    )]
    #[serde(skip_serializing_if = "Fills::is_ground")]
    pub fills: Fills,
    /// How big the ball or the saddle is. Smaller curves more.
    #[schema(unit = "m", min = 2, max = 10000)]
    pub radius: f32,
    /// How far the ground or the space goes from the middle.
    #[schema(unit = "m", min = 1, max = 5000)]
    pub edge: f32,
    /// How far anyone sees. On a ball, more than half way round shows things
    /// a second time from behind.
    #[schema(label = "Sight", unit = "m", min = 1, max = 10000)]
    pub sight: f32,
    /// Keep where players and needles are in the save, so the next run goes
    /// on from there.
    #[schema(label = "Remember places")]
    pub remembers: bool,
}

impl Default for Geometry {
    fn default() -> Self {
        Self {
            curve: Curve::Off,
            fills: Fills::Ground,
            radius: 12.0,
            edge: 24.0,
            sight: 60.0,
            remembers: false,
        }
    }
}

impl Fills {
    fn is_ground(&self) -> bool {
        *self == Self::Ground
    }
}

impl Geometry {
    /// Whether all of space curves, height too.
    pub fn is_space(&self) -> bool {
        self.is_on() && self.fills == Fills::Space
    }

    /// For leaving the setting out of scenes that don't use it.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Whether the scene runs on a [`Ground`] at all.
    pub fn is_on(&self) -> bool {
        self.curve != Curve::Off
    }

    pub fn space(&self) -> Space {
        let radius = f64::from(self.radius);
        match self.curve {
            Curve::Off | Curve::Flat => Space::FLAT,
            Curve::Spherical => Space::sphere(radius),
            Curve::Hyperbolic => Space::hyperbolic(radius),
        }
    }

    /// How many times round a ball anyone can see, at least once.
    pub fn passes(&self) -> usize {
        let half = self.space().half_turn();
        if half.is_finite() {
            (f64::from(self.sight) / half).ceil().max(1.0) as usize
        } else {
            1
        }
    }

    pub fn normalize(&mut self) {
        let fix = |v: &mut f32, low: f32, high: f32, or: f32| {
            *v = if v.is_finite() {
                v.clamp(low, high)
            } else {
                or
            };
        };
        let stock = Self::default();
        fix(&mut self.radius, 2.0, 10_000.0, stock.radius);
        fix(&mut self.edge, 1.0, 5_000.0, stock.edge);
        fix(&mut self.sight, 1.0, 10_000.0, stock.sight);
    }
}

/// Something on a free pivot: whoever carries it turns under it, and it goes
/// on pointing where it did.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct NeedleSpec {
    /// How near somebody has to be to pick it up.
    #[schema(unit = "m", min = 0.1, max = 50)]
    pub reach: f32,
    /// How high over their feet they carry it.
    #[schema(label = "Carry height", unit = "m", min = 0, max = 20)]
    pub height: f32,
}

impl Default for NeedleSpec {
    fn default() -> Self {
        Self {
            reach: 2.5,
            height: 2.1,
        }
    }
}

impl NeedleSpec {
    pub fn normalize(&mut self) {
        let stock = Self::default();
        let fix = |v: &mut f32, lo: f32, hi: f32, stock: f32| {
            *v = if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                stock
            };
        };
        fix(&mut self.reach, 0.1, 50.0, stock.reach);
        fix(&mut self.height, 0.0, 20.0, stock.height);
    }
}

/// An actor's `x`, `z` and turn as a place.
pub fn place_of(space: &Space, position: [f32; 3], yaw: f32) -> Place {
    Place::new(
        space,
        [f64::from(position[0]), f64::from(position[2])],
        f64::from(yaw),
    )
}

/// The turn about up of a rotation, in radians, and whether that is all of it.
pub fn upright(rotation: [f32; 4]) -> (f32, bool) {
    let rotation = glam::Quat::from_array(rotation);
    let up = rotation * glam::Vec3::Y;
    let ahead = rotation * glam::Vec3::NEG_Z;
    ((-ahead.x).atan2(-ahead.z), up.y > 1.0 - 1e-5)
}

/// A turn about up through a spot, for what a controller remembers of the
/// step that turned it.
pub fn turn_about(turn: f32, spot: [f32; 3]) -> crate::physics::doorway3::Frame3 {
    let rotation = glam::Mat3::from_rotation_y(turn);
    let spot = glam::Vec3::from(spot);
    crate::physics::doorway3::Frame3 {
        rotation,
        translation: spot - rotation * spot,
    }
}

/// The bearing of a direction along a point's own axes, as an actor's turn
/// reads: degrees from -z, counterclockwise, 0 to 360.
pub fn bearing(along: [f64; 2]) -> f64 {
    (-along[0]).atan2(along[1]).to_degrees().rem_euclid(360.0)
}

/// What blocks and scripts can ask about a curved world.
#[derive(Debug, Clone, Default)]
pub struct CurvedSense {
    pub space: Option<Space>,
    /// Where everyone is, in a scene whose whole space curves.
    pub frame: Option<Arc<frame::Frame>>,
    pub needles: BTreeMap<String, needle::View>,
    /// The needle each walker could pick up now.
    pub near: BTreeMap<String, String>,
}

impl CurvedSense {
    /// The true way from one spot to another, height included.
    pub fn distance(&self, a: [f32; 3], b: [f32; 3]) -> Option<f64> {
        if let Some(frame) = &self.frame {
            return Some(frame.distance(a, b));
        }
        let space = self.space.as_ref()?;
        let at = |p: [f32; 3]| space.point([f64::from(p[0]), f64::from(p[2])]);
        let over = space.distance(at(a), at(b));
        Some(over.hypot(f64::from(a[1]) - f64::from(b[1])))
    }

    /// The bearing (degrees, 0 to 360) and length of the shortest way over the
    /// ground.
    pub fn way(&self, a: [f32; 3], b: [f32; 3]) -> Result<(f64, f64), String> {
        if self.frame.is_some() {
            return Err("There is no ground here to go over: use 'straight way to' instead".into());
        }
        let space = self.space.as_ref().ok_or(NOT_CURVED)?;
        let at = |p: [f32; 3]| space.point([f64::from(p[0]), f64::from(p[2])]);
        let log = space.log(at(a), at(b));
        if log.way == blockloom_curved::Way::Every {
            return Err("They are on opposite sides of the ball, so every way is as short".into());
        }
        Ok((bearing(log.along), log.distance))
    }
}

/// The curved world of this thread's run, shared as the machines are.
pub type Shared = Arc<CurvedSense>;

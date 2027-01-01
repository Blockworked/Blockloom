//! What moves by itself in space that curves all ways: movers, which a player
//! or a script steers, and props, which drift, get pushed and get carried.

use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum Steered {
    /// The Move, Look, Jump, Crouch, Sprint and Roll actions.
    #[default]
    Player,
    /// Only blocks and scripts.
    Script,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum Moves {
    /// Any way, turned any way, with nothing pulling.
    #[default]
    Fly,
    /// Falls, and walks on what it lands on.
    Walk,
}

/// What a walker stands upright against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum Footing {
    /// The scene's up, away from its flat sheet through the middle.
    #[default]
    Scene,
    /// Whatever it last stood on, so it can walk round the outside of things.
    Surface,
}

/// Goes through space that curves all ways, with a size and a view.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct MoverSpec {
    #[schema(label = "Steered by")]
    pub steered: Steered,
    pub moves: Moves,
    #[schema(show_if = "moves = Walk")]
    pub footing: Footing,
    #[schema(unit = "m", min = 0.05, max = 10)]
    pub radius: f32,
    /// From feet to head. As much as twice the radius is a ball.
    #[schema(unit = "m", min = 0.1, max = 20)]
    pub height: f32,
    #[schema(unit = "m/s", min = 0, max = 200)]
    pub speed: f32,
    #[schema(label = "Sprint speed", unit = "m/s", min = 0, max = 200)]
    pub sprint: f32,
    /// How soon it goes as asked. Lower drifts longer.
    #[schema(min = 0.1, max = 60)]
    pub grip: f32,
    #[schema(
        label = "Jump height",
        unit = "m",
        min = 0,
        max = 50,
        show_if = "moves = Walk"
    )]
    pub jump: f32,
    #[schema(
        label = "Step height",
        unit = "m",
        min = 0,
        max = 5,
        show_if = "moves = Walk"
    )]
    pub step: f32,
    #[schema(
        label = "Steepest slope",
        unit = "°",
        min = 0,
        max = 89,
        show_if = "moves = Walk"
    )]
    pub slope: f32,
    /// Holds the camera, and turns with the pointer.
    #[schema(label = "Camera")]
    pub camera: bool,
    /// Degrees for a hundred pixels of pointer.
    #[schema(label = "Look speed", min = 0, max = 200, show_if = "camera")]
    pub look: f32,
    #[schema(
        label = "Roll speed",
        unit = "°/s",
        min = 0,
        max = 720,
        show_if = "moves = Fly"
    )]
    pub roll: f32,
    /// How far over its middle it sees from.
    #[schema(label = "Eye height", unit = "m", min = -10, max = 10)]
    pub eye: f32,
    /// How far behind the camera follows. 0 sees through its eyes.
    #[schema(
        label = "Camera distance",
        unit = "m",
        min = 0,
        max = 50,
        show_if = "camera"
    )]
    pub boom: f32,
    /// How hard it pushes what floats, as if it weighed this much.
    #[schema(unit = "kg", min = 0, max = 100000)]
    pub mass: f32,
}

impl Default for MoverSpec {
    fn default() -> Self {
        Self {
            steered: Steered::Player,
            moves: Moves::Fly,
            footing: Footing::Scene,
            radius: 0.35,
            height: 0.7,
            speed: 4.0,
            sprint: 9.0,
            grip: 6.0,
            jump: 1.1,
            step: 0.3,
            slope: 50.0,
            camera: true,
            look: 15.0,
            roll: 70.0,
            eye: 0.0,
            boom: 0.0,
            mass: 70.0,
        }
    }
}

/// Floats in space that curves all ways: it drifts, spins, bounces, and can be
/// picked up.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct PropSpec {
    /// Whether anyone can pick it up.
    pub carried: bool,
    /// How near somebody has to be to pick it up.
    #[schema(unit = "m", min = 0.1, max = 100, show_if = "carried")]
    pub reach: f32,
    /// How far ahead of them it is held.
    #[schema(label = "Held at", unit = "m", min = 0, max = 50, show_if = "carried")]
    pub hold: f32,
    /// It keeps its direction while they turn, so only the way they take turns
    /// it. Off, it turns with their view.
    #[schema(label = "Keeps its direction", show_if = "carried")]
    pub steady: bool,
    #[schema(unit = "kg", min = 0.001, max = 100000)]
    pub mass: f32,
    /// The scene's gravity pulls it.
    pub falls: bool,
    /// How soon it stops drifting, as a share each second.
    #[schema(min = 0, max = 60)]
    pub drag: f32,
    /// How soon it stops spinning.
    #[schema(label = "Spin drag", min = 0, max = 60)]
    pub spin_drag: f32,
    #[schema(min = 0, max = 1)]
    pub bounce: f32,
    #[schema(min = 0, max = 2)]
    pub friction: f32,
}

impl Default for PropSpec {
    fn default() -> Self {
        Self {
            carried: true,
            reach: 3.0,
            hold: 1.6,
            steady: true,
            mass: 5.0,
            falls: false,
            drag: 0.8,
            spin_drag: 1.2,
            bounce: 0.3,
            friction: 0.4,
        }
    }
}

fn fix(v: &mut f32, lo: f32, hi: f32, stock: f32) {
    *v = if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        stock
    };
}

impl MoverSpec {
    /// A person who walks.
    pub fn walker() -> Self {
        Self {
            moves: Moves::Walk,
            height: 1.7,
            radius: 0.3,
            eye: 0.65,
            grip: 12.0,
            ..Self::default()
        }
    }

    pub fn normalize(&mut self) {
        let s = Self::default();
        fix(&mut self.radius, 0.05, 10.0, s.radius);
        fix(&mut self.height, 0.1, 20.0, s.height);
        self.height = self.height.max(self.radius * 2.0);
        fix(&mut self.speed, 0.0, 200.0, s.speed);
        fix(&mut self.sprint, 0.0, 200.0, s.sprint);
        fix(&mut self.grip, 0.1, 60.0, s.grip);
        fix(&mut self.jump, 0.0, 50.0, s.jump);
        fix(&mut self.step, 0.0, 5.0, s.step);
        fix(&mut self.slope, 0.0, 89.0, s.slope);
        fix(&mut self.look, 0.0, 200.0, s.look);
        fix(&mut self.roll, 0.0, 720.0, s.roll);
        fix(&mut self.eye, -10.0, 10.0, s.eye);
        fix(&mut self.boom, 0.0, 50.0, s.boom);
        fix(&mut self.mass, 0.0, 1e5, s.mass);
    }
}

impl PropSpec {
    pub fn normalize(&mut self) {
        let s = Self::default();
        fix(&mut self.reach, 0.1, 100.0, s.reach);
        fix(&mut self.hold, 0.0, 50.0, s.hold);
        fix(&mut self.mass, 0.001, 1e5, s.mass);
        fix(&mut self.drag, 0.0, 60.0, s.drag);
        fix(&mut self.spin_drag, 0.0, 60.0, s.spin_drag);
        fix(&mut self.bounce, 0.0, 1.0, s.bounce);
        fix(&mut self.friction, 0.0, 2.0, s.friction);
    }
}

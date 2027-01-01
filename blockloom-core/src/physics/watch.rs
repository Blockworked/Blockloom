//! What it takes to play one prop by itself and write down what it does:
//! how it is let go, and where it was after every step the game took.
//! The runtime plays it (`--watch-prop`), an editor asks for it.

use super::contacts::ContactPhase;
use crate::project::Actor;
use serde::{Deserialize, Serialize};

/// What of the other actors a prop can run into or be held by. The first
/// three say where and how big, and make nothing solid by themselves.
pub const SOLID: [&str; 14] = [
    "Place",
    "Look",
    "Parent",
    "Body",
    "Rigidbody",
    "Collider",
    "Joint",
    "Constraint",
    "Terrain",
    "Corridor",
    "Conveyor",
    "Water",
    "Buoyancy",
    "Room",
];

/// How long a spring is where the two things it joins stand in their scene.
pub fn stretch(actors: &[Actor], actor: &str, spec: &super::joints::ConstraintSpec) -> f32 {
    let places = super::ownership::actor_worlds(actors);
    let at = |id: &str, spot: [f32; 3]| {
        let own = places.get(id);
        own.map_or(glam::Vec3::from(spot), |w| w.transform_point3(spot.into()))
    };
    at(actor, spec.anchor).distance(at(&spec.target, spec.connected_anchor))
}

/// How a prop is let go, in place of how the scene has it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Start {
    /// How high up it is, in the scene's units.
    pub height: Option<f32>,
    /// How far it is turned about its hinge, degrees.
    pub turn: f32,
    /// Units a second.
    pub speed: [f32; 3],
    /// Degrees a second about its hinge.
    pub spin: f32,
    /// How far out it is along the way it is watched, and how fast it goes
    /// that way a second.
    pub out: f32,
    pub run: f32,
    /// A push in the first step.
    pub push: Option<Push>,
}

/// A push of a known strength, the way the prop would move: round its hinge,
/// along the way it is watched, or up.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Push {
    /// Newton seconds.
    pub by: f32,
    /// Where on the prop, in its own frame.
    pub at: [f32; 3],
}

/// A known weight hung on a prop.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Load {
    /// Kilograms.
    pub mass: f32,
    /// Where it hangs, in the prop's own frame.
    pub at: [f32; 3],
}

/// One thing to play.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Test {
    /// Nothing: as the scene has it.
    pub start: Option<Start>,
    pub load: Option<Load>,
    pub ticks: u32,
    /// Runs the scene's blocks as well, as Play does.
    pub blocks: bool,
}

/// Actors to put in the place of the scene's own for one go.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Cast {
    pub actors: Vec<Actor>,
    pub physics: Option<super::PhysicsSettings>,
}

/// Everything to play: each cast through each test.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Ask {
    pub actor: String,
    /// Watches how far it goes along a line, this way in the world. All zeros
    /// is the way its slider or spring lets it go, or to the right.
    pub along: Option<[f32; 3]>,
    pub casts: Vec<Cast>,
    pub tests: Vec<Test>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Touch {
    pub tick: u32,
    pub phase: ContactPhase,
    /// Which actor.
    pub with: String,
    pub trigger: bool,
}

/// What the game made of the prop's body.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Facts {
    pub mass: f32,
    /// About its hinge, without any load.
    pub inertia: f32,
    /// From the hinge down to where it balances, and how much of a turn the
    /// rest place is off from there, degrees.
    pub arm: f32,
    pub lean: f32,
    /// How far from the hinge a load hangs, and its own lean.
    pub load_arm: f32,
    pub load_lean: f32,
    /// What pulls it down, without its own gravity scale.
    pub gravity: f32,
    /// How much of that pulls it along the way it is watched, and how much
    /// goes across it.
    pub along: f32,
    pub press: f32,
}

/// One go of it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    /// Steps a second.
    pub rate: f32,
    /// How many steps the game really took.
    pub ticks: u32,
    /// Where it was before the first step and after every one.
    pub places: Vec<[f32; 3]>,
    /// How far it was turned about its hinge, degrees.
    pub turns: Vec<f32>,
    /// The way it was watched along, and how far out that way it was from
    /// where it stands in the scene.
    pub way: [f32; 3],
    pub outs: Vec<f32>,
    /// Its speed before the first step.
    pub speed: [f32; 3],
    pub spin: f32,
    pub touches: Vec<Touch>,
    /// Touches nobody could name. With any, the list above isn't whole.
    pub lost: u32,
    pub facts: Facts,
    /// Why it couldn't be played.
    pub trouble: Option<String>,
}

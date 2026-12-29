//! Small behavior trees for actors that navigate without a block strand, and
//! what the characters running them know: who they last saw ([`memory`]),
//! which target they picked ([`pick`]), where they are walking ([`approach`])
//! and which job is theirs ([`jobs`]). The rules live here without a world;
//! `blockloom-runtime/src/ai.rs` feeds them each fixed tick.

pub mod approach;
pub mod jobs;
pub mod memory;
pub mod passage;
pub mod pick;

use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub use pick::TargetPick;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(tag = "node")]
pub enum BehaviorNode {
    Selector {
        children: Vec<BehaviorNode>,
    },
    Sequence {
        children: Vec<BehaviorNode>,
    },
    CanSeeTarget,
    /// The target is heard at least this loud (0-100): a sound at its spot
    /// reaching this actor through the same walls and openings players hear.
    CanHearTarget {
        loudness: f32,
    },
    TargetNear {
        distance: f32,
    },
    NavigateToTarget,
    /// Walk toward where the target is heard from: the opening a sound bends
    /// through, or the target itself when the way is clear.
    NavigateToSound,
    /// Walk to where the target was last seen and wait there until the memory
    /// runs out. Fails with nothing remembered. Never reads where the target
    /// is now.
    GoToLastSeen,
    /// Carry on with the walk an `approach` block started, so the tree says
    /// when it matters. Fails with no approach under way.
    Approach,
    FleeTarget,
    Idle,
}

/// What `CanHearTarget` starts at when picked in the inspector.
pub const DEFAULT_LOUDNESS: f32 = 20.0;

impl Default for BehaviorNode {
    fn default() -> Self {
        Self::Selector {
            children: vec![
                Self::Sequence {
                    children: vec![Self::CanSeeTarget, Self::NavigateToTarget],
                },
                Self::Idle,
            ],
        }
    }
}

impl BehaviorNode {
    /// Whether `found` holds for this node or any under it.
    pub fn any(&self, found: &impl Fn(&BehaviorNode) -> bool) -> bool {
        found(self)
            || match self {
                Self::Selector { children } | Self::Sequence { children } => {
                    children.iter().any(|child| child.any(found))
                }
                _ => false,
            }
    }
}

/// All distances are world units. Sight and separation are evaluated against
/// the live actor positions each fixed step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct BrainSpec {
    /// Actor id or name to sense and follow.
    #[serde(default)]
    pub target: String,
    /// Which actor of that name it goes for.
    #[serde(default)]
    pub pick: TargetPick,
    #[serde(default = "default_speed")]
    pub speed: f32,
    #[serde(default = "default_sight")]
    pub sight: f32,
    /// Full field of view in degrees; 360 sees in every direction.
    #[serde(default = "default_fov")]
    pub fov: f32,
    /// How long it remembers where it last saw its target; 0 forgets at once.
    #[serde(default = "default_memory")]
    #[schema(unit = "s", min = 0)]
    pub memory: f32,
    /// Radius for avoiding other moving actors.
    #[serde(default = "default_separation")]
    pub separation: f32,
    /// Bit mask used by navigation areas and links.
    #[serde(default = "default_layer")]
    pub layer: u32,
    #[serde(default)]
    pub tree: BehaviorNode,
}

fn default_speed() -> f32 {
    4.0
}
fn default_sight() -> f32 {
    12.0
}
fn default_fov() -> f32 {
    120.0
}
fn default_memory() -> f32 {
    10.0
}
fn default_separation() -> f32 {
    1.0
}
fn default_layer() -> u32 {
    1
}

impl Default for BrainSpec {
    fn default() -> Self {
        Self {
            target: String::new(),
            pick: TargetPick::default(),
            speed: default_speed(),
            sight: default_sight(),
            fov: default_fov(),
            memory: default_memory(),
            separation: default_separation(),
            layer: default_layer(),
            tree: BehaviorNode::default(),
        }
    }
}

/// What the world's characters know and are doing, as blocks and scripts read
/// it. Filled on the fixed tick by whoever runs the simulation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NpcSense {
    /// Each Brain, by its actor.
    pub minds: HashMap<String, MindSense>,
    /// Each actor's latest `approach`, by the walker.
    pub approaches: HashMap<String, approach::ApproachSense>,
    pub jobs: jobs::JobSense,
    /// Each Pathfinder with somewhere to go, by its actor.
    pub routes: HashMap<String, crate::nav::agent::RouteSense>,
    /// Each moving deck, by its actor or a plugin body's full name.
    pub decks: HashMap<String, crate::nav::agent::DeckSense>,
    /// Who is on each Crossing, by the crossing.
    pub crossings: HashMap<String, Vec<String>>,
}

/// One Brain's knowledge. It holds the last place really seen, never where a
/// hidden target is now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MindSense {
    /// Who it is after, by id; empty for nobody.
    pub target: String,
    pub sees: bool,
    pub seen: Option<SeenSense>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SeenSense {
    pub at: [f32; 3],
    /// Seconds since it was seen there.
    pub ago: f32,
}

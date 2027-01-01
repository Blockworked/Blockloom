//! What the editor's Detail panel sees of a running game's streamed models.

pub use blockloom_geometry::budget::Coarse;
use blockloom_geometry::budget::{Ledger, Limits, Standing, Totals};
use serde::{Deserialize, Serialize};

/// What the pieces of streamed models are coloured by, in place of their own
/// materials.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Paint {
    #[default]
    Off,
    /// How many times over each was simplified.
    Level,
    /// How far off each can be, in pixels.
    Error,
    /// Why each isn't finer.
    Why,
}

/// What the editor wants to hear. Off, the default, costs the game nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Watch {
    pub on: bool,
    pub paint: Paint,
    /// Detail stays as it is, to walk round and look at it.
    pub frozen: bool,
}

/// Every streamed model in the scene, and what they take together.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub models: Vec<Seen>,
    /// Models that would stream and draw the ordinary way.
    pub ordinary: Vec<Ordinary>,
    pub limits: Limits,
    pub ledger: Ledger,
    pub totals: Totals,
    /// Bytes the graphics card has given to detail, and the most it ever had.
    pub held: u64,
    pub most_held: u64,
    /// Packs held in memory as they are, where there are no files to read
    /// pieces of: in a browser, and on Android.
    pub whole: u64,
    /// Milliseconds spent choosing detail in the last frame, and at worst.
    pub choosing: f32,
    pub longest: f32,
    pub reading: u32,
    pub queued: u32,
    /// What is in the middle of the picture.
    pub middle: Option<Middle>,
    pub adapter: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    pub actor: String,
    pub source: String,
    /// Triangles on show, of those at the finest.
    pub triangles: u64,
    pub finest: u64,
    pub standing: Standing,
    /// Why what is on show isn't the latest.
    pub behind: Option<String>,
    /// Still waiting for its coarsest level.
    pub starting: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ordinary {
    pub actor: String,
    pub source: String,
    pub why: String,
}

/// One cluster, looked at closely.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Middle {
    pub actor: String,
    pub source: String,
    /// Nought is the finest.
    pub level: u32,
    pub levels: u32,
    /// How far it can be from the real surface, in the world's units, and how
    /// many pixels that comes to.
    pub error: f32,
    pub pixels: f32,
    pub away: f32,
    pub why: Coarse,
    /// Triangles in the cluster, and bytes its finer page takes.
    pub triangles: u32,
    pub finer_bytes: u64,
    pub material: String,
    /// Where it is on the model, in the model's own units, and which way is
    /// out.
    pub spot: [f32; 3],
    pub out: [f32; 3],
}

/// Colours for levels, finest first. Anything coarser has the last.
pub const LEVELS: [&str; 8] = [
    "#2E9E6B", "#3BA7C4", "#4C6FD9", "#8A5BD1", "#C853A8", "#DB5A5A", "#E08A3C", "#D9C24A",
];

/// Colours for error, each up to a share of the limit.
pub const ERRORS: [(f32, &str); 6] = [
    (0.25, "#3B6FD4"),
    (0.5, "#37A3B8"),
    (1.0, "#3FA65E"),
    (2.0, "#D9C24A"),
    (4.0, "#E08A3C"),
    (f32::INFINITY, "#D64545"),
];

pub const WHYS: [(Coarse, &str); 6] = [
    (Coarse::Finest, "#2E9E6B"),
    (Coarse::Enough, "#3B6FD4"),
    (Coarse::Loading, "#D9C24A"),
    (Coarse::Queued, "#E08A3C"),
    (Coarse::Budget, "#D64545"),
    (Coarse::Broken, "#C853A8"),
];

/// Why something isn't finer, said to whoever is making the game.
pub fn say(why: Coarse) -> &'static str {
    match why {
        Coarse::Finest => "It is as fine as the model file is.",
        Coarse::Enough => "Finer wouldn't show: its error is under the limit.",
        Coarse::Budget => {
            "There is no room for more: raise Graphics memory, or stream fewer models near here."
        }
        Coarse::Loading => "Finer detail is on its way.",
        Coarse::Queued => "Finer detail is waiting for its turn to be read.",
        Coarse::Broken => "Its finer page can't be read: bake the model's detail again.",
    }
}

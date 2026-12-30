//! Swept corridors: one path and one profile, authored as plain data and
//! compiled into everything a road, a rail line, a river bed or a pipe needs.
//!
//! [`Source`] is what a creator edits. [`compile`] turns it into a [`Bake`]:
//! rings of the profile at bounded steps, the triangles to draw, the welded
//! triangles to collide with, and a [`Track`], the one table every other
//! system asks about distance. All of them come from the same rings, so none
//! can disagree with another. A source that can't be swept is refused with a
//! [`Trouble`] that says where and what to do, never half built.
//!
//! Nothing here knows the engine, a file or a game. The same input gives the
//! same bytes on every computer.
//!
//! Who reads what:
//! - worlds that shape the ground use [`Footprint`],
//! - whatever moves along one uses [`Track::at`] and [`Track::nearest`],
//! - route finders use [`Track::lane`] and [`Network`].

pub mod attach;
mod caps;
mod check;
pub mod compile;
pub mod curve;
pub mod footprint;
mod frame;
pub mod glb;
pub mod network;
pub mod path;
pub mod profile;
pub mod standing;
mod sweep;
pub mod track;

pub use attach::{AttachShape, Attachment};
pub use compile::{Bake, Inputs, Quality, Source, Stats, Trouble, TroubleKind, compile};
pub use footprint::{Footprint, FootprintRule, Influence};
pub use network::{Join, JoinEnd, Leg, Line, Network};
pub use path::{Knot, KnotMode, Path, Upright};
pub use profile::{Flow, Lane, Preset, Profile, Strip, Surface};
pub use standing::{Along, Standing};
pub use sweep::{Batch, Page, Solid};
pub use track::{Ends, Near, Pose, Track};

/// Moves whenever the same source would bake to something else.
pub const COMPILER_VERSION: u32 = 1;
/// Which distance a [`Track`] measures: 1 is the length of the straight
/// pieces between rings, which the mesh, the texture and every query share.
pub const METRIC_VERSION: u32 = 1;

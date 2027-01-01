//! Ground that curves on its own.
//!
//! On a sphere straight paths close in on each other, on a hyperbolic plane
//! they fan out, and on both a direction carried round a loop comes back
//! turned. None of that is drawn on or faked at the end: it falls out of one
//! set of formulas that distance, walking, collision, sight, drawing and
//! picking all read.
//!
//! There are two kinds. Here at the top only the ground curves: height is
//! ordinary, up is the same everywhere, and a wall is as tall as it says.
//! [`volume`] is space that curves in all three directions, where up is a
//! direction like any other.
//!
//! Nothing here knows the engine, a file or a game.

mod body;
mod draw;
mod solid;
mod space;
pub mod volume;

pub use body::{Body, Rest, Stand, Step, Stopped, Touch, drop_onto, floor_under, walk};
pub use draw::{Patch, Seen, View, split_for};
pub use solid::{Face, Gap, Met, Outline, Sight, Solid};
pub use space::{FARTHEST, Log, Place, Point, Round, Space, Tangent, Way, round, wrap};

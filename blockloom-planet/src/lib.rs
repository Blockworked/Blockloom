//! Round worlds, without an engine.
//!
//! One planet is one document ([`Planet`]). Everything drawn, stood on or
//! asked about comes from [`Ground`], which answers for a direction from the
//! planet's middle, so no answer depends on a camera, a tile or a level of
//! detail. Lengths are metres, angles degrees in the document and radians in
//! the maths, positions double precision until something subtracts its own
//! origin from them.

// `!(x <= y)` also refuses what is no number.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

pub mod air;
pub mod check;
pub mod cut;
pub mod doc;
pub mod edit;
pub mod gravity;
pub mod ground;
pub mod mesh;
pub mod motion;
pub mod noise;
pub mod pick;
pub mod place;
pub mod sphere;
pub mod starter;
pub mod volume;

pub use doc::Planet;
pub use ground::Ground;

/// Raised when the same recipe would make other land than before.
pub const LAND_VERSION: u32 = 1;

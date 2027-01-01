//! Dense static geometry that is only ever partly in memory.
//!
//! A model is cut into clusters of a few hundred triangles. Neighbouring
//! clusters are put in groups, each group is simplified with its outer edge
//! held still, and the result is cut into clusters again, until little is
//! left. Every group knows how far its simpler side is from the model it came
//! from. Which groups are opened decides what is drawn, and any choice that is
//! closed upwards (see [`cut`]) covers the surface once with no cracks.
//!
//! - [`lattice`]: the one grid all positions of a pack sit on, so two clusters
//!   that share an edge decode it to the same bits.
//! - [`pack`]: the file. A table of groups that stays in memory, and one page
//!   a group that is read when it is wanted.
//! - [`cut`]: which clusters are drawn, and the checks that they cover.
//! - [`screen`]: how many pixels an error can move, at most.
//! - [`edit`]: strokes an author makes on a model.
//! - [`budget`]: what is loaded, loading, drawn and on its way out, in bytes.
//! - `bake` (feature): [`gltf`], [`simplify`], [`measure`] and [`bake`].
//!
//! Nothing here decides what a game collides with, picks or saves.

/// The maths types in what this takes, which may not be the caller's version.
pub use glam;

pub mod budget;
pub mod cut;
pub mod edit;
pub mod lattice;
pub mod mesh;
pub mod pack;
pub mod screen;
pub mod spec;

#[cfg(feature = "bake")]
pub mod bake;
#[cfg(feature = "bake")]
pub mod cluster;
#[cfg(feature = "bake")]
pub mod gltf;
#[cfg(feature = "bake")]
pub mod measure;
#[cfg(feature = "bake")]
pub mod simplify;

/// Bump when a bake of the same source would come out different.
pub const BAKER_VERSION: u32 = 2;

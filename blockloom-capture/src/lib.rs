//! From what somebody saw to what somebody can edit.
//!
//! A creator's own photos, depth maps and scans are read as evidence, and
//! evidence is turned into ordinary meshes, textures and land. Nothing here
//! says that a place nobody saw looks like anything: every surface carries
//! what it rests on, what wasn't seen stays open until its author closes it,
//! and what the author closed says so.
//!
//! The editor alone uses this crate. A game holds what was adopted from it
//! and none of this code.

pub mod bake;
pub mod calibrate;
pub mod camera;
pub mod check;
pub mod draw;
#[cfg(any(test, feature = "fixture"))]
pub mod fixture;
pub mod land;
pub mod model;
pub mod pieces;
pub mod read;
pub mod score;
pub mod show;
pub mod simplify;
pub mod slab;
pub mod spec;
pub mod splat;
pub mod stereo;
pub mod surface;
pub mod view;
pub mod volume;
pub mod work;

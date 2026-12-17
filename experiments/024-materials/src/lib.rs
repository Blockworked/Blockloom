//! Research study 024's smallest decisive test: can one capacity and
//! permeability rule, run over engine-owned contacts, carry water from a
//! basin along a cloth strip to sprout a seed, while hydrophobic cloth, a
//! 0.25-unit gap and a lifted strip all keep it dry?
//!
//! `tests/controls.rs` holds the controls; `cargo run --release -p
//! blockloom-materials-probe -- --check` measures the budgets.

pub mod contacts;
pub mod geometry;
pub mod grid;
pub mod scene;
pub mod sparse;

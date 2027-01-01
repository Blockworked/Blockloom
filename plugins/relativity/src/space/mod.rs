//! Travel through space where signals take time and clocks follow their route.
//!
//! Space is either flat or the outside of one still, round hole. Both are
//! written as a river: ordinary flat space whose points drift toward the hole
//! at `c * sqrt(size / r)`, with special relativity holding on the water.
//! That is the Schwarzschild spacetime in Gullstrand-Painleve form (Hamilton
//! and Lisle, "The river model of black holes", gr-qc/0411060). With no hole
//! the river stands still and everything here is special relativity.
//!
//! One time runs through all of it: `T`, the time of someone who floats in
//! from rest far away. It orders what happens. It isn't anyone's clock unless
//! they float like that, and nobody is shown it as theirs.

pub mod body;
pub mod course;
pub mod light;
pub mod play;
pub mod process;
pub mod report;
pub mod river;
pub mod sample;
pub mod setup;
pub mod vector;
pub mod view;
pub mod voyage;

//! Star systems that move by their own gravity, without an engine.
//!
//! An author writes a [`System`]. A [`Run`] is the one owner of how it goes:
//! it works ahead in steps, moves its clock over them, and nothing that looks
//! at it can move either. Bodies are answered for through
//! [`blockloom_planet::motion::Mover`], so whatever draws or stands on a
//! planet reads the same accepted state.
//!
//! Made up worlds only: gravity is Newton's between points, stars age as
//! their author wrote, and climates are a handful of numbers.

// `!(x <= y)` also refuses what is no number.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

pub mod check;
pub mod climate;
pub mod doc;
pub mod edit;
pub mod field;
pub mod forecast;
pub mod light;
pub mod meet;
pub mod orbit;
pub mod path;
pub mod run;
pub mod save;
pub mod solve;
pub mod star;
pub mod starter;
pub mod time;

pub use blockloom_planet::{motion, place};
pub use doc::System;
pub use run::Run;
pub use {blockloom_planet as planet, glam};

/// Raised when the same system would move in another way than before.
pub const LAW: u32 = 1;

//! Machinery: doors, lifts, turntables, switches and stores joined into one
//! working thing, with rules about what may happen and when.
//!
//! A [`MachineSpec`] sits on one actor and names the ordinary actors that are
//! its parts. Those are moved by the engine's own joints and bodies. What is
//! here is only what they mean to each other, and it has no Bevy and no I/O.
//!
//! - [`spec`] is the saved document, [`check`] says what is wrong with one
//!   and compiles it.
//! - [`run`] is the one place a machine's state changes while a game plays.
//! - [`solve`] works through every state a machine can get into: whether it
//!   can be got through, where it can be got stuck, and what is never needed.
//! - [`survey`] looks at the solid ground round a machine for what is in the
//!   way.
//! - [`kits`] makes the actors, [`make`] fits whole machines between places,
//!   and [`repair`] looks for the smallest change that puts one right.
//! - [`sense`] is what blocks read, and [`draw`] what the scene view shows.

pub mod check;
pub mod draw;
pub mod kits;
pub mod make;
pub mod repair;
pub mod run;
pub mod sense;
pub mod solve;
pub mod spec;
pub mod survey;

#[cfg(test)]
mod fit_tests;
#[cfg(test)]
mod tests;

pub use check::{Plan, Trouble, compile};
pub use run::Run;
pub use spec::MachineSpec;

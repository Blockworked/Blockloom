//! A world that goes on when nobody is there.
//!
//! A game can keep settlements, people, herds or anything else it can count
//! and name in a living world. It has its own clock and its own rules, and
//! runs the same whether its regions are on screen, far away, unloaded or
//! waiting in a save. What the player sees nearby is a picture of it: actors
//! come and go, the world stays.
//!
//! - [`spec`] is what a creator writes, and is off until turned on.
//! - [`rules`] checks it and makes it ready to run.
//! - [`world`] runs it: one order of events, each all or nothing.
//! - [`store`] keeps it on disk, so that a crash loses nothing it promised.
//! - [`shelf`] does the same where there are no files, in a browser.
//! - [`provider`] lets an engine plugin add rules of its own in Rust.
//! - [`view`] says what is going on, and why something isn't.
//!
//! Nothing in here knows about actors, cameras, frames or files being open.

pub mod calendar;
pub mod checkpoint;
pub mod creatures;
pub mod expr;
pub mod id;
mod materials;
pub mod provider;
pub mod rng;
pub mod rules;
pub mod sense;
pub mod shelf;
pub mod spec;
pub mod state;
pub mod store;
pub mod tx;
pub mod view;
pub mod world;

pub use id::Id;
pub use provider::{Provider, Providers};
pub use rules::Problem;
pub use spec::LivingSpec;
pub use world::{Answer, World};

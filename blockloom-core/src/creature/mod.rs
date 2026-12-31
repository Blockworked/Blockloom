//! Made-up creatures a game's author designs: a family's recipe, the body one
//! member of it grows, how its young differ from it, and how it acts.
//!
//! - [`recipe`] is what a creator writes, and what is wrong with it.
//! - [`plan`] works a recipe and one member's genes out into parts.
//! - [`heredity`] makes a child's genes from its parents'.
//! - [`state`] is what the living world remembers of each of them.
//! - [`body`] turns grown parts into ordinary actors, bodies and joints.
//! - [`wardrobe`] is where a project's looks from a creature kit come from.
//! - [`mind`] is the small state machine that says what one does next.
//! - [`propose`] offers variants to look at, edit and turn down.
//! - [`starters`] are families to begin with, and [`settle`] puts one into a
//!   living world.
//! - [`lab`] measures ways of finding variants against each other.
//!
//! The living world ([`crate::living`]) is the only authority over who is
//! born, what they hold and what they lose. A body on screen is a picture of
//! that. Nothing here says anything about real animals or plants.

pub mod body;
pub mod draw;
pub mod heredity;
pub mod lab;
pub mod mind;
pub mod plan;
pub mod propose;
pub mod recipe;
pub mod settle;
pub mod starters;
pub mod state;
#[cfg(test)]
mod tests;
pub mod wardrobe;

pub use plan::Plan;
pub use recipe::{CreatureSpec, Family, Recipe};

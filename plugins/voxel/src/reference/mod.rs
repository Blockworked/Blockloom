//! Worldgen from a reference: observed land and wishes in, an ordinary
//! editable `.blockgen` out. An editor's tool only. Nothing here runs in a
//! game, and nothing it writes remembers the example it came from.

pub mod ask;
pub mod capture;
pub mod evidence;
pub mod keep;
pub mod land;
pub mod measure;
pub mod placing;
pub mod recipe;
pub mod search;
pub mod show;
pub mod stock;
pub mod view;
pub mod want;

#[cfg(test)]
mod bench;
#[cfg(test)]
mod checks;

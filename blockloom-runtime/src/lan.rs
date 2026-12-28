//! LAN exposure attaches to the existing world and retains settled replicas.
use crate::engine::Engine;
use blockloom_protocol::{LanSessionStatus, RuntimeMessage};

#[cfg(all(
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
))]
mod native;
#[cfg(all(
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
))]
pub use native::*;

#[cfg(not(all(
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
)))]
#[derive(Default)]
pub struct Session;

#[cfg(all(
    feature = "plugins",
    not(all(
        feature = "multiplayer",
        not(target_arch = "wasm32"),
        not(target_os = "android")
    ))
))]
pub(crate) fn guest_epoch(_: u8) -> Option<u64> {
    None
}

/// Treat a jump of more than two metres as a teleport in either dimension.
pub fn snap_distance(mode: blockloom_core::scene::Mode) -> f32 {
    2. * mode.units_per_metre()
}

/// One action as a LAN guest holds it.
#[cfg(feature = "multiplayer")]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RemoteAction {
    pub held: bool,
    pub value: f32,
    pub vector: [f32; 2],
}

/// The action a later player's copy stands for: `Jump P2` is player 1's `Jump`.
#[cfg(feature = "multiplayer")]
pub fn base_action(name: &str, player: u8) -> &str {
    let suffix = format!(" P{}", u16::from(player) + 1);
    if name.len() > suffix.len() && name[name.len() - suffix.len()..].eq_ignore_ascii_case(&suffix)
    {
        &name[..name.len() - suffix.len()]
    } else {
        name
    }
}

#[cfg(not(all(
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
)))]
pub fn guest_players(_: &Engine) -> Vec<u8> {
    Vec::new()
}

pub fn report(engine: &Engine, error: Option<String>) {
    let mut status = status(engine);
    status.error = error;
    crate::bridge::send(&RuntimeMessage::LanSession(status));
}
#[cfg(not(all(
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
)))]
pub fn status(_: &Engine) -> LanSessionStatus {
    LanSessionStatus::default()
}
#[cfg(not(all(
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
)))]
pub fn open(e: &mut Engine, _: &str, _: usize) {
    report(e, Some("This runtime has no native LAN support".into()));
}
#[cfg(not(all(
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
)))]
pub fn close(_: &mut Engine) {}
#[cfg(not(all(
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
)))]
pub fn kick(_: &mut Engine, _: u64) {}
#[cfg(not(all(
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
)))]
pub fn register(_: &mut bevy::prelude::App) {}

#[cfg(not(all(
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
)))]
impl Session {
    #[cfg(feature = "plugins")]
    pub(crate) fn dedicated(&self) -> bool {
        false
    }

    #[cfg(feature = "plugins")]
    pub(crate) fn stop_error(&mut self, _: String) {}

    pub fn reset_pose(&self, _: &mut bevy::prelude::Commands, _: bevy::prelude::Entity) {}
}

#[cfg(all(
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
))]
pub mod guest;
#[cfg(all(
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
))]
pub mod headset;
#[cfg(all(
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
))]
pub mod remote;

#[cfg(not(all(
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
)))]
pub fn begin(e: &mut Engine) {
    report(e, None);
}

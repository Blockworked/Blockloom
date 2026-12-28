//! LAN exposure attaches to the existing world and retains settled replicas.
use crate::engine::Engine;
use blockloom_protocol::{LanSessionStatus, RuntimeMessage};

#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
mod native;
#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
pub use native::*;

#[cfg(all(
    feature = "dedicated",
    not(any(target_arch = "wasm32", target_os = "android"))
))]
pub mod dedicated;

#[cfg(not(all(feature = "multiplayer", not(target_arch = "wasm32"))))]
#[derive(Default)]
pub struct Session;

#[cfg(all(
    feature = "plugins",
    not(all(feature = "multiplayer", not(target_arch = "wasm32")))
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
    if let Some((base, end)) = name.split_at_checked(name.len().saturating_sub(suffix.len()))
        && !base.is_empty()
        && end.eq_ignore_ascii_case(&suffix)
    {
        base
    } else {
        name
    }
}

#[cfg(not(all(feature = "multiplayer", not(target_arch = "wasm32"))))]
pub fn guest_players(_: &Engine) -> Vec<u8> {
    Vec::new()
}

pub fn report(engine: &Engine, error: Option<String>) {
    let mut status = status(engine);
    status.error = error;
    crate::bridge::send(&RuntimeMessage::LanSession(status));
}
#[cfg(not(all(feature = "multiplayer", not(target_arch = "wasm32"))))]
pub fn status(_: &Engine) -> LanSessionStatus {
    LanSessionStatus::default()
}
#[cfg(not(all(feature = "multiplayer", not(target_arch = "wasm32"))))]
pub fn open(e: &mut Engine, _: &str, _: usize) {
    report(e, Some("This runtime has no native LAN support".into()));
}
#[cfg(not(all(feature = "multiplayer", not(target_arch = "wasm32"))))]
pub fn open_relay(e: &mut Engine, _: &str, _: usize) {
    report(
        e,
        Some("Multiplayer unavailable: build with the native multiplayer player".into()),
    );
}
#[cfg(not(all(feature = "multiplayer", not(target_arch = "wasm32"))))]
pub fn close(_: &mut Engine) {}
#[cfg(not(all(feature = "multiplayer", not(target_arch = "wasm32"))))]
pub fn lock(_: &mut Engine, _: bool) {}
#[cfg(not(all(feature = "multiplayer", not(target_arch = "wasm32"))))]
pub fn kick(_: &mut Engine, _: u64) {}
#[cfg(not(all(feature = "multiplayer", not(target_arch = "wasm32"))))]
pub fn register(_: &mut bevy::prelude::App) {}

#[cfg(not(all(feature = "multiplayer", not(target_arch = "wasm32"))))]
impl Session {
    pub fn is_dedicated(&self) -> bool {
        false
    }
    #[cfg(feature = "plugins")]
    pub(crate) fn is_plugin_server(&self) -> bool {
        false
    }

    #[cfg(feature = "plugins")]
    pub(crate) fn stop_error(&mut self, _: String) {}

    pub fn reset_pose(&self, _: &mut bevy::prelude::Commands, _: bevy::prelude::Entity) {}
}

#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
#[cfg(not(target_os = "android"))]
pub mod guest;
#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
pub mod headset;
#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
pub mod remote;

#[cfg(not(all(feature = "multiplayer", not(target_arch = "wasm32"))))]
pub fn begin(e: &mut Engine) {
    report(e, None);
}

//! What an engine-tier (adapter) plugin builds against, re-exported by the
//! `blockloom-engine` facade. Unstable until Voxel and one more plugin use it.

use crate::module::BlockloomModule;
use std::sync::Mutex;

/// The Bevy this engine build is on, so a plugin never picks its own.
pub use bevy;
pub use blockloom_core;

/// OpenXR and the session resources from this player's own build.
#[cfg(openxr)]
pub mod xr {
    pub use crate::xr::{Headset, PlayerSpace, Stood};
    pub use bevy_mod_openxr::{self, exts::OxrEnabledExtensions, session::OxrSession};
    pub use bevy_mod_xr::{self, session::XrSessionCreated};
    pub use openxr;

    /// A standalone game whose author opted into Android room permissions.
    #[derive(bevy::prelude::Resource)]
    pub struct RoomSurfacesEnabled(pub(crate) ());

    #[cfg(target_os = "android")]
    pub fn android_activity() -> Option<&'static crate::android::AndroidApp> {
        bevy_android::ANDROID_APP.get()
    }
}

pub use crate::engine::{ActorId, Dimension, PendingEffects, PluginComponents, SceneDocument};
pub use crate::living::AddLivingRule;
pub use crate::module::{AddModule, Modules, RunState, WorldRebuilt};
/// A set now, so `.before(apply_common)` also comes before the interface,
/// saves, verbs and spawns, which read the same effects earlier in the tick.
pub use crate::simulation::EffectReaders as apply_common;
pub use crate::simulation::SimStep::PluginFixed as FixedPluginStep;
pub use crate::world::{SimulationSet, WorldCamera, clear_effects};
pub use blockloom_plugin_api::record::PluginRecord;

static ENGINE_MODULES: Mutex<Vec<Box<dyn BlockloomModule>>> = Mutex::new(Vec::new());

/// Queues a plugin's module for every world this process builds. A project
/// runtime calls it before `run_process`.
pub fn add_engine_module(module: impl BlockloomModule) {
    if let Ok(mut modules) = ENGINE_MODULES.lock() {
        modules.push(Box::new(module));
    }
}

#[cfg(openxr)]
pub(crate) fn engine_extensions(
    world: &bevy::prelude::World,
) -> bevy_mod_openxr::exts::OxrExtensions {
    use bevy_mod_openxr::exts::OxrExtensions;
    let mut requested = OxrExtensions::default();
    if let Ok(modules) = ENGINE_MODULES.lock() {
        for module in modules.iter() {
            requested = requested | module.openxr_extensions(world).into();
        }
    }
    requested
}

/// Links the queued modules' plugin code without building them.
#[cfg(not(target_os = "android"))]
pub(crate) fn link_engine_modules() {
    if let Ok(modules) = ENGINE_MODULES.lock() {
        for module in modules.iter() {
            module.link();
        }
    }
}

/// Builds the queued modules into `app`, after the built-in ones.
pub(crate) fn build_engine_modules(app: &mut bevy::prelude::App) {
    let Ok(modules) = ENGINE_MODULES.lock() else {
        return;
    };
    for module in modules.iter() {
        module.build(app);
        app.world_mut()
            .get_resource_or_init::<Modules>()
            .0
            .push(module.name());
    }
}

/// Makes `entry` (a crate's `export_plugin!` entry) the code of `plugin` in
/// this process: its blocks, hooks, scene tools and preview run in-process
/// with no library or wasm module, through the same C ABI.
#[cfg(feature = "plugins")]
pub fn link_plugin(plugin: &str, entry: blockloom_plugin_api::abi::EntryFn) {
    blockloom_plugin_host::linked::register(plugin, entry);
}

/// A line in the editor's run log, from `actor` (empty for none).
pub fn say(actor: &str, text: &str) {
    crate::bridge::send(&blockloom_protocol::RuntimeMessage::Say {
        actor: actor.to_string(),
        text: text.to_string(),
    });
}

/// Optional local ray volume for engine plugins that generate geometry in a shader.
/// One metre per cell, X fastest. Linear RGB8 and one plus emission in sixteenths.
/// A zero word is air. Replace the shared data when the underlying cells change.
/// Optionally append one word per cell (one-based tile set << 2 | top turns),
/// then sets of three 16x16 linear RGBA8 tiles in top, side, bottom order.
#[cfg(target_arch = "wasm32")]
#[derive(bevy::prelude::Resource, Clone)]
pub struct WebRayGrid {
    pub origin: bevy::prelude::Vec3,
    pub side: u32,
    pub cells: std::sync::Arc<Vec<u32>>,
}

#[cfg(target_arch = "wasm32")]
pub use crate::web::compute;

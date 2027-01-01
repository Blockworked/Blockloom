//! The runtime's own state: the loaded project, its block scheduler, and which
//! entity each actor is.
//!
//! This is a `!Send` resource (the VM holds `Rc`s), which is exactly what's
//! wanted: every system that touches it is therefore scheduled on the main
//! thread, and so is the thread-local sensor snapshot the VM reads through.

use crate::watched::{Dirt, Watched};
use bevy::prelude::*;
use blockloom_core::components::CameraAttach;
use blockloom_core::physics::spec::ColliderShape;
use blockloom_core::project::{Actor, Project};
use blockloom_core::save::SaveData;
use blockloom_core::scene::Mode;
use blockloom_core::sense::IdMap;
use blockloom_core::value::Evaluated;
use blockloom_core::vm::{Dicts, Effect, Lists, Variables, Vm};
use blockloom_protocol::PreviewInput;
use blockloom_protocol::{EditorMessage, RuntimeMessage};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};

/// Marks a spawned actor and ties it back to its id in the project.
#[derive(Component, Debug, Clone)]
pub struct ActorId(pub String);

/// The plugin components an actor was authored with, so an engine-tier
/// module finds its own data with a query. Plugins never write it back.
#[derive(Component, Debug, Clone, Default)]
pub struct PluginComponents(pub Vec<blockloom_plugin_api::record::PluginRecord>);

impl PluginComponents {
    /// The record of `plugin`'s component type `type_id`, if the actor has one.
    pub fn get(
        &self,
        plugin: &str,
        type_id: &str,
    ) -> Option<&blockloom_plugin_api::record::PluginRecord> {
        self.0
            .iter()
            .find(|r| r.plugin == plugin && r.type_id == type_id)
    }
}

/// One loaded script on one actor, with the path that names it. An actor
/// runs its scripts in list order: `start`, then `event`, then `tick`.
pub struct ActorScript {
    pub path: String,
    pub script: ScriptBackend,
}

/// Which code runs a script: the native library Play builds, or the
/// sandboxed wasm module beside it. Native is preferred for speed; wasm is
/// the fallback (and the opt-in sandbox via `BLOCKLOOM_SCRIPT_BACKEND=wasm`),
/// so a project with only web-built scripts still plays on desktop and any
/// language targeting the three host imports runs untrusted.
pub enum ScriptBackend {
    Native(crate::script::LoadedScript),
    #[cfg(not(target_arch = "wasm32"))]
    Wasm(Box<crate::script_wasm::WasmScript>),
    /// A component-model guest (Python, TypeScript, ...) under wasmtime.
    #[cfg(all(
        feature = "components",
        not(any(target_arch = "wasm32", target_os = "android"))
    ))]
    Component(Box<crate::script_component::ComponentScript>),
}

/// A script path naming a `.wasm` file is already built by its language's own
/// toolchain (a component or a core module), so Play doesn't compile it.
#[cfg(not(target_arch = "wasm32"))]
pub fn is_prebuilt(relative: &str) -> bool {
    relative.to_ascii_lowercase().ends_with(".wasm")
}

/// Whether a script is written in a guest language Play builds through that
/// language's own toolchain into one wasm module (Python, Go, C, ...).
#[cfg(not(target_arch = "wasm32"))]
pub fn is_guest(relative: &str) -> bool {
    blockloom_core::script::lang::Language::of(relative)
        .is_some_and(|language| !language.is_rust() && !language.is_prebuilt())
}

/// Opens a prebuilt `.wasm` script: a component under wasmtime when this
/// build has it, a core module under wasmi.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn load_prebuilt(
    project_dir: &std::path::Path,
    relative: &str,
) -> Result<ScriptBackend, String> {
    let path = if is_guest(relative) {
        blockloom_core::script::lang::guest_wasm_path(project_dir, relative)
    } else {
        blockloom_core::script::source_path(project_dir, relative)
    };
    let bytes = blockloom_core::vfs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    #[cfg(all(feature = "components", not(target_os = "android")))]
    if crate::script_component::is_component(&bytes) {
        return crate::script_component::ComponentScript::load_with(
            &bytes,
            relative,
            Some(project_dir),
        )
        .map(|script| ScriptBackend::Component(Box::new(script)));
    }
    #[cfg(any(not(feature = "components"), target_os = "android"))]
    if bytes.get(6..8) == Some(&[0x01, 0x00]) {
        return Err(format!(
            "{relative} is a WebAssembly component, and this build has no component host"
        ));
    }
    crate::script_wasm::WasmScript::load_bytes(&bytes, relative)
        .map(|script| ScriptBackend::Wasm(Box::new(script)))
}

impl ScriptBackend {
    /// Whether the sandbox is preferred over native speed for this run.
    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
    fn prefers_wasm() -> bool {
        std::env::var("BLOCKLOOM_SCRIPT_BACKEND").is_ok_and(|value| value == "wasm")
    }

    /// Android exports check each native library and sandbox module at build time.
    pub fn is_built(project_dir: &std::path::Path, relative: &str) -> bool {
        #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
        if is_guest(relative) {
            return blockloom_core::script::lang::guest_wasm_path(project_dir, relative).is_file();
        }
        #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
        if is_prebuilt(relative) {
            return project_dir.join(relative).is_file();
        }
        #[cfg(any(target_os = "android", target_arch = "wasm32"))]
        {
            crate::script::LoadedScript::is_built(project_dir, relative)
        }
        #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
        {
            crate::script::LoadedScript::is_built(project_dir, relative)
                || blockloom_core::script::library_path_for(
                    project_dir,
                    relative,
                    Some(blockloom_core::script::WEB_TARGET),
                )
                .is_file()
        }
    }

    /// Opens `relative`'s script, native first (or wasm first under
    /// `BLOCKLOOM_SCRIPT_BACKEND=wasm`), falling back to whichever built
    /// artifact loads. When both fail the primary error is reported, so a
    /// broken native build doesn't surface as a confusing wasm complaint.
    pub fn load(project_dir: &std::path::Path, relative: &str) -> Result<ScriptBackend, String> {
        crate::script::install_host();
        #[cfg(not(target_arch = "wasm32"))]
        if is_prebuilt(relative) || is_guest(relative) {
            return load_prebuilt(project_dir, relative);
        }
        #[cfg(any(target_os = "android", target_arch = "wasm32"))]
        {
            crate::script::LoadedScript::load(project_dir, relative).map(ScriptBackend::Native)
        }
        #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
        {
            if Self::prefers_wasm() {
                match crate::script_wasm::WasmScript::load_file(project_dir, relative) {
                    Ok(script) => Ok(ScriptBackend::Wasm(Box::new(script))),
                    Err(wasm_error) => {
                        match crate::script::LoadedScript::load(project_dir, relative) {
                            Ok(script) => Ok(ScriptBackend::Native(script)),
                            Err(_) => Err(wasm_error),
                        }
                    }
                }
            } else {
                match crate::script::LoadedScript::load(project_dir, relative) {
                    Ok(script) => Ok(ScriptBackend::Native(script)),
                    Err(native_error) => {
                        match crate::script_wasm::WasmScript::load_file(project_dir, relative) {
                            Ok(script) => Ok(ScriptBackend::Wasm(Box::new(script))),
                            Err(_) => Err(native_error),
                        }
                    }
                }
            }
        }
    }

    pub fn start(&self, actor: &str, asked: &mut crate::script::Asked) {
        match self {
            ScriptBackend::Native(script) => script.start(actor, asked),
            #[cfg(not(target_arch = "wasm32"))]
            ScriptBackend::Wasm(script) => script.start(actor, asked),
            #[cfg(all(
                feature = "components",
                not(any(target_arch = "wasm32", target_os = "android"))
            ))]
            ScriptBackend::Component(script) => script.start(actor, asked),
        }
    }

    pub fn tick(&self, actor: &str, asked: &mut crate::script::Asked, dt: f32) {
        match self {
            ScriptBackend::Native(script) => script.tick(actor, asked, dt),
            #[cfg(not(target_arch = "wasm32"))]
            ScriptBackend::Wasm(script) => script.tick(actor, asked, dt),
            #[cfg(all(
                feature = "components",
                not(any(target_arch = "wasm32", target_os = "android"))
            ))]
            ScriptBackend::Component(script) => script.tick(actor, asked, dt),
        }
    }

    pub fn frame(&self, actor: &str, asked: &mut crate::script::Asked, dt: f32) {
        match self {
            ScriptBackend::Native(script) => script.frame(actor, asked, dt),
            #[cfg(not(target_arch = "wasm32"))]
            ScriptBackend::Wasm(script) => script.frame(actor, asked, dt),
            #[cfg(all(
                feature = "components",
                not(any(target_arch = "wasm32", target_os = "android"))
            ))]
            ScriptBackend::Component(script) => script.frame(actor, asked, dt),
        }
    }

    pub fn ui(&self, actor: &str, asked: &mut crate::script::Asked, dt: f32) {
        match self {
            ScriptBackend::Native(script) => script.ui(actor, asked, dt),
            #[cfg(not(target_arch = "wasm32"))]
            ScriptBackend::Wasm(script) => script.ui(actor, asked, dt),
            #[cfg(all(
                feature = "components",
                not(any(target_arch = "wasm32", target_os = "android"))
            ))]
            ScriptBackend::Component(script) => script.ui(actor, asked, dt),
        }
    }

    pub fn stop(&self, actor: &str, asked: &mut crate::script::Asked) {
        match self {
            ScriptBackend::Native(script) => script.stop(actor, asked),
            #[cfg(not(target_arch = "wasm32"))]
            ScriptBackend::Wasm(script) => script.stop(actor, asked),
            #[cfg(all(
                feature = "components",
                not(any(target_arch = "wasm32", target_os = "android"))
            ))]
            ScriptBackend::Component(script) => script.stop(actor, asked),
        }
    }

    pub fn destroy(&self, actor: &str, asked: &mut crate::script::Asked) {
        match self {
            ScriptBackend::Native(script) => script.destroy(actor, asked),
            #[cfg(not(target_arch = "wasm32"))]
            ScriptBackend::Wasm(script) => script.destroy(actor, asked),
            #[cfg(all(
                feature = "components",
                not(any(target_arch = "wasm32", target_os = "android"))
            ))]
            ScriptBackend::Component(script) => script.destroy(actor, asked),
        }
    }

    pub fn event(
        &self,
        actor: &str,
        asked: &mut crate::script::Asked,
        event: &crate::script::ScriptEvent,
    ) {
        match self {
            ScriptBackend::Native(script) => script.event(actor, asked, event),
            #[cfg(not(target_arch = "wasm32"))]
            ScriptBackend::Wasm(script) => script.event(actor, asked, event),
            #[cfg(all(
                feature = "components",
                not(any(target_arch = "wasm32", target_os = "android"))
            ))]
            ScriptBackend::Component(script) => script.event(actor, asked, event),
        }
    }
}

/// The actor's custom components, live. Authored values seed it on every
/// rebuild; `set <field> of <component>` writes here, and the sensing
/// snapshot reads back out, so a run's changes last exactly as long as the
/// run does - like a position, and unlike a variable.
#[derive(Component, Debug, Clone, Default)]
pub struct CustomComponents(pub HashMap<String, HashMap<String, Evaluated>>);

/// A camera component on this actor. Mirrored onto the entity so
/// `set camera to first person` can change it without touching the document.
#[derive(Component, Debug, Clone, Copy)]
pub struct CameraRig(pub CameraAttach);

/// A `glide` in progress: the host interpolates while the script sleeps.
#[derive(Component, Debug, Clone)]
pub struct Gliding {
    pub from: Vec3,
    pub to: Vec3,
    pub elapsed: f32,
    pub duration: f32,
    pub easing: blockloom_core::animation::TweenEasing,
}

/// A `tween size` in progress: like a glide, but over the scale.
#[derive(Component, Debug, Clone)]
pub struct TweeningScale {
    pub from: f32,
    pub to: f32,
    pub elapsed: f32,
    pub duration: f32,
    pub easing: blockloom_core::animation::TweenEasing,
}

/// A `tween rotation` in progress: one axis, eased.
#[derive(Component, Debug, Clone)]
pub struct TweeningRotation {
    pub axis: blockloom_core::scene::Axis,
    pub from: f32,
    pub to: f32,
    pub elapsed: f32,
    pub duration: f32,
    pub easing: blockloom_core::animation::TweenEasing,
}

/// A `tween color` in progress: from tint to tint, eased. `from` fills in on
/// the first step from whatever is showing, so a retarget eases out of the
/// live color rather than snapping back to the authored one.
#[derive(Component, Debug, Clone)]
pub struct TweeningColor {
    pub from: Option<Color>,
    pub to: Color,
    pub elapsed: f32,
    pub duration: f32,
    pub easing: blockloom_core::animation::TweenEasing,
}

/// The animation player: which clip is showing, in which state, and how far
/// in. Clips are authored on the `Animation` component; this is the live
/// cursor over them, stepped on the fixed tick (`anim2d::step_animations`).
/// A `Once` clip at its end fires `when animation ends` once.
#[derive(Component, Debug, Clone, Default)]
pub struct AnimationPlayer {
    pub clip: String,
    /// The state playing the clip, or empty for a bare clip.
    pub state: String,
    pub elapsed: f32,
    pub speed: f32,
    pub playing: bool,
    pub ended_fired: bool,
    /// The last step markers were counted to; `None` right after a start.
    pub last_step: Option<u64>,
    /// The 1-based frame showing, which `current frame` reads.
    pub frame: usize,
    /// The state hands the clip's motion to the actor.
    pub root_motion: bool,
    /// The clip being crossfaded out of, if any.
    pub fade: Option<AnimationFade>,
    /// Triggers fired this tick, for the state machine.
    pub triggers: Vec<String>,
    /// A blend state's clips and their shares; empty plays `clip` alone.
    pub blend: Vec<(String, f32)>,
    /// How far through a blend state's shared cycle, in cycles.
    pub phase: f32,
    /// The length of one blended cycle, in seconds.
    pub cycle: f32,
    /// Blend clips on their own clock rather than the cycle, such as an
    /// idle under a strided walk.
    pub free: Vec<String>,
    /// The blend's footfall schedule, warping each synced clip's time.
    pub sync: Option<blockloom_core::animation::BlendSync>,
}

/// The previous clip, still advancing while it fades out.
#[derive(Debug, Clone, Default)]
pub struct AnimationFade {
    pub clip: String,
    pub elapsed: f32,
    pub speed: f32,
    pub left: f32,
    pub total: f32,
    /// The blend it was showing, held as it was, and that blend's cycle.
    pub blend: Vec<(String, f32)>,
    pub free: Vec<String>,
    pub sync: Option<blockloom_core::animation::BlendSync>,
    pub phase: f32,
    pub cycle: f32,
}

/// The pose an actor settled at the end of a fixed step - physically, or from
/// that step's own effects. The renderer lerps between this and [`PrevPose`]
/// to smooth the gaps between fixed steps.
#[derive(Component, Debug, Clone)]
pub struct PhysicsPose(pub Transform);

/// The pose one fixed step older than [`PhysicsPose`].
#[derive(Component, Debug, Clone)]
pub struct PrevPose(pub Transform);

/// Effects produced by this frame's VM tick, waiting to be applied.
#[derive(Resource, Default)]
pub struct PendingEffects(pub Vec<blockloom_core::vm::Effect>);

/// Which dimension this process was started for. The editor restarts the
/// runtime when a project switches mode, so it never changes here.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dimension(pub Mode);

/// The open scene's settings and the project folder, as a plain resource
/// rather than through the main-thread `Engine`, so a system that only reads
/// them can run in parallel. Republished whenever the world's copy of the
/// document changes (`Engine::publish_document`).
#[derive(Resource, Default, Clone)]
pub struct SceneDocument {
    pub allow_finishes: bool,
    pub world: std::sync::Arc<blockloom_core::scene::World>,
    pub settings: std::sync::Arc<blockloom_core::settings::GameSettings>,
    pub dir: Option<PathBuf>,
    /// The project's plugin resources (one record per plugin resource type).
    pub plugin_resources: std::sync::Arc<Vec<blockloom_plugin_api::record::PluginRecord>>,
}

impl SceneDocument {
    /// `plugin`'s resource of type `type_id`, if the project has one.
    pub fn plugin_resource(
        &self,
        plugin: &str,
        type_id: &str,
    ) -> Option<&blockloom_plugin_api::record::PluginRecord> {
        self.plugin_resources
            .iter()
            .find(|r| r.plugin == plugin && r.type_id == type_id)
    }
}

/// See [`Engine::cast_stamp`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CastStamp {
    maps: [u64; 4],
    document: u64,
    actors: (usize, usize),
}

/// The first two ids of each lower-cased name, while the cast stays as it was.
#[derive(Default)]
struct Names {
    stamp: CastStamp,
    asked: u32,
    first: HashMap<String, Vec<String>>,
}

pub struct Engine {
    pub lan: crate::lan::Session,
    pub incoming: Receiver<EditorMessage>,
    /// A built game's own end of that channel. There is no editor to send it
    /// Load and Start, so it sends them to itself and holds the sender for as
    /// long as it runs - dropping it would read as the editor hanging up.
    pub link: Option<Sender<EditorMessage>>,
    pub project: Project,
    /// The project as it was authored, while a run plays one that grew a new
    /// world (see `worldgen`).
    pub authored: Option<Box<Project>>,
    /// The seeds the run's new worlds grow from, by the generator's actor.
    pub world_seeds: std::collections::BTreeMap<String, i64>,
    pub vm: Vm,
    pub variables: Variables,
    pub lists: Lists,
    pub dicts: Dicts,
    /// Per-player values for this project's explicitly saved variables.
    pub save_data: SaveData,
    pub save_path: PathBuf,
    /// Keep a failed load read-only until a slot loads successfully.
    pub save_read_failed: bool,
    /// Which save slot this run writes to, by normalized name. A slot name
    /// doubles as a profile name, so "Slot 1" and a player name are the
    /// same file either way.
    pub save_slot: String,
    /// Active save branch for Workbench variations (`None` = author saves).
    pub save_branch: Option<String>,
    /// Monotonic counter bumped whenever save data reloads or switches slot/branch.
    pub save_serial: u64,
    /// Every slot with a file on disk, refreshed when a slot is switched
    /// or deleted rather than listed every tick.
    pub save_slots: Vec<String>,
    /// The language this run speaks, lowercased. What `text for key`
    /// answers in; moved by `set language to`.
    pub language: String,
    /// A built game's native block program. Editor Play keeps using the VM so
    /// what is being edited always runs immediately.
    pub logic: Option<crate::logic::LoadedLogic>,
    /// The plugin code the editor asked this run to host.
    pub plugins: crate::plugins::PluginHost,
    /// Actor id -> its entity, for as long as the world stands.
    pub entities: Watched<Entity>,
    pub running: bool,
    /// False in a client of an integrated server: the server runs the blocks
    /// and physics, and events this world sees go to it instead.
    pub authority: bool,
    /// This world left its integrated server to play a run with world
    /// plugins itself (`server::plugins_play_here`); it follows one again
    /// once the loadout is empty.
    pub plugins_here: bool,
    /// Events a client saw since it last told its server.
    pub forwarded: Vec<blockloom_core::vm::Event>,
    /// A client's run began: its server presses the green flag next.
    pub start_server: bool,
    /// Start the run over next frame: this world just joined or left a
    /// LAN game.
    pub restart: bool,
    pub paused: bool,
    /// Play was pressed and the run begins once the world is warm (see
    /// `streaming::warm_up`). Reads as running to the editor.
    pub starting: bool,
    /// Whether a Start waits for the world to warm up. Set by `add_world`,
    /// so a bare test world starts on the spot.
    pub prewarm: bool,
    /// Whether the game window actually holds OS focus, from `WindowFocused`
    /// events only. Bevy's `Window::focused` defaults to true and winit only
    /// reports changes, so a window opened behind the editor would read
    /// focused forever without this - and raw device input would drive a game
    /// whose cursor sits in another window.
    pub window_focused: bool,
    /// Whether a `lock mouse` block wants the pointer grabbed right now.
    /// Kept apart from the window's own options because the backend only
    /// attempts the grab on change: a request that lands before the window is
    /// focused degrades to confined-or-nothing, so the runtime re-asserts
    /// from this flag until the real lock sticks.
    pub wants_cursor_locked: bool,
    /// A look camera has already asked for the pointer this run.
    pub look_lock_offered: bool,
    /// `Time::elapsed_secs` when the current pause began, if paused. Used to
    /// keep the `timer` reporter frozen while paused.
    pub pause_began: Option<f64>,
    /// `Time::elapsed_secs_f64` when the green flag was pressed.
    pub started_at: f64,
    /// `Time<Real>` seconds when the green flag was pressed. The wall clock a
    /// UI strand sleeps against counts from here and never pauses or scales.
    pub wall_started_at: f64,
    /// Who is touching whom, from collision messages, by actor id.
    pub touching: IdMap<std::sync::Arc<HashSet<String>>>,
    /// Every collider pair that touches, with the events they made.
    pub contacts: blockloom_core::physics::ContactTracker,
    pub contact_pairs: crate::contacts::Pairs,
    /// Whether a block hears `Stay`, and the document that was read from.
    pub stays_heard: Option<((u64, usize, usize), bool)>,
    /// Fixed ticks the contact tracker has closed this run.
    pub contact_ticks: u64,
    /// Motor problems already logged this run.
    pub motor_warned: std::collections::HashSet<String>,
    /// Actors whose collision filter changed since the last tick closed, so an
    /// Exit it causes says why.
    pub filter_touched: HashSet<String>,
    /// The current speech bubble for each actor. A later `say` replaces the
    /// earlier one, and an empty `say` clears it.
    pub speech: HashMap<String, String>,
    /// When the next status report is due, in elapsed seconds.
    pub next_report: f64,
    /// Set when the world needs rebuilding from `project` before the next tick.
    pub rebuild: bool,
    /// Authored actors an edit replaced, added or removed, respawned on their
    /// own while nothing runs (`world::respawn_actors`).
    pub respawn: Vec<String>,
    /// The open project's folder, which is where its assets and its built
    /// script libraries are. `None` until the editor says.
    pub project_dir: Option<PathBuf>,
    /// Makes collision shapes from model files that have none yet, as a trial
    /// outside the editor has to. A shipped game only reads what it came with.
    pub cooks: bool,
    /// Each actor's loaded scripts, by actor id, in component order. Reopened
    /// on every rebuild, so a script edited and rebuilt between runs takes
    /// effect on the next Play.
    pub scripts: HashMap<String, Vec<ActorScript>>,
    /// Smoothed milliseconds per script path, for the profiler's `script/*`
    /// rows. Timed around each entry's callbacks so one heavy file stands
    /// out from a busy project.
    pub script_times: HashMap<String, f64>,
    /// Which scripts have had their `start` called, by actor and path. Per
    /// script rather than one flag for the run, since a clone made half way
    /// through still needs its own.
    pub scripts_started: HashSet<(String, String)>,
    /// Events fired since scripts last ran, for their `event` entry points.
    pub script_events: Vec<blockloom_core::vm::Event>,
    /// The active scene's game systems, in list order.
    pub systems: Vec<crate::systems::RunningSystem>,
    /// Events for the systems' next tick, stamped with the tick they fired in.
    pub system_inbox: Vec<(u64, blockloom_core::vm::Event)>,
    /// More events fired than the inbox holds; reported once.
    pub system_inbox_full: bool,
    /// Fixed ticks the systems have run this scene.
    pub system_tick: u64,
    /// Interface animations asked for since the last frame: (name, play or stop).
    pub ui_animations: Vec<(String, bool)>,
    /// Set when the sensor snapshot was last filled outside a run, so the
    /// next tick reads every actor again.
    pub senses_stale: std::cell::Cell<bool>,
    /// Moved by whatever edits `project` in place.
    pub document: u64,
    /// Which components each actor is carrying right now. Seeded from the
    /// project on every rebuild and moved by `attach`/`detach`, so it - not
    /// the document - is what a mid-run question about a component answers.
    pub attached: crate::attached::Attached,
    /// Actors the run made that the document never had: clones, and actors a
    /// `create actor` block conjured. Looked up before the project, so the
    /// rest of the runtime asks one question to find any actor at all.
    pub spawned: Watched<Actor>,
    /// Those of them the host put together by itself, like the parts of a
    /// creature, and the solid each is to a world that follows this one.
    pub arrived: HashMap<String, ColliderShape>,
    /// Authored actors as `set property` left them this run, looked up
    /// before the document. Cleared on every rebuild.
    live: Watched<Actor>,
    /// Each actor's components as the run has them, shared with the sensor
    /// snapshot so `property of` reads without a copy per frame.
    specs: std::cell::RefCell<IdMap<std::sync::Arc<blockloom_core::sense::ActorSpec>>>,
    /// Where `project.actors` last held each id looked up. Checked against the
    /// actor found there, so a stale slot is a miss, never a wrong answer.
    actor_slots: std::cell::RefCell<IdMap<usize>>,
    /// Actors by name, for [`Engine::first_named`].
    names: std::cell::RefCell<Names>,
    /// Clone id -> the authored actor it was copied from. Only clones are in
    /// here, which is what "am I a clone?" reads.
    pub clones: Watched<String>,
    /// Child actor id -> the actor it hangs off. Seeded from every `Parent`
    /// component on a rebuild and moved by `set my parent to` after that.
    pub parents: Watched<String>,
    /// Actor id -> the last actor or clone it made, for "the actor I made".
    pub last_created: Watched<String>,
    /// Set once on Mali GPUs: their driver holds per-shadow-view memory to
    /// OOM, so point and spot lights never get shadow maps there. Latched
    /// by `lights::sync_lights`; the sun keeps its own maps.
    pub no_point_shadow_maps: bool,
    /// The live weather blend: what the air is right now and where it is
    /// going. Stepped on the fixed tick; `blend weather to` moves it.
    pub weather: blockloom_core::director::WeatherState,
    /// Erosion previews the editor asked for, by terrain actor.
    pub terrain_previews: Vec<(String, Option<blockloom_core::terrain::sculpt::Erosion>)>,
    /// Dynamic actors a walk verb (`move`, `change position`) drove this
    /// tick. A walk sets an absolute velocity, so when a driven actor goes
    /// quiet the dimension pass brakes it - otherwise the last written
    /// speed glides on for seconds. Only ever walk-driven actors are in
    /// here, so solver-driven things (a ball off a collision, an impulse)
    /// keep their inertia.
    pub driven: HashSet<String>,
    /// Live collision filter per actor: (layer, mask, trigger). Seeded from
    /// the document on every rebuild and moved by the `set trigger` /
    /// `set collision` blocks, so queries read this run's values rather than
    /// the authored ones.
    pub physics_filter: Watched<(u8, u8, bool)>,
    /// Whether each action was held last frame, by lowercase name. What
    /// turns a held action into a one-frame `pressed`/`released`.
    pub prev_action_held: HashMap<String, bool>,
    /// Input events forwarded from the embedded preview, drained once a
    /// frame by the preview systems.
    pub preview_inputs: Vec<PreviewInput>,
    /// A single fixed tick to run while paused, then re-pause. What the
    /// editor's step button asks for.
    pub pause_after_tick: bool,
    /// What the editor wants to hear about the blocks, kept for the next
    /// integrated server this world starts.
    pub block_watch: blockloom_protocol::BlockWatch,
    /// What the editor looks at in the living world.
    pub living_watch: blockloom_protocol::LivingWatch,
    /// The machine the editor has open, and its lines.
    pub machine_watch: blockloom_protocol::MachineWatch,
    pub planet_watch: blockloom_protocol::PlanetWatch,
    pub system_watch: blockloom_core::celestial::view::Watch,
    /// Actors on their way from one body's scene to another's.
    pub crossing: Option<crate::planet::cross::Handover>,
    /// What the editor asked of the star system since the last step.
    pub system_asks: Vec<blockloom_core::celestial::view::Ask>,
    /// The editor asked for a new living world.
    pub living_restart: bool,
    /// The scene open in the editor before Play started switching scenes.
    pub play_origin: Option<String>,
    /// A `switch scene to` waiting to unload the current scene and load the
    /// next: `(scene name as the block spelled it, transition, ticks left)`.
    /// Set when the effect lands, drained after the outgoing scene's `when
    /// scene ends` strands have had a tick to run. A named transition covers
    /// the outgoing scene on the wall clock first (see `transition`); the
    /// swap waits for cover.
    pub pending_scene: Option<(String, String, u8)>,
    /// Fire the incoming scene's events only once its actors exist.
    pub scene_start_pending: bool,
    /// Bumped when a switch request is accepted, so a server can tell its
    /// client to start the same transition.
    pub scene_serial: u64,
    /// The transition name of the latest accepted switch request.
    pub scene_transition: String,
    /// A server client's own script requests, forwarded in its next input.
    pub client_scene_switches: Vec<(String, String)>,
    /// How long a due switch has waited on the veil, and whether the stuck
    /// warning has already gone out.
    pub scene_switch_wait: f32,
    pub scene_switch_warned: bool,
    /// Set by a scene switch: the interface recomposes for the new scene's screens.
    pub interface_stale: bool,
    /// The interface the run draws: the scene's own plus its screens and the game's.
    pub interface: blockloom_core::ui::UiDocument,
    /// The wall-clock veil over a scene switch. Started by the fixed step
    /// alongside `pending_scene`, drawn by `transition::drive_veil`.
    pub veil: crate::transition::SceneVeil,
    /// Survivor ids carried across the last scene switch: authored or spawned
    /// actors with `Persist` that the next rebuild must spawn alongside the
    /// new scene instead of dropping with the old one. Set by the switch,
    /// consumed by the rebuild, then cleared - the actors themselves live in
    /// `spawned` from then on.
    pub survivor_keep: std::collections::HashSet<String>,
}

/// Inserts an engine with its `SceneDocument`, as `add_simulation` does.
pub trait InsertEngine {
    fn insert_engine(&mut self, engine: Engine) -> &mut Self;
}

impl InsertEngine for App {
    fn insert_engine(&mut self, engine: Engine) -> &mut Self {
        self.insert_resource(engine.document());
        self.insert_non_send(engine)
    }
}

impl InsertEngine for World {
    fn insert_engine(&mut self, engine: Engine) -> &mut Self {
        self.insert_resource(engine.document());
        self.insert_non_send(engine);
        self
    }
}

impl Engine {
    /// The open scene's settings as a `SceneDocument`.
    pub fn document(&self) -> SceneDocument {
        SceneDocument {
            allow_finishes: crate::finish::enabled(&self.project),
            world: std::sync::Arc::new(self.project.world.clone()),
            settings: std::sync::Arc::new(self.project.settings.clone()),
            dir: self.project_dir.clone(),
            plugin_resources: std::sync::Arc::new(self.project.plugin_resources.clone()),
        }
    }

    pub fn new(incoming: Receiver<EditorMessage>, mode: Mode) -> Self {
        crate::script::install_host();
        let variables = Variables::default();
        let lists = Lists::default();
        let dicts = Dicts::default();
        Self {
            #[allow(clippy::default_constructed_unit_structs)]
            lan: crate::lan::Session::default(),
            incoming,
            link: None,
            project: Project::starter("Untitled", mode),
            vm: Vm::with_stores(variables.clone(), lists.clone(), dicts.clone()),
            variables,
            lists,
            dicts,
            save_data: SaveData::default(),
            save_path: PathBuf::new(),
            save_read_failed: false,
            save_slot: blockloom_core::save::DEFAULT_SLOT.to_string(),
            save_branch: None,
            save_serial: 0,
            save_slots: Vec::new(),
            language: blockloom_core::locale::DEFAULT_LANGUAGE.to_string(),
            logic: None,
            plugins: Default::default(),
            entities: Default::default(),
            running: false,
            authority: true,
            forwarded: Vec::new(),
            start_server: false,
            authored: None,
            world_seeds: Default::default(),
            restart: false,
            paused: false,
            window_focused: false,
            wants_cursor_locked: false,
            look_lock_offered: false,
            pause_began: None,
            started_at: 0.0,
            wall_started_at: 0.0,
            touching: Default::default(),
            contacts: Default::default(),
            contact_pairs: Default::default(),
            stays_heard: None,
            contact_ticks: 0,
            motor_warned: Default::default(),
            filter_touched: HashSet::new(),
            speech: HashMap::new(),
            next_report: 0.0,
            rebuild: true,
            respawn: Vec::new(),
            starting: false,
            prewarm: false,
            project_dir: None,
            cooks: false,
            scripts: HashMap::new(),
            scripts_started: HashSet::new(),
            script_events: Vec::new(),
            systems: Vec::new(),
            system_inbox: Vec::new(),
            system_inbox_full: false,
            system_tick: 0,
            ui_animations: Vec::new(),
            // Smoothed milliseconds per script path, for the profiler's
            // `script/*` rows. Timed around each entry's callbacks so one
            // heavy file stands out from a busy project.
            script_times: HashMap::new(),
            senses_stale: Default::default(),
            document: 0,
            attached: Default::default(),
            spawned: Default::default(),
            arrived: Default::default(),
            live: Default::default(),
            specs: Default::default(),
            clones: Default::default(),
            parents: Default::default(),
            no_point_shadow_maps: false,
            weather: Default::default(),
            terrain_previews: Vec::new(),
            last_created: Default::default(),
            driven: HashSet::new(),
            physics_filter: Default::default(),
            prev_action_held: HashMap::new(),
            preview_inputs: Vec::new(),
            pause_after_tick: false,
            play_origin: None,
            block_watch: Default::default(),
            living_watch: Default::default(),
            machine_watch: Default::default(),
            planet_watch: Default::default(),
            system_watch: Default::default(),
            system_asks: Vec::new(),
            crossing: None,
            living_restart: false,
            pending_scene: None,
            scene_start_pending: false,
            scene_serial: 0,
            scene_transition: String::new(),
            client_scene_switches: Vec::new(),
            plugins_here: false,
            scene_switch_wait: 0.0,
            scene_switch_warned: false,
            interface_stale: false,
            interface: Default::default(),
            veil: crate::transition::SceneVeil::default(),
            survivor_keep: Default::default(),
            actor_slots: Default::default(),
            names: Default::default(),
        }
    }

    /// Any actor in the running world: one the run made first, then one the
    /// document authored. Everything that needs an actor's authored shape,
    /// physics or components goes through here, so a clone answers the same
    /// questions the actor it was copied from does.
    pub fn actor(&self, id: &str) -> Option<&Actor> {
        self.live
            .get(id)
            .or_else(|| self.spawned.get(id))
            .or_else(|| self.authored(id))
    }

    /// Replaces an actor's run copy after a property write: a run-made one
    /// in place, an authored one in the overlay the document stays under.
    pub fn set_live(&mut self, actor: Actor) {
        self.specs.borrow_mut().remove(&actor.id);
        if let Some(spawned) = self.spawned.get_mut(&actor.id) {
            *spawned = actor;
        } else {
            self.live.insert(actor.id.clone(), actor);
        }
    }

    /// Whose answers may differ from the last call's, by every map an actor's
    /// snapshot is made from. `touching` is kept apart: it moves every tick
    /// in a world full of physics, and only one field reads it.
    pub fn take_dirt(&mut self) -> Dirt {
        let mut dirt = Dirt::none();
        for each in [
            &mut self.entities.dirt,
            &mut self.clones.dirt,
            &mut self.parents.dirt,
            &mut self.last_created.dirt,
            &mut self.physics_filter.dirt,
            &mut self.spawned.dirt,
            &mut self.live.dirt,
            self.attached.dirt(),
        ] {
            each.take(&mut dirt);
        }
        dirt
    }

    /// Moves whenever which actors there are, what they hold or what they
    /// look like may have changed. Where they stand is not part of it.
    pub fn cast_stamp(&self) -> CastStamp {
        let actors = &self.project.actors;
        CastStamp {
            maps: [
                self.entities.dirt.stamp,
                self.spawned.dirt.stamp,
                self.live.dirt.stamp,
                self.attached.stamp(),
            ],
            document: self.document,
            actors: (actors.as_ptr() as usize, actors.len()),
        }
    }

    /// Actors this run made or rewrote, over the ones the document holds.
    pub fn run_actors(&self) -> impl Iterator<Item = &Actor> {
        self.spawned.values().chain(self.live.values())
    }

    /// Forgets every property write, as a rebuild does.
    pub fn clear_live(&mut self) {
        self.live.clear();
        self.specs.borrow_mut().clear();
    }

    /// Retiring an ID also retires the actor's cached component snapshot.
    pub(crate) fn forget_live_actor(&mut self, id: &str) {
        self.spawned.remove(id);
        self.arrived.remove(id);
        self.live.remove(id);
        self.specs.get_mut().remove(id);
    }

    /// The components the sensor snapshot shares for `id`, made once per
    /// actor per rebuild or write.
    pub fn spec_of(&self, id: &str) -> Option<std::sync::Arc<blockloom_core::sense::ActorSpec>> {
        if let Some(spec) = self.specs.borrow().get(id) {
            return Some(spec.clone());
        }
        let spec = std::sync::Arc::new(blockloom_core::sense::ActorSpec::new(
            self.actor(id)?.components.clone(),
        ));
        self.specs.borrow_mut().insert(id.to_string(), spec.clone());
        Some(spec)
    }

    /// An authored actor by id. The document keeps actors in a list, so each
    /// hit is remembered by position; every frame asks about every actor.
    fn authored(&self, id: &str) -> Option<&Actor> {
        let actors = &self.project.actors;
        let mut slots = self.actor_slots.borrow_mut();
        if let Some(actor) = slots.get(id).and_then(|&i| actors.get(i))
            && actor.id == id
        {
            return Some(actor);
        }
        let found = actors.iter().position(|actor| actor.id == id)?;
        // Ids that left the document would pile up over a long run.
        if slots.len() > actors.len() * 2 + 64 {
            slots.clear();
        }
        slots.insert(id.to_string(), found);
        actors.get(found)
    }

    /// The first actor in id order, other than `except`, that is called
    /// `name` in any case.
    pub fn first_named(&self, name: &str, except: &str) -> Option<String> {
        let mut names = self.names.borrow_mut();
        let stamp = self.cast_stamp();
        if names.stamp != stamp {
            *names = Names { stamp, ..default() };
        }
        names.asked += 1;
        let ids = || {
            self.entities
                .keys()
                .filter_map(|id| Some((id, self.actor(id)?)))
        };
        // One question is cheaper walked than indexed.
        if names.asked <= 2 {
            return ids()
                .filter(|(id, actor)| *id != except && actor.name.eq_ignore_ascii_case(name))
                .map(|(id, _)| id)
                .min()
                .cloned();
        }
        if names.first.is_empty() {
            let mut sorted: Vec<_> = ids().collect();
            sorted.sort_unstable_by_key(|(id, _)| *id);
            for (id, actor) in sorted {
                let firsts = names
                    .first
                    .entry(actor.name.to_ascii_lowercase())
                    .or_default();
                // Two answer for everyone: the second is for the first itself.
                if firsts.len() < 2 {
                    firsts.push(id.clone());
                }
            }
        }
        names
            .first
            .get(&name.to_ascii_lowercase())?
            .iter()
            .find(|id| *id != except)
            .cloned()
    }

    /// The per-axis stretch an actor was authored with, which no block moves.
    pub fn stretch_of(&self, id: &str) -> [f32; 3] {
        self.actor(id)
            .map_or([1.0; 3], |actor| actor.placement().stretch)
    }

    /// Every actor in the world, authored and made, by id.
    pub fn actor_ids(&self) -> impl Iterator<Item = &String> {
        self.entities.keys()
    }

    /// Whether hanging `child` off `parent` would make a loop - following
    /// `parent` upwards eventually arrives back at `child`.
    pub fn would_loop(&self, child: &str, parent: &str) -> bool {
        blockloom_core::project::reaches(&self.parents, parent, child)
    }

    /// Everything `actor` hangs off, the nearest first.
    pub fn parents_of(&self, actor: &str) -> impl Iterator<Item = &str> {
        let up = |id: &str| self.parents.get(id).map(String::as_str);
        // The map can't be deeper than it is long, so a loop ends as well.
        std::iter::successors(up(actor), move |id| up(id)).take(self.parents.len())
    }

    /// Whether `actor` is carrying `component` at this moment in the run.
    pub fn has_component(&self, actor: &str, component: &str) -> bool {
        self.attached.holds(actor, component)
    }

    /// This run's collision filter for `actor`: live overrides first, then
    /// what the document authored. Always clamped, so a stray value can't
    /// shift a bit out of the mask.
    pub fn filter_of(&self, id: &str) -> (u8, u8, bool) {
        self.filter_for(id, self.actor(id))
    }

    /// `filter_of` for a caller that already holds the actor.
    pub fn filter_for(&self, id: &str, actor: Option<&Actor>) -> (u8, u8, bool) {
        if let Some(filter) = self.physics_filter.get(id) {
            return *filter;
        }
        match actor {
            Some(actor) => {
                let physics = actor.physics();
                (physics.layer(), physics.collision_mask, physics.trigger)
            }
            None => (1, 0xFF, false),
        }
    }

    /// Records a mid-run filter change, keeping the two halves the effect
    /// didn't name.
    pub fn set_filter(
        &mut self,
        id: &str,
        layer: Option<u8>,
        mask: Option<u8>,
        trigger: Option<bool>,
    ) {
        let (old_layer, old_mask, old_trigger) = self.filter_of(id);
        self.filter_touched.insert(id.to_string());
        self.physics_filter.insert(
            id.to_string(),
            (
                layer.unwrap_or(old_layer).clamp(1, 8),
                mask.unwrap_or(old_mask),
                trigger.unwrap_or(old_trigger),
            ),
        );
    }

    /// Clears every held-action edge, so a fresh Play starts from scratch.
    pub fn reset_input_run(&mut self) {
        self.prev_action_held.clear();
    }

    /// Seconds since the green flag, which is what the `timer` reporter reads.
    /// Frozen while paused, so resuming doesn't jump the timer forward.
    pub fn run_time(&self, now: f64) -> f64 {
        let end = match self.pause_began {
            Some(began) => began.min(now),
            None => now,
        };
        (end - self.started_at).max(0.0)
    }

    /// Seconds of real time since the green flag: unaffected by pause, game
    /// speed and a stalled frame, and what a UI strand's `wait` counts.
    pub fn wall_time(&self, real_now: f64) -> f64 {
        (real_now - self.wall_started_at).max(0.0)
    }

    pub fn actor_id_of(&self, entity: Entity) -> Option<&str> {
        self.entities
            .iter()
            .find(|(_, candidate)| **candidate == entity)
            .map(|(id, _)| id.as_str())
    }

    /// Update local speech bubbles and forward output to the editor.
    pub(crate) fn report_output(&mut self, effect: &Effect) {
        match effect {
            Effect::Say { actor, text } => {
                self.note_say(actor, text);
                crate::bridge::send(&RuntimeMessage::Say {
                    actor: actor.clone(),
                    text: text.clone(),
                });
            }
            Effect::Error { actor, message } => crate::bridge::send(&RuntimeMessage::Error {
                actor: actor.clone(),
                message: message.clone(),
            }),
            _ => {}
        }
    }

    pub fn note_say(&mut self, actor: &str, text: &str) {
        if text.is_empty() {
            self.speech.remove(actor);
        } else {
            self.speech.insert(actor.to_string(), text.to_string());
        }
    }

    /// An id for an actor the host is making itself, distinct from anything
    /// the VM or a compiled program mints.
    pub fn new_actor_id(&mut self) -> String {
        self.vm.new_host_actor_id()
    }

    /// Runs the actions a widget was authored with for `event`, if it is a
    /// click or a change.
    fn run_widget_actions(&mut self, event: &blockloom_core::vm::Event) {
        use blockloom_core::ui::{UiDo, UiEventKind};
        use blockloom_core::vm::Event;
        let (id, kind, changed) = match event {
            Event::UiClicked { id } => (id, UiEventKind::Click, None),
            Event::UiChanged { id, value } => (id, UiEventKind::Change, Some(value)),
            _ => return,
        };
        let Some(widget) = self.interface.widgets.iter().find(|w| &w.element.id == id) else {
            return;
        };
        let actions: Vec<UiDo> = widget
            .actions
            .iter()
            .filter(|a| a.on == kind)
            .map(|a| a.run.clone())
            .collect();
        for run in actions {
            match run {
                UiDo::Broadcast { message } => {
                    self.fire(Event::Message(message.trim().to_string()));
                }
                UiDo::PlayAnimation { name } => self.ui_animations.push((name, true)),
                UiDo::StopAnimation { name } => self.ui_animations.push((name, false)),
                UiDo::SetVariable { actor, name, value } => {
                    let value = match (value.trim(), changed) {
                        ("$value", Some(v)) => v.clone(),
                        (text, _) => match text.parse::<f64>() {
                            Ok(n) => Evaluated::Number(n),
                            Err(_) => Evaluated::Text(value.clone()),
                        },
                    };
                    self.variables.write(&actor, &name, value);
                }
            }
        }
    }

    pub fn fire(&mut self, event: blockloom_core::vm::Event) {
        if !self.authority {
            if self.running && self.forwarded.len() < 1024 {
                self.forwarded.push(event);
            }
            return;
        }
        self.run_widget_actions(&event);
        // Queued even while paused: the fixed `tick` skips paused steps, but
        // the per-frame `ui` entry point drains these so menus answer while
        // the world is frozen, the way UI strands do.
        if self.running && !self.scripts.is_empty() {
            self.script_events.push(event.clone());
        }
        crate::systems::queue(self, &event);
        if let Some(logic) = &mut self.logic {
            logic.fire(event, &self.project);
        } else {
            self.vm.fire(event);
        }
    }

    pub fn stop_program(&mut self) {
        self.vm.stop_all();
        if let Some(logic) = &mut self.logic {
            logic.reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_finds_the_first_actor_by_id_however_often_it_is_asked() {
        let (_sender, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::ThreeD);
        let add = |engine: &mut Engine, id: &str, name: &str| {
            let look = blockloom_core::scene::Visual::Rect {
                color: "#FFFFFF".into(),
                size: [1.0; 2],
            };
            let mut actor = Actor::new(name, look);
            actor.id = id.into();
            engine.set_live(actor);
            engine.entities.insert(id.into(), Entity::PLACEHOLDER);
        };
        add(&mut engine, "c", "Enemy");
        add(&mut engine, "b", "enemy");
        add(&mut engine, "d", "Hero");
        // Walked at first, then answered from the index.
        for _ in 0..5 {
            assert_eq!(engine.first_named("ENEMY", "").as_deref(), Some("b"));
            assert_eq!(engine.first_named("enemy", "b").as_deref(), Some("c"));
            assert_eq!(engine.first_named("hero", "d"), None);
        }
        add(&mut engine, "a", "Enemy");
        for _ in 0..5 {
            assert_eq!(engine.first_named("enemy", "").as_deref(), Some("a"));
        }
        engine.entities.remove("a");
        for _ in 0..5 {
            assert_eq!(engine.first_named("enemy", "").as_deref(), Some("b"));
        }
    }

    #[test]
    fn authored_widget_actions_broadcast_and_write_variables() {
        use blockloom_core::ui::{UiAction, UiDo, UiEventKind, UiWidget};
        use blockloom_core::vm::Event;
        let (_sender, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::TwoD);
        let mut slider = UiWidget::default();
        slider.element.id = "volume".into();
        slider.actions = vec![
            UiAction {
                on: UiEventKind::Change,
                run: UiDo::SetVariable {
                    actor: String::new(),
                    name: "level".into(),
                    value: "$value".into(),
                },
            },
            UiAction {
                on: UiEventKind::Click,
                run: UiDo::Broadcast {
                    message: "open".into(),
                },
            },
        ];
        engine.interface.widgets.push(slider);
        engine.fire(Event::UiChanged {
            id: "volume".into(),
            value: Evaluated::Number(7.0),
        });
        assert_eq!(engine.variables.read("", "level"), Evaluated::Number(7.0));
        // A click runs only the click handler; nothing else is written.
        engine.fire(Event::UiClicked {
            id: "volume".into(),
        });
        assert_eq!(engine.variables.read("", "level"), Evaluated::Number(7.0));
    }

    #[test]
    fn a_screen_widgets_actions_run_too() {
        use blockloom_core::ui::{UiAction, UiDo, UiEventKind, UiWidget};
        use blockloom_core::value::Evaluated;
        use blockloom_core::vm::Event;
        let (_sender, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::TwoD);
        let mut button = UiWidget::default();
        button.element.id = "pause/resume".into();
        button.actions = vec![UiAction {
            on: UiEventKind::Click,
            run: UiDo::SetVariable {
                actor: String::new(),
                name: "paused".into(),
                value: "0".into(),
            },
        }];
        engine.interface.widgets.push(button);
        engine.fire(Event::UiClicked {
            id: "pause/resume".into(),
        });
        assert_eq!(engine.variables.read("", "paused"), Evaluated::Number(0.0));
    }

    #[test]
    fn say_replaces_and_empty_say_clears_an_actors_bubble() {
        let (_sender, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::TwoD);

        engine.note_say("player", "Hello");
        engine.note_say("player", "Still here");
        assert_eq!(
            engine.speech.get("player").map(String::as_str),
            Some("Still here")
        );

        engine.note_say("player", "");
        assert!(!engine.speech.contains_key("player"));
    }

    /// A runnable wasm artifact with no behavior: the imports, memory and
    /// entry points are the contract, not what the module does.
    #[cfg(not(target_arch = "wasm32"))]
    fn quiet_wasm() -> Vec<u8> {
        let abi = blockloom_core::script::abi::ABI_VERSION;
        wat::parse_str(format!(
            r#"(module
  (import "blockloom" "read_number" (func (param i32 i32 i32) (result i32)))
  (import "blockloom" "read_text" (func (param i32 i32 i32) (result i32)))
  (import "blockloom" "act" (func (param i32 i32 i32) (result i32)))
  (memory (export "memory") 1)
  (func (export "blockloom_script_abi") (result i32) i32.const {abi})
  (func (export "blockloom_script_start") (param i32 i32))
  (func (export "blockloom_script_tick") (param i32 i32 f32))
  (func (export "blockloom_script_event") (param i32 i32 i32 f64 f64 f64 f64))
)"#
        ))
        .expect("the fixture is valid")
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn script_backend_falls_back_to_wasm_when_native_is_missing() {
        let dir =
            std::env::temp_dir().join(format!("blockloom-script-backend-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let relative = "assets/scripts/player.rs";
        assert!(!ScriptBackend::is_built(&dir, relative));
        assert!(
            ScriptBackend::load(&dir, relative)
                .err()
                .expect("missing scripts fail to load")
                .contains("hasn't been built")
        );
        // Only the web-built artifact exists: that counts as built, and
        // loading falls back to the sandbox instead of failing.
        let path = blockloom_core::script::library_path_for(
            &dir,
            relative,
            Some(blockloom_core::script::WEB_TARGET),
        );
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, quiet_wasm()).unwrap();
        assert!(ScriptBackend::is_built(&dir, relative));
        assert!(matches!(
            ScriptBackend::load(&dir, relative),
            Ok(ScriptBackend::Wasm(_))
        ));
        // The opt-in sandbox order loads the same artifact first.
        let previous = std::env::var("BLOCKLOOM_SCRIPT_BACKEND").ok();
        unsafe { std::env::set_var("BLOCKLOOM_SCRIPT_BACKEND", "wasm") };
        let loaded = ScriptBackend::load(&dir, relative);
        unsafe {
            match previous {
                Some(value) => std::env::set_var("BLOCKLOOM_SCRIPT_BACKEND", value),
                None => std::env::remove_var("BLOCKLOOM_SCRIPT_BACKEND"),
            }
        }
        assert!(matches!(loaded, Ok(ScriptBackend::Wasm(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

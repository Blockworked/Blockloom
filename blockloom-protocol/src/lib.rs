//! The wire format between the editor and the game world.
//!
//! The world runs in its own process (`blockloom-runtime`) because Bevy needs
//! its own window and event loop, separate from the editor's.
//! The editor spawns it as a child and the two talk newline-delimited JSON over
//! its stdin and stdout. Closing the pipe ends the session. On Linux, a
//! separate optional Unix socket carries frames and their file descriptors.

#[cfg(target_os = "linux")]
pub mod frames;

use blockloom_core::project::Project;
use blockloom_core::scene::Placement;
use blockloom_core::value::Evaluated;
use serde::{Deserialize, Serialize};

/// Bumped when a message changes shape. The runtime reports the version it
/// was built with in [`RuntimeMessage::Ready`]; a mismatch means a stale
/// binary next to a fresh editor.
pub const PROTOCOL_VERSION: u32 = 59;

/// How a screen standing in the scene is selected where an actor's id goes:
/// this, then its file.
pub const SCREEN_SELECTION: &str = "screen:";

/// Initial window and preview size until the editor measures the Game pane.
pub const GAME_SIZE: (u32, u32) = (960, 720);

/// Where the embedded preview streams: the runtime's MJPEG sidecar, which
/// the editor's viewport reads directly so frames never clog the control
/// pipe. Always loopback.
pub const PREVIEW_MIME: &str = "multipart/x-mixed-replace; boundary=blockloom-frame";

/// One forwarded input event for the embedded preview, in preview-pixel
/// coordinates. The runtime maps it onto its own window before injecting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PreviewInput {
    /// The offscreen preview target in device pixels and its pixel density.
    Resize { width: u32, height: u32, scale: f32 },
    /// Pointer moved. `x`/`y` are in preview pixels, `w`/`h` the preview's
    /// size so the runtime can scale onto its window.
    MouseMove { x: f32, y: f32, w: f32, h: f32 },
    /// Button went down (`down` true) or up. `button` is 0/1/2 for
    /// left/right/middle.
    MouseButton {
        button: u8,
        down: bool,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    /// Physical key went down or up, by Bevy [`KeyCode`](https://docs.rs/bevy/latest/bevy/prelude/struct.KeyCode.html) name (`"KeyW"`, `"Space"`, ...).
    Key { code: String, down: bool },
    /// Wheel or touchpad scroll over the view. `line` says `dx`/`dy` count
    /// notches rather than pixels; positive `dy` scrolls up.
    Scroll {
        dx: f32,
        dy: f32,
        line: bool,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    /// One finger on a touch screen, `id` stable from `start` to `end`.
    Touch {
        id: u64,
        phase: TouchPhase,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    /// Text typed into a focused in-game input while the preview has focus.
    Text { text: String },
    /// Raw pointer motion while the view holds the pointer locked.
    MouseDelta { dx: f32, dy: f32 },
    /// The view gained or lost the keyboard. Once sent, it decides focus.
    Focus { focused: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TouchPhase {
    Start,
    Move,
    End,
    Cancel,
}

fn design_world_default() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

/// A caller-owned revision and viewport generation identify a temporary draft.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InterfaceDesign {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<[u32; 2]>,
    /// Preview only this top-level widget tree without editing the document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    /// Widgets hidden in the preview only (editor hide); their subtrees go with them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<String>,
    /// Show a document animation frozen at one time, without playing it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animation: Option<InterfaceAnimationPreview>,
    /// Draw the project's actors behind the interface. Off hides them for the
    /// preview only, so the interface is seen on its own.
    #[serde(default = "design_world_default", skip_serializing_if = "is_true")]
    pub world: bool,
    pub revision: u64,
    pub generation: u64,
    pub document: blockloom_core::ui::UiDocument,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InterfaceAnimationPreview {
    pub name: String,
    /// Seconds into the animation; held at the end past its duration.
    pub time: f32,
}

impl InterfaceDesign {
    pub fn validate(&self) -> Result<(), String> {
        self.document.validate()?;
        if self
            .viewport
            .is_some_and(|v| v.into_iter().any(|n| !(16..=8192).contains(&n)))
        {
            return Err("Interface viewport dimensions must be between 16 and 8192 pixels".into());
        }
        if let Some(preview) = &self.animation {
            if !preview.time.is_finite() || preview.time < 0. {
                return Err("Animation preview time must be finite and not negative".into());
            }
            if !self.document.animations.contains_key(&preview.name) {
                return Err(format!("Unknown animation: {}", preview.name));
            }
        }
        if let Some(screen) = &self.screen
            && !self
                .document
                .widgets
                .iter()
                .any(|widget| widget.element.id == *screen && widget.element.parent.is_empty())
        {
            return Err("Interface screen must name a top-level widget".into());
        }
        if let Some(missing) = self.hidden.iter().find(|id| {
            !self
                .document
                .widgets
                .iter()
                .any(|widget| widget.element.id == **id)
        }) {
            return Err(format!("Interface hides an unknown widget: {missing}"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InterfaceLayout {
    /// Physical pixels of the render target used for these bounds.
    pub viewport: [u32; 2],
    pub revision: u64,
    pub generation: u64,
    pub widgets: Vec<InterfaceWidgetBounds>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InterfaceWidgetBounds {
    pub id: String,
    pub size: [f32; 2],
    /// Affine local-to-viewport matrix: x axis, y axis, translation.
    pub transform: [f32; 6],
    pub visible: bool,
    pub paint_order: u32,
    pub clips: Vec<InterfaceClip>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InterfaceClip {
    pub rect: [f32; 4],
    pub viewport_to_local: [f32; 6],
}

/// Keep bearer credentials out of message diagnostics.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PrivateCode(pub String);

impl std::fmt::Debug for PrivateCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[private]")
    }
}

/// Editor -> runtime.
// Messages are few and short-lived, so the largest one's size costs nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum EditorMessage {
    /// Builds (or rebuilds) the world from this project. Any running scripts
    /// are dropped.
    Load {
        project: Box<Project>,
        /// The project's folder, so the runtime can find its assets and the
        /// script libraries the editor built into `.blockloom/build`.
        #[serde(default)]
        dir: Option<String>,
    },
    /// What changed since the last `Load` or `Patch`, applied to the
    /// world's copy. An idle world respawns just the actors it names when
    /// it can, and rebuilds otherwise.
    Patch {
        change: Box<blockloom_core::change::Change>,
    },
    /// The seeds the next run's World generators grow from, by actor, where
    /// they would draw their own: a server grows the world its client did.
    Worlds {
        seeds: std::collections::BTreeMap<String, i64>,
    },
    /// Temporary authored UI preview. None returns to the scene view.
    InterfaceDesign {
        design: Option<InterfaceDesign>,
    },
    /// The plugin code the next run hosts: which modules to open, their
    /// hooks, and the plugin blocks that run in the world. Sent before
    /// `Start`; the world opens the modules when the run begins.
    Plugins {
        loadout: blockloom_plugin_api::loadout::Loadout,
    },
    /// Accept guests in the current run.
    OpenLan {
        bind: String,
        max_guests: usize,
    },
    OpenRelay {
        pass: PrivateCode,
        max_guests: usize,
    },
    CloseLan,
    LockLan {
        locked: bool,
    },
    /// Android activity to its own simulation thread only.
    #[cfg(target_os = "android")]
    #[serde(skip)]
    AndroidForeground {
        active: bool,
        copied: Option<([u8; 32], std::time::Instant)>,
    },
    LanStatus,
    JoinLan {
        invite: PrivateCode,
    },
    LeaveLan,
    KickGuest {
        id: u64,
    },
    /// The green flag.
    Start,
    /// Stops every script and puts each actor back where the project says.
    Stop,
    Pause {
        paused: bool,
    },
    /// Advances a paused world by one fixed tick. Ignored while running.
    Step,
    /// Turns the embedded-preview sidecar on or off. When on, the runtime
    /// serves MJPEG on loopback and reports the port with
    /// [`RuntimeMessage::PreviewReady`]; the editor's viewport reads it
    /// directly. Additive: the OS window stays up unless `headless` hides
    /// it, in which case the hidden window keeps rendering the stream.
    /// `headless` defaults to false so older editors still decode.
    Preview {
        enabled: bool,
        #[serde(default)]
        headless: bool,
    },
    /// A pointer or keyboard event from the embedded viewport. While nothing
    /// runs, these drive the scene view instead of the game.
    PreviewInput {
        input: PreviewInput,
    },
    /// How the scene view edits while nothing runs.
    SceneView(SceneView),
    /// The actor the editor has selected, which the scene view outlines.
    Select {
        #[serde(default)]
        actor: Option<String>,
    },
    /// Which canvas the editor shows blocks running on, if any.
    WatchBlocks(BlockWatch),
    /// What the editor's Living world panel is looking at, if it is open.
    WatchLiving(LivingWatch),
    /// The machine the editor's Machines panel shows, and what to draw of it.
    WatchMachine(MachineWatch),
    /// What the editor's Planets panel has open and wants to see.
    WatchPlanet(PlanetWatch),
    /// What the editor's Star system panel wants to see.
    WatchSystem(blockloom_core::celestial::view::Watch),
    /// What it asks of the star system of a running game.
    AskSystem(blockloom_core::celestial::view::Ask),
    /// Puts the save's living world aside and begins a new one.
    RestartLiving,
    /// Points the scene view's camera at the selected actor.
    FrameSelected,
    /// The cutscene open in the editor, shown in the scene view; `None` puts
    /// the view back to its own camera.
    Cutscene {
        #[serde(default)]
        view: Option<CutsceneView>,
    },
    /// Saves the world camera's next frame, linear and before tonemapping,
    /// as an OpenEXR file at `path`. Answered with a `say` or an `error`.
    CaptureExr {
        path: String,
    },
    /// Bakes these actors' light probes from where they stand and writes
    /// them under the project's `.blockloom/probes`; empty bakes every one.
    /// Each bake is announced with a `say`.
    BakeProbes {
        #[serde(default)]
        actors: Vec<String>,
    },
    /// Shows a terrain with an erosion filter run over it, without touching
    /// the document; `None` puts the saved ground back.
    PreviewErosion {
        actor: String,
        #[serde(default)]
        erosion: Option<blockloom_core::terrain::sculpt::Erosion>,
    },
    /// Scoped Workbench control and Encounter Zone rehearsal messages.
    /// Ignored when Workbench is disabled on the project.
    Workbench(WorkbenchCommand),
    /// Close the window and exit.
    Shutdown,
}

/// What the editor wants to hear about a run's blocks. Off, the default,
/// asks for nothing and costs the game nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlockWatch {
    pub on: bool,
    /// The authored actor whose canvas is on show. Failures are reported for
    /// every actor, and without one here nothing else is.
    pub actor: Option<String>,
}

/// What the editor wants to hear about the running living world. Off, the
/// default, costs the game nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LivingWatch {
    pub on: bool,
    /// The region or person shown up close, by id.
    pub focus: blockloom_core::living::view::Focus,
}

/// The machine the editor has open. Without one the game says nothing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MachineWatch {
    /// Its actor's id.
    pub machine: Option<String>,
    /// Drawn in the scene view while the game is stopped.
    pub strokes: Vec<blockloom_core::machine::draw::Stroke>,
}

/// What the editor's Planets panel has open. Without a body the game says
/// nothing of planets.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PlanetWatch {
    pub body: Option<String>,
    /// Ground in the color of its level of detail.
    pub levels: bool,
    /// Edges of tiles, and every edge that meets nothing.
    pub seams: bool,
    /// The ground that can be stood on right now.
    pub support: bool,
    /// Which way things fall, and how hard.
    pub gravity: bool,
    /// Has the scene view look at all of the planet.
    pub from_orbit: bool,
    /// Metres from the middle of `SceneTool::Planet`'s brush to its edge.
    pub brush: f64,
}

/// What the scene shows of the planet the editor watches.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanetReport {
    pub body: String,
    pub tiles: usize,
    /// Tiles under the horizon.
    pub hidden: usize,
    pub triangles: usize,
    /// Tiles on their way. What is there covers for them.
    pub waiting: usize,
    pub finest: u8,
    pub megabytes: f32,
    /// How many times coarser than asked it is drawn, to keep to its limit.
    pub coarser: f32,
    /// Edges that meet nothing, while `PlanetWatch::seams` is on.
    pub seams: Option<usize>,
    /// Every tile of the ball has ground to show.
    pub whole: bool,
    /// Pieces of ground that can be stood on.
    pub stood_on: usize,
    /// Pieces that had to be made in the step that needed them.
    pub late: usize,
    /// What the pull at the camera is: the scene's own, a planet's, none or
    /// unknown.
    pub fall: String,
    pub pull: f64,
    /// Metres from the ground to the camera, and where that is.
    pub height: f64,
    pub at: [f64; 2],
    /// Changes made while playing.
    pub changes: usize,
    /// Why the planets' places can't be told, if they can't.
    pub sky: String,
}

/// Editor -> runtime Workbench commands (distinct from SceneView/Placed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum WorkbenchCommand {
    /// Switch local seat between Play and Create mode for `region`.
    SetMode {
        create: bool,
        #[serde(default)]
        region: Option<String>,
    },
    /// Pin the active save branch (`None` = original `"author"` branch).
    /// Only accepted while stopped (between runs).
    SetSaveBranch {
        #[serde(default)]
        branch: Option<String>,
    },
    /// Run an isolated shadow rehearsal of the `EncounterZone` on `actor`.
    /// Never mutates live doors, lights, audio or saves.
    RehearseEncounter {
        actor: String,
        #[serde(default)]
        subject: String,
        #[serde(default)]
        condition_ok: Option<bool>,
    },
    /// Stage and apply a cosmetic 2D tile paint stroke.
    PaintTile {
        actor: String,
        x: i32,
        y: i32,
        tile: i32,
    },
    /// Stage and apply a cosmetic prop appearance tint.
    PaintProp { actor: String, color: String },
    /// Stage and apply a cosmetic VOXEL paint stroke through the hosted plugin.
    PaintVoxel {
        #[serde(default = "default_voxel_plugin_id")]
        plugin: String,
        color: String,
        edits: Vec<([i32; 3], u64)>,
    },
    /// Undo the top Workbench cosmetic brush stroke.
    UndoBrush,
}

fn default_voxel_plugin_id() -> String {
    "com.blockworked.voxel".to_string()
}

/// Runtime -> editor Workbench event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkbenchEvent {
    Status(WorkbenchRuntimeStatus),
    RehearsalTrace {
        actor: String,
        rows: Vec<EncounterTraceEntry>,
    },
    Notice {
        message: String,
        error: bool,
    },
}

/// Current Workbench state reported beside live runtime status.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkbenchRuntimeStatus {
    pub enabled: bool,
    pub mode: String,
    pub focus: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_branch: Option<String>,
    pub undo_depth: usize,
    pub revision: u64,
}

/// One explainable Encounter Zone trace row ("Why didn't this fire?").
/// Separate from `VolumeTraceRow`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EncounterTraceEntry {
    pub tick: u64,
    pub zone_id: String,
    pub zone_actor: String,
    pub zone_label: String,
    pub mode: String,
    pub phase: String,
    pub status: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winner: Option<String>,
}

/// Live session state, separate from the saved project.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LanSessionStatus {
    pub enabled: bool,
    pub max_guests: usize,
    pub open: bool,
    #[serde(default)]
    pub locked: bool,
    pub address: Option<String>,
    pub invite: Option<String>,
    pub guests: Vec<u64>,
    /// None for a local game, zero while joining, otherwise the player number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guest_player: Option<u8>,
    pub error: Option<String>,
}

impl std::fmt::Debug for LanSessionStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LanSessionStatus")
            .field("open", &self.open)
            .field("locked", &self.locked)
            .field("address", &self.address)
            .field("guests", &self.guests)
            .field("guest_player", &self.guest_player)
            .finish_non_exhaustive()
    }
}

/// Runtime -> editor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum RuntimeMessage {
    /// Result of opening a compiled script, separate from gameplay errors.
    ScriptLoaded {
        actor: String,
        path: String,
        error: Option<String>,
    },
    LanSession(LanSessionStatus),
    /// Sent once, as soon as the window is up.
    Ready {
        protocol: u32,
    },
    /// Computed UI geometry in physical viewport pixels, after layout.
    InterfaceLayout(InterfaceLayout),
    /// A `say` block, or anything else worth showing in the editor's log.
    Say {
        actor: String,
        text: String,
    },
    /// A block failed to evaluate. The script carried on regardless.
    Error {
        actor: String,
        message: String,
    },
    /// Where everything is, a few times a second - what the editor's actor
    /// inspector and variable watchers display while a project runs.
    Status(Status),
    /// What the blocks have done since the last one of these, sent when that
    /// changes and at most five times a second while [`BlockWatch`] is on.
    Blocks(blockloom_core::vm::BlockReport),
    /// The play session ended through Stop or a `stop all` block.
    Stopped,
    /// The preview sidecar is serving MJPEG on this loopback port. The
    /// editor's viewport reads `http://127.0.0.1:{port}/preview.mjpg`.
    PreviewReady {
        port: u16,
    },
    /// The preview sidecar stopped (turned off or failed to bind).
    PreviewStopped,
    /// The game wants the pointer locked (or free). A windowless world asks
    /// the view to hold it instead.
    PointerLock {
        locked: bool,
    },
    /// The runtime is giving up (a fatal renderer or physics error).
    Fatal {
        message: String,
    },
    /// An actor was clicked in the scene view.
    Picked {
        actor: String,
    },
    /// A screen standing in the scene was clicked in the scene view.
    ScreenPicked {
        screen: String,
    },
    /// A scene view drag moved a screen: its place in its layer now.
    ScreenPlaced {
        screen: String,
        space: blockloom_core::ui_space::UiSpace,
    },
    /// Where the scene view's camera came to rest, while a cutscene is open.
    SceneCamera(SceneCamera),
    /// A scene view drag ended: where the actor now stands. `offset` is set
    /// for a child placed in its parent's frame, whose `Place` position the
    /// world ignores. `volume` is set when a volume's handles resized it.
    Placed {
        actor: String,
        placement: Placement,
        #[serde(default)]
        offset: Option<[f32; 3]>,
        #[serde(default)]
        volume: Option<VolumeBounds>,
    },
    /// A scene view drag reshaped a corridor. `base` names the source it
    /// started from, so an edit made meanwhile isn't written over.
    CorridorShaped {
        actor: String,
        base: String,
        path: blockloom_core::corridor::Path,
    },
    /// Whether a headset shows this world, once: only from a world that was
    /// started to play on one. `problem` says why it plays flat instead.
    Headset {
        #[serde(default)]
        problem: Option<String>,
    },
    /// What ray tracing can do and is doing, whenever that changes, and a
    /// few times a second while the path tracer converges.
    RayTracing(RayTracingStatus),
    /// A terrain brush stroke ended in the scene view, which has already
    /// drawn it. The editor applies the same stroke to the saved grids.
    TerrainStroke {
        actor: String,
        stroke: blockloom_core::terrain::sculpt::Stroke,
    },
    /// A tile stroke ended in the scene view, which has already drawn it:
    /// the brush and each cell-to-cell segment it ran, in order. The editor
    /// runs the same segments on the saved map.
    TileStroke {
        actor: String,
        brush: blockloom_core::tilemap::TileBrush,
        segments: Vec<[i32; 4]>,
    },
    /// The Tiles tool's pick read a cell: which sheet tile it shows.
    TilePicked {
        actor: String,
        tile: i32,
    },
    /// The Planet tool went over the ground in the scene view: points from
    /// the planet's middle, in its own axes. The editor makes of them what
    /// its tool does.
    PlanetStroke {
        body: String,
        points: Vec<[f64; 3]>,
    },
    /// A stroke with a plugin's scene tool ended: the module's answer to each
    /// cast that hit (a click is a stroke of one) and the tool's option
    /// values. The editor owns the plugins, so it resolves the tool's command
    /// arguments for every hit and runs them as one undo step.
    PluginTool {
        plugin: String,
        tool: String,
        hits: Vec<serde_json::Value>,
        options: serde_json::Value,
    },
    /// What the plugin modules the world hosts cost and report: per plugin its
    /// call timings, counters, gauges and markers (`Diagnostics::snapshot`).
    /// Sent about once a second while any are open and the figures changed.
    PluginDiagnostics {
        snapshot: serde_json::Value,
    },
    /// The lists a previewed plugin answers to its `choices` op, by source
    /// name, which choice fields with that `source` offer.
    PluginChoices {
        plugin: String,
        choices: serde_json::Value,
    },
    /// A plugin block ran. The editor owns the plugins, so it looks the block
    /// up and runs its command; `args` follow the block's slot order.
    PluginCall {
        actor: String,
        plugin: String,
        block: String,
        args: Vec<serde_json::Value>,
    },
    /// Scoped Workbench status or shadow rehearsal trace.
    Workbench(WorkbenchEvent),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RayTracingStatus {
    /// Whether this GPU and build can trace rays.
    pub available: bool,
    /// Why not, when not.
    pub reason: String,
    /// Realtime ray-traced lighting is on the world camera.
    pub active: bool,
    /// The reference path tracer is drawing the view.
    pub path_tracing: bool,
    /// Samples per pixel since the path tracer's image last started over.
    pub samples: u32,
    pub seconds: f32,
    /// The path tracer met its sample or time budget.
    pub converged: bool,
}

/// The cutscene the editor has open, and how the scene view shows it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CutsceneView {
    pub name: String,
    /// Seconds into the reel.
    pub time: f32,
    /// The world runs on from `time` by itself, to the end of the reel.
    pub playing: bool,
    /// Look through the reel's camera, with its volume weights. Off, the
    /// view stays the editor's own and draws the camera moves.
    pub follow: bool,
    /// The shot and the camera key to point out.
    pub shot: Option<usize>,
    pub key: Option<usize>,
}

/// How the scene view's camera stands, in the terms of a cutscene's camera
/// key. In 2D only the position counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneCamera {
    pub position: [f32; 3],
    pub look: [f32; 3],
    /// Degrees.
    pub roll: f32,
    pub fov: f32,
    /// Whether the open cutscene has the camera. Moving the view takes it back.
    pub following: bool,
}

/// A volume's size as its scene view handles left it, before the actor's
/// scale.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VolumeBounds {
    pub half_extents: [f32; 3],
    pub radius: f32,
    pub blend_distance: f32,
}

/// Which handle the scene view's gizmo shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneTool {
    #[default]
    Move,
    Rotate,
    Scale,
    /// Sculpt, paint or scatter on the selected terrain with `SceneView::brush`.
    Brush,
    /// Paint, erase, fill or pick on the selected tilemap with
    /// `SceneView::tile_brush`.
    Tiles,
    /// Sculpt, dig or put things down on the planet the Planets panel has
    /// open.
    Planet,
    /// A tool a plugin added: a click casts through its module, see
    /// `SceneView::plugin_tool`.
    Plugin,
}

/// The plugin scene tool in use and what it asks the module.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginToolView {
    pub plugin: String,
    pub tool: String,
    /// The module op that takes the pointer's ray.
    pub cast: String,
    pub reach: f64,
    /// Path into the cast's answer of the box to outline (six numbers: min
    /// then max, in world units); empty draws none.
    #[serde(default)]
    pub outline: String,
    /// Dragging keeps casting, and the hits are sent on release.
    #[serde(default)]
    pub drag: bool,
    /// The tool's option values, passed back with each hit.
    #[serde(default)]
    pub options: serde_json::Value,
}

/// What the Game view shows in place of the lit image, for judging exposure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DebugView {
    #[default]
    Lit,
    /// Exposed luminance as bands of stops around middle grey.
    FalseColor,
    /// Stripes over whatever is brighter than the display can show.
    Clipping,
    /// The lit image with a luminance histogram over its corner.
    Histogram,
    /// The lit image with a luminance waveform over its lower part.
    Waveform,
    /// Test patches at known levels, for setting peak brightness and paper
    /// white against the display.
    Calibration,
    /// The project's HDR output as an HDR display would show it, paper white
    /// at SDR white and anything brighter clipped.
    HdrPreview,
    /// Terrain layer weights and surface masks as flat colors: layers red,
    /// green, blue and yellow, rule masks magenta, snow white, wetness cyan.
    SurfaceBlend,
    /// One level of the bloom chain on its own, `SceneView::bloom_mip`.
    BloomMip,
    /// Depth of field's blur size: near orange, far blue, in focus black.
    CircleOfConfusion,
    /// Ambient occlusion alone, white where nothing is occluded.
    AmbientOcclusion,
}

/// The scene view's settings, which are the editor's preferences rather than
/// the project's. Steps are in world units: pixels in 2D, metres in 3D.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneView {
    /// Off shows the idle world through the game's own camera.
    pub enabled: bool,
    pub tool: SceneTool,
    /// Move and rotate along the actor's own axes rather than the world's.
    pub local: bool,
    pub snap: bool,
    pub grid: f32,
    /// Degrees.
    pub angle: f32,
    pub scale: f32,
    pub show_grid: bool,
    /// Applies while a game runs too, since exposure is judged in play.
    pub debug_view: DebugView,
    /// Which bloom level `DebugView::BloomMip` shows, 0 the sharpest.
    pub bloom_mip: u32,
    pub volumes: VolumeDebug,
    /// What the Physics Debug view draws over the world.
    pub physics: PhysicsDebug,
    pub path_tracer: PathTracerView,
    /// The terrain brush the Brush tool paints with.
    pub brush: blockloom_core::terrain::sculpt::Brush,
    /// The tile brush the Tiles tool paints with.
    pub tile_brush: blockloom_core::tilemap::TileBrush,
    /// The plugin tool `SceneTool::Plugin` clicks with.
    pub plugin_tool: Option<Box<PluginToolView>>,
    /// The plugin overlays drawn over the scene.
    pub plugin_overlays: Vec<PluginOverlayView>,
    pub tiles: TileDebug,
}

/// A plugin overlay that is on: the world asks the plugin's hosted module for
/// `overlay.<overlay>` every `interval_ms` and draws what it answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginOverlayView {
    pub plugin: String,
    pub overlay: String,
    #[serde(default = "default_overlay_interval")]
    pub interval_ms: u32,
}

fn default_overlay_interval() -> u32 {
    250
}

/// The 2D level overlays in the scene view.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TileDebug {
    /// Every solid tilemap's colliding rectangles.
    pub collision: bool,
    /// Spawn, checkpoint, kill, ladder and water tiles, tinted by kind.
    pub regions: bool,
    /// Every room's bounds.
    pub rooms: bool,
    /// Parallax layers scroll against the scene view's camera, as they
    /// will against the game's.
    pub parallax: bool,
    /// One-pixel grid, once the view is zoomed in far enough to see it.
    pub pixel_grid: bool,
    /// Each 2D light's reach and cone.
    pub light_radius: bool,
    /// The 2D camera's bounds rectangle.
    pub camera_bounds: bool,
    /// Parallax layers marked, tinted by how fast they scroll.
    pub parallax_ruler: bool,
    /// Ghosts of the frames either side of a sprite's animation frame.
    pub onion_skin: bool,
}

impl Default for TileDebug {
    fn default() -> Self {
        Self {
            collision: false,
            regions: true,
            rooms: true,
            parallax: true,
            pixel_grid: false,
            light_radius: false,
            camera_bounds: false,
            parallax_ruler: false,
            onion_skin: false,
        }
    }
}

/// The reference path tracer in place of the lit image, for checking a
/// scene's lighting against ground truth. Not for gameplay.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PathTracerView {
    pub enabled: bool,
    /// Samples per pixel that count as converged. The image keeps refining
    /// past it; an EXR capture waits for it.
    pub samples: u32,
    /// Seconds that count as converged too; 0 for no limit.
    pub seconds: f32,
}

impl Default for PathTracerView {
    fn default() -> Self {
        Self {
            enabled: false,
            samples: 256,
            seconds: 60.0,
        }
    }
}

/// The Physics Debug view: which parts of the physics world are drawn as gizmos.
/// All off by default, and drawing costs nothing while they are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PhysicsDebug {
    /// Every collider's shape.
    pub shapes: bool,
    /// Each collider's bounding box, which is what the broad phase sees.
    pub aabbs: bool,
    /// Contact points and normals.
    pub contacts: bool,
    /// Constraints, between their two anchors.
    pub joints: bool,
    /// Each body's own axes, which shows where it points and where it rests.
    pub axes: bool,
}

impl PhysicsDebug {
    pub fn any(&self) -> bool {
        self.shapes || self.aabbs || self.contacts || self.joints || self.axes
    }
}

/// The environment volumes' debug views.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VolumeDebug {
    /// Each volume's shape and blend feather, in the scene view.
    pub bounds: bool,
    /// How much volume each pixel's surface is under, drawn over the
    /// frame. Shows in play too.
    pub heatmap: bool,
    /// Holds the blend where it is so it can be inspected: the camera moves
    /// but the look doesn't, and the status carries each property's lerp.
    pub freeze: bool,
}

impl Default for VolumeDebug {
    fn default() -> Self {
        Self {
            bounds: true,
            heatmap: false,
            freeze: false,
        }
    }
}

impl Default for SceneView {
    fn default() -> Self {
        Self {
            enabled: true,
            tool: SceneTool::Move,
            local: false,
            snap: false,
            grid: 1.0,
            angle: 15.0,
            scale: 0.1,
            show_grid: true,
            debug_view: DebugView::Lit,
            bloom_mip: 0,
            volumes: VolumeDebug::default(),
            physics: PhysicsDebug::default(),
            path_tracer: PathTracerView::default(),
            brush: Default::default(),
            tile_brush: Default::default(),
            plugin_tool: None,
            plugin_overlays: Vec::new(),
            tiles: TileDebug::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub running: bool,
    pub paused: bool,
    /// Seconds since the green flag.
    pub time: f64,
    pub fps: f32,
    /// Renderer timings and mesh allocation, sampled with the live status.
    pub render_metrics: Vec<RenderMetric>,
    pub actors: Vec<ActorStatus>,
    /// Project-wide variables, by name.
    pub globals: Vec<VariableValue>,
    /// The environment volumes showing at the camera, in blend order.
    #[serde(default)]
    pub volumes: Vec<VolumeStatus>,
    /// Each blended property's lerp, only while the blend is frozen.
    #[serde(default)]
    pub volume_trace: Vec<VolumeTraceRow>,
    /// Explainable Encounter Zone admission and rehearsal trace rows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub encounter_trace: Vec<EncounterTraceEntry>,
    /// Live opt-in Workbench state, absent when Workbench is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workbench: Option<WorkbenchRuntimeStatus>,
    /// What each character with a Brain, Job spot and Narrow passage is up to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub characters: Vec<NpcStatus>,
    /// The living world, while the editor watches it. LAN guests never have
    /// one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub living: Option<Box<blockloom_core::living::view::Report>>,
    /// The machine the editor watches, as it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<Box<blockloom_core::machine::sense::Watched>>,
    /// The planet the editor watches, as it is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planet: Option<Box<PlanetReport>>,
    /// How the star system goes, while the editor watches it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<Box<blockloom_core::celestial::view::Report>>,
}

/// A character as the editor shows it live: what it knows, never what it
/// doesn't.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NpcStatus {
    pub actor: String,
    pub lines: Vec<NpcLine>,
    /// Where it last saw its target, while it remembers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<[f32; 3]>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NpcLine {
    pub label: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VolumeStatus {
    pub actor: String,
    pub name: String,
    pub priority: f32,
    /// How much of the camera the shape covers, 0-1.
    pub coverage: f32,
    /// What it blends at: coverage times its weight.
    pub weight: f32,
    /// The properties it overrides.
    pub overrides: Vec<String>,
}

/// One property's way from the project's value through every volume that
/// touches it. Values are display text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VolumeTraceRow {
    pub property: String,
    pub base: String,
    pub steps: Vec<VolumeTraceStep>,
    pub result: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VolumeTraceStep {
    pub volume: String,
    pub weight: f32,
    /// What the volume asks for.
    pub target: String,
    /// The value once this volume has blended in.
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderMetric {
    pub name: String,
    pub value: f64,
    pub unit: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActorStatus {
    pub id: String,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub visible: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VariableValue {
    pub name: String,
    pub value: Evaluated,
}

/// One message as a line on the wire, newline included.
pub fn encode<T: Serialize>(message: &T) -> String {
    match serde_json::to_string(message) {
        Ok(json) => format!("{json}\n"),
        // A message that can't be serialized is a bug, not a wire error; the
        // other side would rather see a parse failure than a dropped line.
        Err(e) => format!("{{\"event\":\"fatal\",\"message\":\"{e}\"}}\n"),
    }
}

/// Parses one line. Blank lines are ignored by returning `None`.
pub fn decode<T: for<'de> Deserialize<'de>>(line: &str) -> Option<Result<T, String>> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    Some(serde_json::from_str(line).map_err(|e| format!("{e}: {line}")))
}

/// Name of the runtime binary, which every install ships next to the editor.
pub const RUNTIME_BINARY: &str = if cfg!(windows) {
    "blockloom-runtime.exe"
} else {
    "blockloom-runtime"
};

/// The runtime installed beside the editor or original shell.
pub fn runtime_path() -> std::path::PathBuf {
    blockloom_core::process::editor_directory()
        .map(|dir| dir.join(RUNTIME_BINARY))
        .unwrap_or_else(|| std::path::PathBuf::from(RUNTIME_BINARY))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiplayer_credentials_round_trip_without_debug_disclosure() {
        let secret = "private-marker";
        for message in [
            EditorMessage::OpenRelay {
                pass: PrivateCode(secret.into()),
                max_guests: 2,
            },
            EditorMessage::JoinLan {
                invite: PrivateCode(secret.into()),
            },
        ] {
            assert!(!format!("{message:?}").contains(secret));
            assert_eq!(
                decode::<EditorMessage>(&encode(&message)),
                Some(Ok(message))
            );
        }
        let status = RuntimeMessage::LanSession(LanSessionStatus {
            invite: Some(secret.into()),
            ..Default::default()
        });
        assert!(!format!("{status:?}").contains(secret));
        assert_eq!(decode::<RuntimeMessage>(&encode(&status)), Some(Ok(status)));
    }

    #[test]
    fn a_message_round_trips_as_one_line() {
        let message = RuntimeMessage::Say {
            actor: "a1".to_string(),
            text: "hello".to_string(),
        };
        let line = encode(&message);
        assert!(line.ends_with('\n'));
        assert!(!line[..line.len() - 1].contains('\n'));
        assert_eq!(decode::<RuntimeMessage>(&line), Some(Ok(message)));
    }

    #[test]
    fn interface_design_and_geometry_round_trip() {
        let message = EditorMessage::InterfaceDesign {
            design: Some(InterfaceDesign {
                world: true,
                screen: Some("screen".into()),
                hidden: vec![],
                animation: None,
                viewport: Some([960, 720]),
                revision: 4,
                generation: 2,
                document: blockloom_core::ui::UiDocument::default(),
            }),
        };
        assert_eq!(
            decode::<EditorMessage>(&encode(&message)),
            Some(Ok(message))
        );
        let legacy: InterfaceDesign =
            serde_json::from_str(r#"{"revision":1,"generation":1,"document":{}}"#).unwrap();
        assert_eq!(legacy.screen, None);
        assert!(legacy.hidden.is_empty());
        let mut hidden = legacy.clone();
        hidden.hidden = vec!["missing".into()];
        assert!(hidden.validate().is_err());
        assert!(legacy.validate().is_ok());
        let message = RuntimeMessage::InterfaceLayout(InterfaceLayout {
            viewport: [960, 720],
            revision: 4,
            generation: 2,
            widgets: vec![InterfaceWidgetBounds {
                id: "button".into(),
                size: [80., 32.],
                transform: [1., 0., 0., 1., 100., 200.],
                visible: true,
                paint_order: 3,
                clips: vec![InterfaceClip {
                    rect: [0., 0., 400., 300.],
                    viewport_to_local: [1., 0., 0., 1., 0., 0.],
                }],
            }],
        });
        assert_eq!(
            decode::<RuntimeMessage>(&encode(&message)),
            Some(Ok(message))
        );
    }

    #[test]
    fn a_blank_line_is_not_an_error() {
        assert_eq!(decode::<EditorMessage>("  \n"), None);
        assert!(matches!(decode::<EditorMessage>("{oops}"), Some(Err(_))));
    }

    #[test]
    fn preview_messages_round_trip_as_one_line() {
        let input = EditorMessage::PreviewInput {
            input: PreviewInput::MouseButton {
                button: 0,
                down: true,
                x: 10.0,
                y: 20.0,
                w: 480.0,
                h: 270.0,
            },
        };
        let line = encode(&input);
        assert_eq!(decode::<EditorMessage>(&line), Some(Ok(input)));
        let ready = RuntimeMessage::PreviewReady { port: 4129 };
        let line = encode(&ready);
        assert_eq!(decode::<RuntimeMessage>(&line), Some(Ok(ready)));
    }

    #[test]
    fn scene_messages_round_trip_as_one_line() {
        let view = EditorMessage::SceneView(SceneView {
            tool: SceneTool::Rotate,
            snap: true,
            debug_view: DebugView::FalseColor,
            ..SceneView::default()
        });
        assert_eq!(decode::<EditorMessage>(&encode(&view)), Some(Ok(view)));
        let cutscene = EditorMessage::Cutscene {
            view: Some(CutsceneView {
                name: "Opener".to_string(),
                time: 1.5,
                shot: Some(1),
                ..CutsceneView::default()
            }),
        };
        assert_eq!(
            decode::<EditorMessage>(&encode(&cutscene)),
            Some(Ok(cutscene))
        );
        let placed = RuntimeMessage::Placed {
            actor: "a1".to_string(),
            placement: Placement::default(),
            offset: Some([1.0, 2.0, 3.0]),
            volume: Some(VolumeBounds {
                half_extents: [1.0, 2.0, 3.0],
                radius: 4.0,
                blend_distance: 0.5,
            }),
        };
        assert_eq!(decode::<RuntimeMessage>(&encode(&placed)), Some(Ok(placed)));
    }

    #[test]
    fn preview_without_headless_defaults_to_windowed() {
        // Editors from before the headless flag send no `headless` key.
        let line = "{\"cmd\":\"preview\",\"enabled\":true}\n";
        assert_eq!(
            decode::<EditorMessage>(line),
            Some(Ok(EditorMessage::Preview {
                enabled: true,
                headless: false,
            }))
        );
    }
}

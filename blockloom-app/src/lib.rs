//! Blockloom's backend: the project document, every command the editor issues,
//! and the game runtime's leash. The editor
//! window and the shell host the same code.

pub mod attach;
mod build_jobs;
mod commands;
mod dispatch;
mod engine_kit;
mod history;
pub mod keymap;
pub mod loom_export;
pub mod mcp;
mod project_runtime;
mod runtime;
mod runtime_builds;
mod scaffold;
pub mod screen;
pub mod sfx;
pub mod shell;
mod state;
mod stream;

pub use blockloom_collab::lan::lan_address;
pub use runtime::EmbeddedRuntime;

use crate::state::{AppState, SharedState, state_dto};
use blockloom_core::library;
use std::sync::{Arc, Mutex};

/// Something the backend tells whoever is hosting it.
#[derive(Clone, Debug)]
pub enum Event {
    /// The whole snapshot, already serialized, after any change.
    State(Arc<str>),
    /// A running world's periodic status alone, serialized. It arrives
    /// several times a second, so a frontend can apply it without re-reading
    /// the whole snapshot; the next snapshot carries it too.
    Status(Arc<str>),
    /// The run log alone, serialized as `{total, lines}` - a `say` in a loop
    /// would otherwise re-send the whole snapshot every frame.
    Log(Arc<str>),
    /// What a run's blocks are doing, serialized as the snapshot's
    /// `block_run`. Only the first snapshot carries that key: afterwards it
    /// moves several times a second and comes this way alone.
    Blocks(Arc<str>),
    /// The game window closed on its own.
    RuntimeClosed,
}

/// Where the backend publishes [`Event`]s. The host supplies the sink: the
/// editor forwards them to the UI.
#[derive(Clone)]
pub struct AppHandle {
    #[cfg(target_os = "linux")]
    frame_sink: Option<Arc<dyn Fn(std::os::unix::net::UnixStream) -> bool + Send + Sync>>,
    offscreen_preview: bool,
    sink: Arc<dyn Fn(Event) + Send + Sync>,
}

impl AppHandle {
    pub fn new(sink: impl Fn(Event) + Send + Sync + 'static) -> Self {
        Self {
            #[cfg(target_os = "linux")]
            frame_sink: None,
            offscreen_preview: false,
            sink: Arc::new(sink),
        }
    }

    /// The host displays the preview stream and owns the only OS window.
    pub fn with_offscreen_preview(mut self) -> Self {
        self.offscreen_preview = true;
        self
    }

    /// Offer child frame sockets to a host that does not embed the engine.
    #[cfg(target_os = "linux")]
    pub fn with_frame_sink(
        mut self,
        sink: impl Fn(std::os::unix::net::UnixStream) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.frame_sink = Some(Arc::new(sink));
        self
    }

    /// Sends the window what changed since its last message. Call it under
    /// the state lock, so messages leave in the order they were made.
    pub(crate) fn publish(&self, s: &mut AppState) {
        s.send_block_watch();
        s.send_living_watch();
        s.send_machine_watch();
        s.send_planet_watch();
        s.send_system_watch();
        if let Some(message) = stream::next_message(s) {
            self.send(Event::State(message.into()));
        }
        self.publish_blocks(s);
    }

    /// Sends what the run's blocks are doing, if the window hasn't had it.
    pub(crate) fn publish_blocks(&self, s: &mut AppState) {
        let view = s.block_view();
        if view == s.block_run_sent {
            return;
        }
        match serde_json::to_string(&view) {
            Ok(json) => self.send(Event::Blocks(json.into())),
            Err(e) => tracing::warn!("Couldn't serialize what the blocks are doing: {e}"),
        }
        s.block_run_sent = view;
    }

    pub(crate) fn send(&self, event: Event) {
        (self.sink)(event);
    }
}

/// The running backend. Cloning shares the same state.
#[derive(Clone)]
pub struct Backend {
    pub(crate) state: SharedState,
    pub(crate) app: AppHandle,
    pub(crate) builds: build_jobs::BuildJobs,
    pub(crate) runtime_builds: runtime_builds::RuntimeBuilds,
}

impl Backend {
    /// Lists the projects the Dashboard offers and opens none of them - the
    /// editor starts on the Dashboard.
    pub fn start(app: AppHandle) -> Backend {
        Self::start_with(app, None)
    }

    /// [`start`](Self::start), with the game world run inside this process
    /// by `embedded` rather than spawned as a child.
    pub fn start_embedded(app: AppHandle, embedded: Arc<dyn EmbeddedRuntime>) -> Backend {
        Self::start_with(app, Some(embedded))
    }

    fn start_with(app: AppHandle, embedded: Option<Arc<dyn EmbeddedRuntime>>) -> Backend {
        // Registers Blockloom's reporter blocks before any project loads.
        blockloom_core::init();

        library::migrate_legacy_projects();
        let state = AppState {
            library: library::list(),
            open: None,
            layout: Default::default(),
            creature_kit_review: None,
            session_id: blockloom_core::sync::new_session(),
            selected_actor: None,
            invalid_field_buffers: Default::default(),
            runtime: None,
            running: false,
            paused: false,
            status: None,
            watch_blocks: false,
            living_watch: Default::default(),
            machines: Default::default(),
            planets: Default::default(),
            system_watch: Default::default(),
            captures: Default::default(),
            captures_moved: 0,
            creatures: Default::default(),
            block_run: Default::default(),
            block_run_sent: None,
            interface_edit: None,
            interface_design: None,
            interface_layout: None,
            log: Vec::new(),
            log_total: 0,
            log_sent_at: None,
            log_pending: false,
            // An embedded world is always shown, so it is always previewing.
            preview_enabled: embedded.is_some(),
            preview_headless: false,
            preview_port: None,
            pointer_locked: false,
            ray_tracing: None,
            headset: None,
            lan_session: None,
            workbench_status: None,
            workbench_rehearsal: None,
            plugin_diagnostics: serde_json::Value::Null,
            plugin_choices: Default::default(),
            embedded,
            scene_view: Default::default(),
            picked_tile: None,
            scene_camera: None,
            publisher: Default::default(),
            save_delay: None,
        };
        Backend {
            state: Arc::new(Mutex::new(state)),
            app,
            builds: Default::default(),
            runtime_builds: Default::default(),
        }
    }

    /// Saves edits once they have been quiet for `delay` (and on Play, Build
    /// and Close) instead of after each one. The editor window turns it on.
    pub fn save_when_idle(&self, delay: std::time::Duration) {
        if let Ok(mut s) = self.state.lock() {
            s.save_delay = Some(delay);
        }
        let backend = self.clone();
        let _ = std::thread::Builder::new()
            .name("blockloom-idle-save".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(commands::IDLE_SAVE_TICK);
                    if std::sync::Arc::strong_count(&backend.state) <= 1 {
                        break;
                    }
                    commands::save_if_due(&backend.state, &backend.app);
                    commands::coedit::poll_edit(&backend.state, &backend.app);
                }
            });
    }

    /// The current snapshot as JSON - what a newly connected frontend asks for.
    /// The window's first message: everything, as `{"full": state}`. Later
    /// [`Event::State`]s patch it.
    pub fn frontend_state(&self) -> Result<String, String> {
        let mut s = self.state.lock().map_err(|e| e.to_string())?;
        s.publisher.reset();
        stream::next_message(&mut s).ok_or_else(|| "No state to send".to_string())
    }

    pub fn state_json(&self) -> Result<String, String> {
        let s = self.state.lock().map_err(|e| e.to_string())?;
        serde_json::to_string(&state_dto(&s)).map_err(|e| e.to_string())
    }

    /// Closes the game window, if one is open. Called as the editor exits so
    /// the runtime never outlives it. Also drops our project folder lock, so
    /// a backend that goes away without closing its project doesn't look
    /// live to the next opener until its heartbeat runs out.
    pub fn shutdown(&self) {
        self.builds.shutdown();
        self.runtime_builds.shutdown();
        if let Ok(mut s) = self.state.lock() {
            s.runtime = None;
            if let Some(open) = &s.open
                && open.owns_lock
            {
                blockloom_core::sync::release_lock(&open.dir, &s.session_id);
            }
        }
        blockloom_core::hub::retire_presence(&blockloom_core::hub::editors_dir());
    }
}

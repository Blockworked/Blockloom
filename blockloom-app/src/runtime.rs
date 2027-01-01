//! Supervising the game world.
//!
//! The runtime is started on Play and kept for as long as the editor lives.
//! Both dimensions' pipelines live side by side, so a project or scene switch
//! across dimensions swaps live under the next rebuild. It is either a child
//! process, whose stdout is read on a
//! thread, or - when the host supplies an [`EmbeddedRuntime`] - a world inside
//! this process talking over channels. Either way every message is folded
//! straight into app state.

use crate::state::LogLine;
use crate::{Backend, Event};
use blockloom_core::scene::Mode;
use blockloom_protocol::{EditorMessage, RuntimeMessage, decode, encode, runtime_path};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

static NEXT_RUNTIME_ID: AtomicU64 = AtomicU64::new(1);

/// The script file an actor runs, when it runs exactly one. Enough to link a
/// run-log line back to its file; an actor with several scripts names none,
/// since no single file owns the line.
fn lone_script_path(s: &crate::state::AppState, actor_id: &str) -> Option<String> {
    let mut scripts = s.project()?.actor(actor_id)?.components.scripts();
    let first = scripts.next()?.to_string();
    scripts.next().is_none().then_some(first)
}

/// Starts a game world inside this process instead of as a child.
pub trait EmbeddedRuntime: Send + Sync {
    /// Starts a world for `mode` reading `incoming`. It reports through
    /// `outgoing`, and dropping that is how it says it has gone. Dropping
    /// the returned guard waits for the world to finish.
    fn start(
        &self,
        mode: Mode,
        incoming: Receiver<EditorMessage>,
        outgoing: Sender<RuntimeMessage>,
    ) -> Result<Box<dyn Send>, String>;

    /// Shows a child world's frames in the Game view: the child draws over
    /// `socket`'s other end. `false` when the view can't.
    #[cfg(target_os = "linux")]
    fn serve_frames(&self, _socket: std::os::unix::net::UnixStream) -> bool {
        false
    }
}

enum Link {
    Child {
        child: Child,
        stdin: ChildStdin,
    },
    Checkpoint {
        child: Child,
        stdin: Option<ChildStdin>,
    },
    Embedded {
        incoming: Sender<EditorMessage>,
        world: Option<Box<dyn Send>>,
    },
}

pub(crate) struct RuntimeHandle {
    link: Link,
    pub(crate) id: u64,
    /// Which dimension this process was started for.
    pub(crate) mode: Mode,
    /// It draws into the Game view, whether in-process or as a child.
    pub(crate) in_view: bool,
    /// It was started to play on a VR headset.
    pub(crate) headset: bool,
    /// Which canvas it was last asked to report the blocks of.
    pub(crate) watching: blockloom_protocol::BlockWatch,
    pub(crate) watching_living: blockloom_protocol::LivingWatch,
    pub(crate) watching_machine: blockloom_protocol::MachineWatch,
    pub(crate) watching_planet: blockloom_protocol::PlanetWatch,
    pub(crate) watching_system: blockloom_core::celestial::view::Watch,
}

impl RuntimeHandle {
    /// Starts the runtime binary sitting next to this one and begins reading
    /// its messages into `backend`'s state.
    /// `project` is a project-built runtime (engine plugins linked in),
    /// which always runs as a child; `isolate` asks for a child of the
    /// ordinary runtime, so a faulting script can't take the editor down.
    /// `headset` plays on a VR headset, which makes the graphics device
    /// itself: always a child, in a window of its own.
    pub(crate) fn spawn(
        mode: Mode,
        backend: Backend,
        embedded: Option<Arc<dyn EmbeddedRuntime>>,
        project: Option<std::path::PathBuf>,
        isolate: bool,
        headset: bool,
    ) -> Result<Self, String> {
        let id = NEXT_RUNTIME_ID.fetch_add(1, Ordering::Relaxed);
        if let Some(host) = embedded
            .as_ref()
            .filter(|_| project.is_none() && !isolate && !headset)
        {
            return Self::embed(id, mode, backend, host.as_ref());
        }
        let path = project.unwrap_or_else(runtime_path);
        if !path.exists() {
            return Err(format!(
                "The game runtime is missing: expected {}. Build the whole workspace, not just the editor.",
                path.display()
            ));
        }
        let mut command = Command::new(&path);
        if headset {
            command.arg("--xr");
        } else if backend.app.offscreen_preview {
            command.arg("--offscreen-preview");
        }
        command
            .arg("--mode")
            .arg(if mode.is_3d() { "3d" } else { "2d" });
        // A project runtime draws into the Game view over a socket, when the
        // view can take it; otherwise it falls back to the preview stream.
        #[cfg(target_os = "linux")]
        let in_view = !headset
            && (embedded.is_some() || backend.app.frame_sink.is_some())
            && frames_socket(&mut command, |socket| match embedded {
                Some(host) => host.serve_frames(socket),
                None => backend
                    .app
                    .frame_sink
                    .as_ref()
                    .is_some_and(|accept| accept(socket)),
            });
        #[cfg(not(target_os = "linux"))]
        let in_view = false;
        Self::spawn_child(command, id, mode, backend, in_view, headset, None)
    }

    pub(crate) fn checkpoint(
        backend: Backend,
        dir: &std::path::Path,
        project: &str,
        revision: u64,
        receipt: &str,
    ) -> Result<Self, String> {
        let mut command = blockloom_core::process::background_command(runtime_path());
        command
            .arg("--checkpoint-preview")
            .arg(dir)
            .arg(project)
            .arg(revision.to_string())
            .arg(receipt);
        let id = NEXT_RUNTIME_ID.fetch_add(1, Ordering::Relaxed);
        Self::spawn_child(
            command,
            id,
            Mode::TwoD,
            backend,
            false,
            false,
            Some(receipt.to_owned()),
        )
    }

    pub(crate) fn is_checkpoint(&self) -> bool {
        matches!(self.link, Link::Checkpoint { .. })
    }

    fn spawn_child(
        mut command: Command,
        id: u64,
        mode: Mode,
        backend: Backend,
        in_view: bool,
        headset: bool,
        preview: Option<String>,
    ) -> Result<Self, String> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // The runtime's own logs belong in the terminal, not in the editor.
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| {
                format!(
                    "Couldn't start {} ({e}): rebuild the game runtime",
                    command.get_program().to_string_lossy()
                )
            })?;
        let stdin = child.stdin.take().ok_or("the runtime has no stdin")?;
        let stdout = child.stdout.take().ok_or("the runtime has no stdout")?;
        let checkpoint = preview.is_some();
        let (ready, reply) = channel();

        std::thread::Builder::new()
            .name("runtime-reader".to_string())
            .spawn(move || {
                let mut lines = BufReader::new(stdout).lines();
                if let Some(receipt) = preview {
                    let first = lines.next().and_then(Result::ok).unwrap_or_default();
                    let result = if first == format!("checkpoint-preview-v1 {receipt}") {
                        Ok(())
                    } else if let Some(Ok(RuntimeMessage::Error { message, .. })) = decode(&first) {
                        Err(message)
                    } else {
                        Err("Incompatible checkpoint player: rebuild the editor and runtime together".into())
                    };
                    let failed = result.is_err();
                    if ready.send(result).is_err() || failed {
                        return;
                    }
                }
                for line in lines {
                    let Ok(line) = line else { break };
                    match decode::<RuntimeMessage>(&line) {
                        Some(Ok(message))
                            if !checkpoint || matches!(message, RuntimeMessage::Error { .. }) =>
                        {
                            backend.on_runtime_message(id, message)
                        }
                        Some(Ok(_)) => {}
                        Some(Err(e)) => tracing::warn!("Bad message from the runtime: {e}"),
                        None => {}
                    }
                }
                // The pipe closed: the window is gone, whether it was asked to
                // go or crashed.
                backend.on_runtime_exit(id);
            })
            .map_err(|e| {
                let _ = child.kill();
                let _ = child.wait();
                format!("Cannot watch the player ({e}): restart Blockloom")
            })?;

        if checkpoint {
            let opened = reply
                .recv_timeout(std::time::Duration::from_secs(15))
                .unwrap_or_else(|_| {
                    Err("No checkpoint preview response: rebuild the local player and retry".into())
                });
            if let Err(error) = opened {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        }
        Ok(Self {
            link: if checkpoint {
                Link::Checkpoint {
                    child,
                    stdin: Some(stdin),
                }
            } else {
                Link::Child { child, stdin }
            },
            id,
            mode,
            in_view,
            headset,
            watching: Default::default(),
            watching_living: Default::default(),
            watching_machine: Default::default(),
            watching_planet: Default::default(),
            watching_system: Default::default(),
        })
    }

    /// Starts the host's in-process world, and reads what it reports the way
    /// a child's stdout is read.
    fn embed(
        id: u64,
        mode: Mode,
        backend: Backend,
        host: &dyn EmbeddedRuntime,
    ) -> Result<Self, String> {
        let (incoming, from_editor) = channel();
        let (to_editor, outgoing) = channel();
        let world = host.start(mode, from_editor, to_editor)?;
        std::thread::Builder::new()
            .name("runtime-reader".to_string())
            .spawn(move || {
                for message in outgoing {
                    backend.on_runtime_message(id, message);
                }
                backend.on_runtime_exit(id);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            link: Link::Embedded {
                incoming,
                world: Some(world),
            },
            id,
            mode,
            in_view: true,
            headset: false,
            watching: Default::default(),
            watching_living: Default::default(),
            watching_machine: Default::default(),
            watching_planet: Default::default(),
            watching_system: Default::default(),
        })
    }

    /// Sends a message. `false` means the link is gone and the handle should
    /// be dropped.
    pub(crate) fn send(&mut self, message: &EditorMessage) -> bool {
        // A world in the Game view has no sidecar to start or stop.
        if self.in_view && matches!(message, EditorMessage::Preview { .. }) {
            return true;
        }
        match &mut self.link {
            Link::Child { stdin, .. } => {
                let line = encode(message);
                stdin.write_all(line.as_bytes()).is_ok() && stdin.flush().is_ok()
            }
            // The checkpoint player owns its input. Never feed it world commands.
            Link::Checkpoint { stdin, .. } => {
                if matches!(message, EditorMessage::Stop | EditorMessage::Shutdown) {
                    stdin.take();
                    return false;
                }
                true
            }
            Link::Embedded { incoming, .. } => incoming.send(message.clone()).is_ok(),
        }
    }
}

/// Makes a socket pair, hands the view one end and passes the child the
/// other as `--frames-fd`.
#[cfg(target_os = "linux")]
fn frames_socket(
    command: &mut Command,
    accept: impl FnOnce(std::os::unix::net::UnixStream) -> bool,
) -> bool {
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;
    let Ok((view, child)) = std::os::unix::net::UnixStream::pair() else {
        return false;
    };
    if !accept(view) {
        return false;
    }
    let child: OwnedFd = child.into();
    let fd = child.as_raw_fd();
    command.arg("--frames-fd").arg(fd.to_string());
    // SAFETY: only fcntl runs between fork and exec. The descriptor stays
    // open in this process until the command is dropped after the spawn.
    unsafe {
        command.pre_exec(move || {
            let _ = &child;
            if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    true
}

impl Drop for RuntimeHandle {
    fn drop(&mut self) {
        let _ = self.send(&EditorMessage::Shutdown);
        match &mut self.link {
            // Ask first, then insist: a clean exit closes the window without
            // orphans, but a wedged renderer still has to go.
            Link::Child { child, .. } => {
                let _ = child.kill();
                let _ = child.wait();
            }
            Link::Checkpoint { child, .. } => {
                // Give the active turn time to publish after stdin closes.
                for _ in 0..100 {
                    match child.try_wait() {
                        Ok(Some(_)) => return,
                        Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
                        Err(_) => break,
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
            }
            // Closing the channel stops the world even if it missed the
            // Shutdown; then wait, so two worlds never share the GPU.
            Link::Embedded { incoming, world } => {
                *incoming = channel().0;
                drop(world.take());
            }
        }
    }
}

/// Shortest gap between two run log sends while lines pour in.
const LOG_EVERY: std::time::Duration = std::time::Duration::from_millis(100);

impl Backend {
    /// Folds one runtime message into app state and tells the frontend.
    pub(crate) fn on_runtime_message(&self, runtime_id: u64, message: RuntimeMessage) {
        let Ok(mut s) = self.state.lock() else {
            return;
        };
        if s.runtime
            .as_ref()
            .is_none_or(|runtime| runtime.id != runtime_id)
        {
            return;
        }
        let name_of = |id: &str| {
            s.project()
                .and_then(|project| project.actor(id))
                .map(|actor| actor.name.clone())
                .unwrap_or_else(|| id.to_string())
        };
        match message {
            RuntimeMessage::ScriptLoaded { actor, path, error } => {
                if s.project()
                    .and_then(|project| project.actor(&actor))
                    .is_none_or(|actor| !actor.components.scripts().any(|other| other == path))
                {
                    return;
                }
                let name = name_of(&actor);
                let build_failed = s
                    .open
                    .as_ref()
                    .and_then(|open| open.script_statuses.get(&path))
                    .is_some_and(|status| status.stage == "build_failed");
                if !build_failed {
                    s.record_script_status(
                        &path,
                        if error.is_some() {
                            "load_failed"
                        } else {
                            "loaded"
                        },
                        error.clone(),
                    );
                }
                if !build_failed && let Some(error) = error {
                    s.push_log(LogLine::script_error(
                        name,
                        &path,
                        format!("{path} couldn't load:\n{error}"),
                    ));
                }
            }
            RuntimeMessage::LanSession(status) => {
                s.lan_session = Some(status);
            }
            RuntimeMessage::InterfaceLayout(layout) => {
                if s.interface_design.as_ref().is_some_and(|d| {
                    d.revision == layout.revision && d.generation == layout.generation
                }) {
                    s.interface_layout = Some(layout);
                }
                return;
            }
            RuntimeMessage::Ready { protocol } => {
                s.lan_session = None;
                if protocol != blockloom_protocol::PROTOCOL_VERSION {
                    s.push_log(LogLine::error("Blockloom".to_string(), format!(
                            "The game runtime speaks protocol {protocol}, this editor speaks {}. Rebuild the workspace.",
                            blockloom_protocol::PROTOCOL_VERSION
                        )));
                }
            }
            RuntimeMessage::Say { actor, text } => {
                let mut line = LogLine::say(name_of(&actor), text);
                line.path = lone_script_path(&s, &actor);
                self.publish_log(s, line);
                return;
            }
            RuntimeMessage::Error { actor, message } => {
                let mut line = LogLine::error(name_of(&actor), message);
                line.path = lone_script_path(&s, &actor);
                self.publish_log(s, line);
                return;
            }
            RuntimeMessage::Status(status) => {
                let unchanged = s.running == status.running && s.paused == status.paused;
                s.running = status.running;
                s.paused = status.paused;
                // Only positions and values moved: send those on their own.
                if unchanged {
                    let json = serde_json::to_string(&status);
                    s.status = Some(status);
                    let log = s.log_pending.then(|| Self::log_json(&mut s)).flatten();
                    drop(s);
                    if let Some(log) = log {
                        self.app.send(Event::Log(log.into()));
                    }
                    match json {
                        Ok(json) => self.app.send(Event::Status(json.into())),
                        Err(e) => tracing::warn!("Couldn't serialize the run status: {e}"),
                    }
                    return;
                }
                s.status = Some(status);
            }
            RuntimeMessage::Blocks(report) => {
                s.block_run.take_report(report);
                self.app.publish_blocks(&mut s);
                return;
            }
            RuntimeMessage::Stopped => {
                s.lan_session = None;
                s.workbench_status = None;
                s.workbench_rehearsal = None;
                s.running = false;
                s.paused = false;
                s.pointer_locked = false;
            }
            RuntimeMessage::PreviewReady { port } => {
                s.preview_port = Some(port);
            }
            RuntimeMessage::PreviewStopped => {
                s.preview_port = None;
            }
            RuntimeMessage::PointerLock { locked } => {
                s.pointer_locked = locked;
            }
            RuntimeMessage::PluginDiagnostics { snapshot } => {
                s.plugin_diagnostics = snapshot;
            }
            RuntimeMessage::PluginChoices { plugin, choices } => {
                s.plugin_choices.insert(plugin, choices);
            }
            RuntimeMessage::RayTracing(status) => {
                s.ray_tracing = Some(status);
            }
            RuntimeMessage::Headset { problem } => {
                s.headset = Some(problem.is_none());
                if let Some(problem) = problem {
                    s.push_log(LogLine::error("Blockloom".to_string(), problem));
                }
            }
            RuntimeMessage::Picked { actor } => {
                if s.project()
                    .and_then(|project| project.actor(&actor))
                    .is_none()
                {
                    return;
                }
                s.selected_actor = Some(actor);
                s.end_session();
            }
            RuntimeMessage::ScreenPicked { screen } => {
                s.selected_actor = Some(crate::commands::screens::selection(&screen));
                s.end_session();
            }
            RuntimeMessage::ScreenPlaced { screen, space } => {
                crate::commands::screens::place_from_view(&mut s, &screen, space);
            }
            RuntimeMessage::SceneCamera(camera) => {
                s.scene_camera = Some(camera);
            }
            RuntimeMessage::Placed {
                actor,
                placement,
                offset,
                volume,
            } => {
                crate::commands::place_from_view(&mut s, &actor, placement, offset, volume);
            }
            RuntimeMessage::CorridorShaped { actor, base, path } => {
                let done = crate::commands::corridors::shape_from_view(&mut s, &actor, &base, path);
                if let Err(message) = done {
                    s.push_log(LogLine::error("Blockloom".to_string(), message));
                    // The world still shows the drag; the document wins.
                    crate::commands::resync_runtime(&mut s);
                }
            }
            RuntimeMessage::TerrainStroke { actor, stroke } => {
                if let Err(message) = crate::commands::terrain_stroke(&mut s, &actor, stroke) {
                    s.push_log(LogLine::error("Blockloom".to_string(), message));
                }
            }
            RuntimeMessage::TileStroke {
                actor,
                brush,
                segments,
            } => {
                if let Err(message) =
                    crate::commands::tile_stroke(&mut s, &actor, &brush, &segments)
                {
                    s.push_log(LogLine::error("Blockloom".to_string(), message));
                }
            }
            RuntimeMessage::PlanetStroke { body, points } => {
                let done = crate::commands::planets::stroke(&mut s, &self.app, &body, &points);
                if let Err(message) = done {
                    s.push_log(LogLine::error("Planets".to_string(), message));
                }
            }
            RuntimeMessage::TilePicked { actor, tile } => {
                let serial = s.picked_tile.as_ref().map_or(1, |pick| pick.serial + 1);
                s.picked_tile = Some(crate::state::PickedTile {
                    actor,
                    tile,
                    serial,
                });
            }
            RuntimeMessage::PluginTool {
                plugin,
                tool,
                hits,
                options,
            } => {
                drop(s);
                // Run outside the lock: the command takes it itself.
                if let Err(message) = crate::commands::plugins::run_tool(
                    &self.state,
                    &self.app,
                    &plugin,
                    &tool,
                    &hits,
                    &options,
                ) {
                    let line = LogLine::error("Blockloom".to_string(), message);
                    if let Ok(s) = self.state.lock() {
                        self.publish_log(s, line);
                    }
                }
                return;
            }
            RuntimeMessage::PluginCall {
                actor,
                plugin,
                block,
                args,
            } => {
                let who = name_of(&actor);
                drop(s);
                // Run outside the lock: the command takes it itself.
                if let Err(message) = crate::commands::plugins::run_block(
                    &self.state,
                    &self.app,
                    &actor,
                    &plugin,
                    &block,
                    args,
                ) {
                    let line = LogLine::error(who, message);
                    if let Ok(s) = self.state.lock() {
                        self.publish_log(s, line);
                    }
                }
                return;
            }
            RuntimeMessage::Workbench(event) => match event {
                blockloom_protocol::WorkbenchEvent::Status(status) => {
                    s.workbench_status = Some(status);
                }
                blockloom_protocol::WorkbenchEvent::RehearsalTrace { actor, rows } => {
                    let who = name_of(&actor);
                    let summary = if rows.is_empty() {
                        "No encounter actions fired".to_string()
                    } else {
                        rows.iter()
                            .map(|r| format!("{} ({})", r.reason, r.status))
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    s.workbench_rehearsal = Some(rows);
                    s.push_log(LogLine::say(who, format!("Encounter rehearsal: {summary}")));
                }
                blockloom_protocol::WorkbenchEvent::Notice { message, error } => {
                    s.push_log(if error {
                        LogLine::error("Workbench".to_string(), message)
                    } else {
                        LogLine::say("Workbench".to_string(), message)
                    });
                }
            },
            RuntimeMessage::Fatal { message } => {
                s.running = false;
                s.push_log(LogLine::error("Blockloom".to_string(), message));
            }
        }
        self.app.publish(&mut s);
    }

    /// Adds a line and sends the log on its own, leaving the snapshot alone.
    /// At most one send per `LOG_EVERY`; the next status sends the rest.
    fn publish_log(&self, mut s: std::sync::MutexGuard<'_, crate::state::AppState>, line: LogLine) {
        s.push_log(line);
        let due = s.log_sent_at.is_none_or(|sent| sent.elapsed() >= LOG_EVERY);
        if !due {
            s.log_pending = true;
            return;
        }
        let json = Self::log_json(&mut s);
        drop(s);
        if let Some(json) = json {
            self.app.send(Event::Log(json.into()));
        }
    }

    /// The log as [`Event::Log`] carries it, marked sent.
    fn log_json(s: &mut crate::state::AppState) -> Option<String> {
        s.log_pending = false;
        s.log_sent_at = Some(std::time::Instant::now());
        serde_json::to_string(&crate::state::LogDto {
            total: s.log_total,
            lines: &s.log,
        })
        .inspect_err(|e| tracing::warn!("Couldn't serialize the run log: {e}"))
        .ok()
    }

    /// The runtime's window closed. Its handle is dropped so the next Play
    /// starts a fresh one.
    pub(crate) fn on_runtime_exit(&self, runtime_id: u64) {
        let Ok(mut s) = self.state.lock() else {
            return;
        };
        if s.runtime
            .as_ref()
            .is_none_or(|runtime| runtime.id != runtime_id)
        {
            return;
        }
        s.running = false;
        s.paused = false;
        s.status = None;
        s.runtime = None;
        s.interface_design = None;
        s.interface_layout = None;
        s.preview_port = None;
        s.pointer_locked = false;
        s.ray_tracing = None;
        s.scene_camera = None;
        s.headset = None;
        self.app.send(Event::RuntimeClosed);
        self.app.publish(&mut s);
    }
}

#[cfg(test)]
mod script_status_tests {
    use super::*;
    use blockloom_core::{components::ActorComponent, project::Project};
    use serde_json::json;

    #[test]
    fn scripts_stack_run_in_order_and_shared_paths_are_refused() {
        let temp = tempfile::tempdir().unwrap();
        let backend = Backend::start(crate::AppHandle::new(|_| {}));
        let project = Project::starter("Scripts", Mode::TwoD);
        let id = project.actors.first().unwrap().id.clone();
        {
            let mut state = backend.state.lock().unwrap();
            state.open = Some(crate::state::OpenProject::new(
                project,
                temp.path().into(),
                0,
                false,
                false,
            ));
        }
        let scripts_of = |backend: &Backend| -> Vec<String> {
            let state = backend.state.lock().unwrap();
            let project = state.project().unwrap();
            project
                .actor(&id)
                .unwrap()
                .components
                .scripts()
                .map(str::to_string)
                .collect()
        };
        // First script via the legacy entry point.
        let first: String = backend
            .dispatch("create_script", json!({"actorId": id}))
            .unwrap()
            .as_str()
            .unwrap()
            .to_string();
        // A second one appends rather than replacing the first.
        let second: String = backend
            .dispatch("add_script", json!({"actorId": id}))
            .unwrap()
            .as_str()
            .unwrap()
            .to_string();
        assert_ne!(first, second);
        assert_eq!(scripts_of(&backend), vec![first.clone(), second.clone()]);
        // A new file in another language starts from that language's template.
        let python: String = backend
            .dispatch("add_script", json!({"actorId": id, "language": "python"}))
            .unwrap()
            .as_str()
            .unwrap()
            .to_string();
        assert!(python.ends_with(".py"), "{python}");
        backend
            .dispatch("remove_script", json!({"actorId": id, "path": python}))
            .unwrap();
        assert!(
            backend
                .dispatch("add_script", json!({"actorId": id, "language": "cobol"}))
                .is_err()
        );
        // Shared library code is not runnable.
        assert!(
            backend
                .dispatch(
                    "add_script",
                    json!({"actorId": id, "path": "assets/scripts/shared/util.rs"}),
                )
                .is_err()
        );
        // Duplicates are refused.
        assert!(
            backend
                .dispatch("add_script", json!({"actorId": id, "path": first}))
                .is_err()
        );
        // Order is the run order: moving the second to the front sticks.
        backend
            .dispatch(
                "move_script",
                json!({"actorId": id, "path": second, "index": 0}),
            )
            .unwrap();
        assert_eq!(scripts_of(&backend), vec![second.clone(), first.clone()]);
        // One card edits one slot: rename the front slot by its old path.
        let renamed = "assets/scripts/renamed.rs".to_string();
        backend
            .dispatch(
                "set_actor_component",
                json!({"actorId": id, "name": second, "component": {"component": "Script", "path": renamed}}),
            )
            .unwrap();
        assert_eq!(scripts_of(&backend), vec![renamed.clone(), first.clone()]);
        // Detaching one leaves the other running.
        backend
            .dispatch("remove_script", json!({"actorId": id, "path": renamed}))
            .unwrap();
        assert_eq!(scripts_of(&backend), vec![first.clone()]);
    }

    #[test]
    fn load_results_publish_details_and_preserve_build_failures() {
        let temp = tempfile::tempdir().unwrap();
        let backend = Backend::start(crate::AppHandle::new(|_| {}));
        let mut project = Project::starter("Scripts", Mode::TwoD);
        let actor = project.actors.first_mut().unwrap();
        let id = actor.id.clone();
        let path = "assets/scripts/test.rs";
        actor
            .components
            .insert(ActorComponent::Script { path: path.into() });
        let (incoming, _receiver) = channel();
        {
            let mut state = backend.state.lock().unwrap();
            state.open = Some(crate::state::OpenProject::new(
                project,
                temp.path().into(),
                0,
                false,
                false,
            ));
            state.runtime = Some(RuntimeHandle {
                id: 77,
                mode: Mode::TwoD,
                in_view: true,
                headset: false,
                watching: Default::default(),
                watching_living: Default::default(),
                watching_machine: Default::default(),
                watching_planet: Default::default(),
                watching_system: Default::default(),
                link: Link::Embedded {
                    incoming,
                    world: None,
                },
            });
        }
        let send = |error: Option<&str>| {
            backend.on_runtime_message(
                77,
                RuntimeMessage::ScriptLoaded {
                    actor: id.clone(),
                    path: path.into(),
                    error: error.map(str::to_string),
                },
            )
        };
        send(Some("script ABI mismatch"));
        let state = backend.dispatch("get_state", json!({})).unwrap();
        assert_eq!(state["script_statuses"][path]["stage"], "load_failed");
        assert_eq!(
            state["script_statuses"][path]["error"],
            "script ABI mismatch"
        );
        send(None);
        let state = backend.dispatch("get_state", json!({})).unwrap();
        assert_eq!(state["script_statuses"][path]["stage"], "loaded");
        assert!(state["script_statuses"][path]["error"].is_null());
        backend.state.lock().unwrap().record_script_status(
            path,
            "build_failed",
            Some("compiler error".into()),
        );
        send(None);
        let state = backend.dispatch("get_state", json!({})).unwrap();
        assert_eq!(state["script_statuses"][path]["stage"], "build_failed");
        assert_eq!(state["script_statuses"][path]["error"], "compiler error");
        backend
            .dispatch(
                "write_script",
                json!({"actorId": id, "source": "invalid rust"}),
            )
            .unwrap();
        let state = backend.dispatch("get_state", json!({})).unwrap();
        assert!(state["script_statuses"][path].is_null());
        backend
            .dispatch("check_script", json!({"actorId": id}))
            .unwrap();
        let state = backend.dispatch("get_state", json!({})).unwrap();
        assert_eq!(state["script_statuses"][path]["stage"], "build_failed");
        assert!(
            !state["script_statuses"][path]["error"]
                .as_str()
                .unwrap()
                .is_empty()
        );
        if blockloom_core::script::toolchain_version().is_ok() {
            backend
                .dispatch(
                    "write_script",
                    json!({"actorId": id, "source": "blockloom::export!();"}),
                )
                .unwrap();
            backend
                .dispatch("check_script", json!({"actorId": id}))
                .unwrap();
            let state = backend.dispatch("get_state", json!({})).unwrap();
            assert_eq!(state["script_statuses"][path]["stage"], "built");
        }
    }
}

#[cfg(test)]
mod block_run_tests {
    use super::*;
    use blockloom_core::blocks::{Instruction, InstructionKind, Strand};
    use blockloom_core::project::Project;
    use blockloom_core::vm::{BlockFailure, BlockReport};
    use blockloom_protocol::BlockWatch;
    use serde_json::{Value, json};
    use std::sync::Mutex;

    fn failure(actor: &str, block: &str, message: &str) -> BlockFailure {
        BlockFailure {
            actor: actor.to_string(),
            block: block.to_string(),
            message: message.to_string(),
        }
    }

    #[test]
    fn a_run_reaches_the_window_and_only_failures_outlast_it() {
        let temp = tempfile::tempdir().unwrap();
        let sent: Arc<Mutex<Vec<Value>>> = Default::default();
        let sink = sent.clone();
        let backend = Backend::start(crate::AppHandle::new(move |event| {
            if let Event::Blocks(json) = event {
                let value = serde_json::from_str(&json).unwrap();
                sink.lock().unwrap().push(value);
            }
        }));
        let mut project = Project::starter("Blocks", Mode::TwoD);
        let first = project.actors[0].id.clone();
        let second = project.actors[1].id.clone();
        project.actors[1].graph.strands = vec![
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenStarted),
                    Instruction {
                        id: "bad".to_string(),
                        kind: InstructionKind::StopTweens,
                    },
                ],
            )
            .into(),
        ];
        let (incoming, received) = channel();
        {
            let mut state = backend.state.lock().unwrap();
            state.open = Some(crate::state::OpenProject::new(
                project,
                temp.path().into(),
                0,
                false,
                false,
            ));
            state.running = true;
            state.runtime = Some(RuntimeHandle {
                id: 77,
                mode: Mode::TwoD,
                in_view: true,
                headset: false,
                watching: Default::default(),
                watching_living: Default::default(),
                watching_machine: Default::default(),
                watching_planet: Default::default(),
                watching_system: Default::default(),
                link: Link::Embedded {
                    incoming,
                    world: None,
                },
            });
        }
        let watches = || -> Vec<BlockWatch> {
            received
                .try_iter()
                .filter_map(|message| match message {
                    EditorMessage::WatchBlocks(watch) => Some(watch),
                    _ => None,
                })
                .collect()
        };
        let select = |actor: &str| {
            backend
                .dispatch("select_actor", json!({"actorId": actor}))
                .unwrap();
        };

        // Nothing is asked for until the editor wants it.
        select(&first);
        assert!(watches().is_empty());
        backend
            .dispatch("watch_blocks", json!({"on": true}))
            .unwrap();
        // Then the world follows the canvas that is on show.
        select(&second);
        select(&second);
        let on = |actor: &str| BlockWatch {
            on: true,
            actor: Some(actor.to_string()),
        };
        assert_eq!(watches(), [on(&first), on(&second)]);

        let report = |running: &[&str], failed: Vec<BlockFailure>| {
            backend.on_runtime_message(
                77,
                RuntimeMessage::Blocks(BlockReport {
                    actor: Some(second.clone()),
                    running: running.iter().map(|id| id.to_string()).collect(),
                    waiting: vec!["nap".to_string()],
                    failed,
                }),
            )
        };
        report(&["bad"], vec![failure(&second, "bad", "division by zero")]);
        report(&[], vec![failure(&second, "gone", "it was deleted")]);
        let latest = || sent.lock().unwrap().last().unwrap().clone();
        assert_eq!(
            latest(),
            json!({
                "actor": second,
                "running": [],
                "waiting": ["nap"],
                "failed": {second.as_str(): {
                    "bad": "division by zero",
                    "gone": "it was deleted",
                }},
            })
        );
        backend.on_runtime_message(77, RuntimeMessage::Stopped);
        assert_eq!(latest()["waiting"], json!([]));
        assert_eq!(latest()["failed"][&second]["bad"], "division by zero");

        // Problems points at the block, and forgets one that was deleted.
        let problems = backend.dispatch("problems", json!({})).unwrap();
        let blocks: Vec<&Value> = problems
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["source"] == "blocks")
            .collect();
        assert_eq!(blocks.len(), 1, "{problems}");
        assert_eq!(blocks[0]["block"], json!({"actor": second, "id": "bad"}));
        assert!(
            blocks[0]["message"]
                .as_str()
                .unwrap()
                .ends_with("division by zero")
        );

        backend
            .dispatch("watch_blocks", json!({"on": false}))
            .unwrap();
        assert_eq!(latest(), Value::Null);
        assert_eq!(watches(), [BlockWatch::default()]);
    }
}

#[cfg(test)]
mod editor_phase4_tests {
    use super::*;
    use blockloom_core::{components::ActorComponent, project::Project};
    use serde_json::json;

    fn open_backend(project: Project, temp: &tempfile::TempDir) -> Backend {
        let backend = Backend::start(crate::AppHandle::new(|_| {}));
        {
            let mut state = backend.state.lock().unwrap();
            state.open = Some(crate::state::OpenProject::new(
                project,
                temp.path().into(),
                0,
                false,
                false,
            ));
            let (incoming, _receiver) = channel();
            state.runtime = Some(RuntimeHandle {
                id: 77,
                mode: Mode::TwoD,
                in_view: true,
                headset: false,
                watching: Default::default(),
                watching_living: Default::default(),
                watching_machine: Default::default(),
                watching_planet: Default::default(),
                watching_system: Default::default(),
                link: Link::Embedded {
                    incoming,
                    world: None,
                },
            });
        }
        backend
    }

    #[test]
    fn completions_and_hover_answer_from_the_backend() {
        let temp = tempfile::tempdir().unwrap();
        let backend = open_backend(Project::starter("Scripts", Mode::TwoD), &temp);
        let found = backend
            .dispatch("script_completions", json!({"prefix": "go_t"}))
            .unwrap();
        assert!(
            found
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["insert"] == "go_to"),
            "{found}"
        );
        let hovered = backend
            .dispatch("script_hover", json!({"symbol": "say"}))
            .unwrap();
        assert!(hovered.as_str().unwrap().contains("Actor"), "{hovered}");
        assert!(
            backend
                .dispatch("script_hover", json!({"symbol": "no_such_thing_here"}))
                .unwrap()
                .is_null()
        );
    }

    #[test]
    fn format_script_rewrites_through_rustfmt() {
        let temp = tempfile::tempdir().unwrap();
        let backend = open_backend(Project::starter("Scripts", Mode::TwoD), &temp);
        let id = backend
            .state
            .lock()
            .unwrap()
            .project()
            .unwrap()
            .actors
            .first()
            .unwrap()
            .id
            .clone();
        backend
            .dispatch("create_script", json!({"actorId": id}))
            .unwrap();
        if blockloom_core::script::ide::rustfmt_version().is_err() {
            assert!(
                backend
                    .dispatch("format_script", json!({"actorId": id}))
                    .is_err()
            );
            return;
        }
        backend
            .dispatch(
                "write_script",
                json!({"actorId": id, "source": "use blockloom::*;\nfn start(me: &Actor) {\nlet x=1;\n}\nblockloom::export!(start = start);\n"}),
            )
            .unwrap();
        let formatted = backend
            .dispatch("format_script", json!({"actorId": id}))
            .unwrap();
        assert!(
            formatted.as_str().unwrap().contains("let x = 1;"),
            "{formatted}"
        );
        // Formatting twice is stable, and the file holds the formatted text.
        let again = backend
            .dispatch("format_script", json!({"actorId": id}))
            .unwrap();
        assert_eq!(formatted, again);
    }

    #[test]
    fn clippy_script_answers_without_crashing() {
        let temp = tempfile::tempdir().unwrap();
        let backend = open_backend(Project::starter("Scripts", Mode::TwoD), &temp);
        let id = backend
            .state
            .lock()
            .unwrap()
            .project()
            .unwrap()
            .actors
            .first()
            .unwrap()
            .id
            .clone();
        backend
            .dispatch("create_script", json!({"actorId": id}))
            .unwrap();
        // Missing clippy is an empty answer, not an error; present clippy
        // answers a diagnostics-shaped list.
        let found = backend
            .dispatch("clippy_script", json!({"actorId": id}))
            .unwrap();
        assert!(found.is_array(), "{found}");
    }

    #[test]
    fn runtime_lines_link_back_to_the_script_file() {
        let temp = tempfile::tempdir().unwrap();
        let mut project = Project::starter("Scripts", Mode::TwoD);
        let id = project.actors.first().unwrap().id.clone();
        let path = "assets/scripts/test.rs";
        project
            .actors
            .first_mut()
            .unwrap()
            .components
            .insert(ActorComponent::Script { path: path.into() });
        let backend = open_backend(project, &temp);
        backend.on_runtime_message(
            77,
            RuntimeMessage::Error {
                actor: id.clone(),
                message: "the script panicked in tick".to_string(),
            },
        );
        let state = backend.dispatch("get_state", json!({})).unwrap();
        let last = state["log"].as_array().unwrap().last().unwrap();
        assert_eq!(last["path"], path);
        assert_eq!(last["level"], "error");
    }
}

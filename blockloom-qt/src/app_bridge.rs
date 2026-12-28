//! The one QObject QML talks to. It hosts the backend in this process: each
//! command runs on a worker thread, in the order it was sent, and its answer
//! comes back to the Qt thread as `replied`. State snapshots the backend
//! publishes arrive the same way, coalesced so a burst parses once.

use crate::preview;
use blockloom_app::screen;
use blockloom_app::{AppHandle as BackendHandle, Backend, Event};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use serde_json::{Value, json};
use std::pin::Pin;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QString, state_json, cxx_name = "stateJson")]
        #[qproperty(QString, status_json, cxx_name = "statusJson")]
        #[qproperty(QString, log_json, cxx_name = "logJson")]
        #[qproperty(QString, preview_layout, cxx_name = "previewLayout")]
        #[qproperty(QString, preview_frame, cxx_name = "previewFrame")]
        #[qproperty(QString, screen_json, cxx_name = "screenJson")]
        #[qproperty(QString, app_version, cxx_name = "appVersion")]
        #[qproperty(QString, startup_project, cxx_name = "startupProject")]
        #[qproperty(QString, startup_new_project, cxx_name = "startupNewProject")]
        type AppBridge = super::AppBridgeRust;

        /// Starts the backend. Safe to call more than once.
        #[qinvokable]
        fn start(self: Pin<&mut AppBridge>);

        /// Queues `command` with JSON `arguments`; the answer comes back as
        /// `replied(token, {ok, result, error})`.
        #[qinvokable]
        #[cxx_name = "invokeCommand"]
        fn invoke_command(
            self: Pin<&mut AppBridge>,
            token: i32,
            command: &QString,
            arguments: &QString,
        );

        /// Follows the runtime's preview stream on `port`, or stops following
        /// it when `port` is 0.
        #[qinvokable]
        #[cxx_name = "watchPreview"]
        fn watch_preview(self: Pin<&mut AppBridge>, port: i32);

        /// Streams the screen of the Android device `serial` into
        /// `screenJson`, frames at most `max_width` wide, until called again;
        /// an empty serial stops. Frames arrive as pushed, not polled.
        #[qinvokable]
        #[cxx_name = "watchScreen"]
        fn watch_screen(self: Pin<&mut AppBridge>, serial: &QString, max_width: i32);

        /// Sends one input (`{type: "touch", phase, x, y}` or `{type: "key",
        /// code}`, points as fractions of the frame) to the watched device.
        /// Never waits on the backend's command queue.
        #[qinvokable]
        #[cxx_name = "screenInput"]
        fn screen_input(self: &AppBridge, input: &QString);

        /// Closes the game window, if one is open. Called as the editor exits.
        #[qinvokable]
        fn shutdown(self: Pin<&mut AppBridge>);

        /// The Bevy `KeyCode` name of the key behind a key event's
        /// `nativeScanCode`, or "" where the platform gives none.
        #[qinvokable]
        #[cxx_name = "physicalKey"]
        fn physical_key(self: &AppBridge, scan_code: i32) -> QString;
    }

    unsafe extern "RustQt" {
        #[qsignal]
        fn replied(self: Pin<&mut AppBridge>, token: i32, response: QString);
    }

    impl cxx_qt::Threading for AppBridge {}
}

struct Job {
    token: i32,
    command: String,
    args: Value,
}

pub struct AppBridgeRust {
    state_json: QString,
    status_json: QString,
    log_json: QString,
    preview_frame: QString,
    screen_json: QString,
    preview_layout: QString,
    app_version: QString,
    startup_project: QString,
    startup_new_project: QString,
    backend: Option<Backend>,
    jobs: Option<mpsc::Sender<Job>>,
    preview: Option<preview::Watch>,
    screen: Option<screen::Session>,
}

impl Default for AppBridgeRust {
    fn default() -> Self {
        Self {
            state_json: QString::from("{}"),
            status_json: QString::default(),
            log_json: QString::default(),
            preview_frame: QString::default(),
            screen_json: QString::default(),
            preview_layout: QString::default(),
            app_version: QString::from(env!("CARGO_PKG_VERSION")),
            startup_project: std::env::args_os()
                .skip_while(|arg| arg != "--project")
                .nth(1)
                .map(|path| QString::from(path.to_string_lossy().as_ref()))
                .unwrap_or_default(),
            startup_new_project: new_project_from_args(),
            backend: None,
            jobs: None,
            preview: None,
            screen: None,
        }
    }
}

/// `--new-project NAME [--location DIR] [--mode 2d|3d] [--sample ID]`, as the
/// JSON `create_project` takes, or empty. The Hub starts an editor this way
/// so a project is made by the editor's own creation rules.
fn new_project_from_args() -> QString {
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let value = |flag: &str| {
        args.iter()
            .position(|arg| arg == flag)
            .and_then(|at| args.get(at + 1))
            .cloned()
    };
    let Some(name) = value("--new-project") else {
        return QString::default();
    };
    let mode = match value("--mode").as_deref() {
        Some("3d" | "ThreeD") => "ThreeD",
        _ => "TwoD",
    };
    let mut project = serde_json::json!({"name": name, "mode": mode});
    if let Some(location) = value("--location") {
        project["location"] = location.into();
    }
    if let Some(sample) = value("--sample") {
        project["sample"] = sample.into();
    }
    QString::from(project.to_string())
}

/// The latest value waiting to be handed to the Qt thread. Only one closure
/// is queued per burst, and it takes whatever is newest when it runs.
type Latest = Arc<Mutex<Option<String>>>;

fn post_latest(
    slot: &Latest,
    thread: &cxx_qt::CxxQtThread<qobject::AppBridge>,
    value: String,
    apply: fn(Pin<&mut qobject::AppBridge>, String),
) {
    let Ok(mut held) = slot.lock() else { return };
    let already_queued = held.is_some();
    *held = Some(value);
    if already_queued {
        return;
    }
    drop(held);
    let slot = slot.clone();
    let _ = thread.queue(move |bridge| {
        let taken = slot.lock().ok().and_then(|mut held| held.take());
        if let Some(value) = taken {
            apply(bridge, value);
        }
    });
}

/// State messages waiting for the Qt thread. Unlike status, none may be
/// dropped: each patches the one before. A whole message makes everything
/// before it moot.
type Queue = Arc<Mutex<Vec<String>>>;

fn post_state(queue: &Queue, thread: &cxx_qt::CxxQtThread<qobject::AppBridge>, message: String) {
    let Ok(mut held) = queue.lock() else { return };
    if message.starts_with("{\"full\"") {
        held.clear();
    }
    let already_queued = !held.is_empty();
    held.push(message);
    if already_queued {
        return;
    }
    drop(held);
    let queue = queue.clone();
    let _ = thread.queue(move |bridge| {
        let taken = queue.lock().map(|mut held| std::mem::take(&mut *held));
        if let Ok(messages) = taken
            && !messages.is_empty()
        {
            // One property change per burst: a JSON array of messages.
            let json = format!("[{}]", messages.join(","));
            bridge.set_state_json(QString::from(&json));
        }
    });
}

fn apply_status(bridge: Pin<&mut qobject::AppBridge>, json: String) {
    bridge.set_status_json(QString::from(&json));
}

fn apply_log(bridge: Pin<&mut qobject::AppBridge>, json: String) {
    bridge.set_log_json(QString::from(&json));
}

impl qobject::AppBridge {
    pub fn start(mut self: Pin<&mut Self>) {
        if self.rust().backend.is_some() {
            return;
        }
        let thread = self.qt_thread();
        let pending: Queue = Arc::new(Mutex::new(Vec::new()));
        let status: Latest = Arc::new(Mutex::new(None));
        let log: Latest = Arc::new(Mutex::new(None));
        let sink_thread = thread.clone();
        let sink_pending = pending.clone();
        let handle = BackendHandle::new(move |event| match event {
            Event::State(json) => {
                post_state(&sink_pending, &sink_thread, json.to_string());
            }
            Event::Status(json) => {
                post_latest(&status, &sink_thread, json.to_string(), apply_status);
            }
            Event::Log(json) => {
                post_latest(&log, &sink_thread, json.to_string(), apply_log);
            }
            // This editor never asks for `watch_blocks`.
            Event::Blocks(_) | Event::RuntimeClosed => {}
        });
        let backend = match crate::game_view::host() {
            Some(host) => Backend::start_embedded(handle, host),
            None => Backend::start(handle),
        };
        // The window saves once edits go quiet, and on Play, Build and Close.
        backend.save_when_idle(std::time::Duration::from_millis(1500));

        let (tx, rx) = mpsc::channel::<Job>();
        let worker = backend.clone();
        std::thread::Builder::new()
            .name("blockloom-backend".into())
            .spawn(move || {
                for job in rx {
                    let response = match worker.dispatch(&job.command, job.args) {
                        Ok(result) => json!({ "ok": true, "result": result }),
                        Err(error) => json!({ "ok": false, "error": error }),
                    };
                    let token = job.token;
                    let text = response.to_string();
                    let _ = thread.queue(move |bridge| {
                        bridge.replied(token, QString::from(&text));
                    });
                }
            })
            .expect("failed to start the backend thread");

        if let Ok(json) = backend.frontend_state() {
            self.as_mut()
                .set_state_json(QString::from(&format!("[{json}]")));
        }
        // Lets `blockloom-shell --attach` drive this backend instead of
        // forking a second copy. Best effort: a second editor just works
        // standalone, and the folder locks still keep two owners honest.
        let _ = blockloom_app::attach::serve_attach(backend.clone());
        self.as_mut().rust_mut().backend = Some(backend);
        self.as_mut().rust_mut().jobs = Some(tx);
    }

    pub fn invoke_command(
        self: Pin<&mut Self>,
        token: i32,
        command: &QString,
        arguments: &QString,
    ) {
        let args = match serde_json::from_str::<Value>(&arguments.to_string()) {
            Ok(args) => args,
            Err(error) => {
                let text =
                    json!({ "ok": false, "error": format!("Invalid command arguments: {error}") });
                self.replied(token, QString::from(&text.to_string()));
                return;
            }
        };
        let job = Job {
            token,
            command: command.to_string(),
            args,
        };
        let sent = self
            .rust()
            .jobs
            .as_ref()
            .is_some_and(|jobs| jobs.send(job).is_ok());
        if !sent {
            let text = json!({ "ok": false, "error": "The backend isn't running" });
            self.replied(token, QString::from(&text.to_string()));
        }
    }

    pub fn watch_preview(mut self: Pin<&mut Self>, port: i32) {
        // Dropping the old watch stops its thread.
        self.as_mut().rust_mut().preview = None;
        if port <= 0 {
            self.as_mut().set_preview_frame(QString::default());
            self.as_mut().set_preview_layout(QString::default());
            return;
        }
        let thread = self.qt_thread();
        let latest: Latest = Arc::new(Mutex::new(None));
        let watch = preview::Watch::start(port as u16, move |frame| {
            post_latest(&latest, &thread, frame, |mut bridge, frame| {
                if let Ok(bundle) = serde_json::from_str::<serde_json::Value>(&frame) {
                    bridge
                        .as_mut()
                        .set_preview_layout(QString::from(bundle["layout"].as_str().unwrap_or("")));
                    bridge.set_preview_frame(QString::from(bundle["frame"].as_str().unwrap_or("")));
                }
            });
        });
        self.as_mut().rust_mut().preview = Some(watch);
    }

    pub fn watch_screen(mut self: Pin<&mut Self>, serial: &QString, max_width: i32) {
        // Dropping the old session ends its stream.
        self.as_mut().rust_mut().screen = None;
        self.as_mut().set_screen_json(QString::default());
        let serial = serial.to_string();
        if serial.is_empty() {
            return;
        }
        let thread = self.qt_thread();
        let latest: Latest = Arc::new(Mutex::new(None));
        let sink = Arc::new(move |event: screen::Event| {
            let json = match event {
                screen::Event::Frame(frame) => serde_json::to_string(&frame).ok(),
                screen::Event::Failed(error) => Some(json!({ "error": error }).to_string()),
            };
            if let Some(json) = json {
                post_latest(&latest, &thread, json, |bridge, json| {
                    bridge.set_screen_json(QString::from(&json));
                });
            }
        });
        let width = u32::try_from(max_width).unwrap_or(screen::DEFAULT_WIDTH);
        let session = screen::Session::start(&serial, width, sink);
        self.as_mut().rust_mut().screen = Some(session);
    }

    pub fn screen_input(&self, input: &QString) {
        let Some(session) = &self.rust().screen else {
            return;
        };
        if let Ok(input) = serde_json::from_str::<screen::Input>(&input.to_string()) {
            session.send(input);
        }
    }

    pub fn physical_key(&self, scan_code: i32) -> QString {
        let name = u32::try_from(scan_code)
            .ok()
            .and_then(blockloom_protocol::keys::physical_key);
        QString::from(name.unwrap_or_default())
    }

    pub fn shutdown(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().preview = None;
        self.as_mut().rust_mut().screen = None;
        if let Some(backend) = &self.rust().backend {
            backend.shutdown();
        }
    }
}

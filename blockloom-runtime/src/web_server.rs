//! The web player's integrated server: the simulation in a Web Worker, with
//! the page's world as its client, the way a desktop game runs it on a
//! thread. The page starts the worker from the same player module (see
//! `blockloom_core::web_build`); these are both halves.
//!
//! Messages are `{kind, ...}` objects. Page to worker: `init` (files,
//! scripts), `start` (mode, rate, saves), `input` and `editor` (JSON).
//! Worker to page: `ticks` (JSON per tick), `store` (a save to keep in
//! localStorage), `error`.

use crate::server::{ClientInput, JsonServer, ServerLink, ServerTick};
use blockloom_core::scene::Mode;
use blockloom_protocol::EditorMessage;
use js_sys::{Array, Object, Reflect};
use std::cell::{Cell, RefCell};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

thread_local! {
    static WORKER: RefCell<Option<web_sys::Worker>> = const { RefCell::new(None) };
    static ARRIVED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static ALIVE: Cell<bool> = const { Cell::new(false) };
    static SERVER: RefCell<Option<JsonServer>> = const { RefCell::new(None) };
}

fn message(kind: &str, fields: &[(&str, JsValue)]) -> Object {
    let object = Object::new();
    let _ = Reflect::set(&object, &"kind".into(), &kind.into());
    for (name, value) in fields {
        let _ = Reflect::set(&object, &(*name).into(), value);
    }
    object
}

fn field(object: &JsValue, name: &str) -> JsValue {
    Reflect::get(object, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

// The page's side.

/// Follows `worker` as this world's server.
pub(crate) fn connect(worker: web_sys::Worker) {
    let on_message =
        Closure::<dyn FnMut(web_sys::MessageEvent)>::new(|event: web_sys::MessageEvent| {
            let data = event.data();
            match field(&data, "kind").as_string().as_deref() {
                Some("ticks") => {
                    let ticks = Array::from(&field(&data, "ticks"));
                    ARRIVED.with_borrow_mut(|arrived| {
                        arrived.extend(ticks.iter().filter_map(|tick| tick.as_string()))
                    });
                }
                Some("store") => {
                    let kept = crate::web::keep_save(
                        &field(&data, "key").as_string().unwrap_or_default(),
                        field(&data, "value").as_string().as_deref(),
                    );
                    if let Some(why) = kept {
                        post(&message("kept", &[("why", why.into())]));
                    }
                }
                // The first word of a stopping server is the one worth showing.
                Some("error") if ALIVE.replace(false) => {
                    let text = field(&data, "message")
                        .as_string()
                        .unwrap_or_else(|| "the game's server stopped".into());
                    crate::web::show_error(&text);
                }
                Some("stopped") => ALIVE.set(false),
                _ => {}
            }
        });
    worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    on_message.forget();
    let on_error = Closure::<dyn FnMut(web_sys::ErrorEvent)>::new(|event: web_sys::ErrorEvent| {
        if ALIVE.replace(false) {
            crate::web::show_error(&format!("the game's server stopped: {}", event.message()));
        }
    });
    worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
    on_error.forget();
    WORKER.set(Some(worker));
}

/// Whether the page handed this world a worker to run its game.
pub(crate) fn has_worker() -> bool {
    WORKER.with_borrow(|w| w.is_some())
}

fn post(object: &Object) {
    WORKER.with_borrow(|worker| {
        if let Some(worker) = worker {
            let _ = worker.post_message(object);
        }
    });
}

/// The worker as a [`ServerLink`]. The worker itself lives in this thread's
/// locals: JS values can't cross threads, and the page has one.
pub(crate) struct WorkerServer;

impl WorkerServer {
    /// Asks the worker for a `mode` server ticking at `rate`.
    pub(crate) fn start(mode: Mode, rate: f32) -> Self {
        let mode = match mode {
            Mode::TwoD => "2d",
            Mode::ThreeD => "3d",
        };
        post(&message(
            "start",
            &[
                ("mode", mode.into()),
                ("rate", rate.into()),
                ("saves", crate::web::page_saves().into()),
            ],
        ));
        ALIVE.set(true);
        Self
    }
}

impl ServerLink for WorkerServer {
    fn ticks(&mut self) -> Vec<ServerTick> {
        ARRIVED
            .take()
            .iter()
            .filter_map(|json| serde_json::from_str(json).ok())
            .collect()
    }

    fn send(&mut self, input: ClientInput) {
        if let Ok(json) = serde_json::to_string(&input) {
            post(&message("input", &[("json", json.into())]));
        }
    }

    fn editor(&mut self, message_: EditorMessage) {
        let json = blockloom_protocol::encode(&message_);
        post(&message("editor", &[("json", json.into())]));
    }

    fn is_running(&self) -> bool {
        ALIVE.get()
    }
}

// The worker's side.

/// Whether this module runs in the server's worker.
pub(crate) fn in_worker() -> bool {
    js_sys::global()
        .dyn_into::<web_sys::DedicatedWorkerGlobalScope>()
        .is_ok()
}

fn post_to_page(object: &Object) {
    if let Ok(scope) = js_sys::global().dyn_into::<web_sys::DedicatedWorkerGlobalScope>() {
        let _ = scope.post_message(object);
    }
}

pub(crate) fn post_store(key: &str, value: Option<&str>) {
    let value = value.map_or(JsValue::NULL, JsValue::from_str);
    post_to_page(&message("store", &[("key", key.into()), ("value", value)]));
}

pub(crate) fn post_error(text: &str) {
    post_to_page(&message("error", &[("message", text.into())]));
}

/// The worker's first message: the same files and script modules the page
/// mounted.
#[wasm_bindgen]
pub fn server_init(files: JsValue, scripts: JsValue) {
    crate::web::show_panics();
    blockloom_core::init();
    crate::web::mount(&files, &scripts);
}

/// Builds the server the page's world asked for, seeded with the page's
/// saves. Returns its ticks a second.
#[wasm_bindgen]
pub fn server_start(mode: &str, rate: f32, saves: JsValue) -> f64 {
    let saves = saves
        .dyn_ref::<Object>()
        .map(|saves| {
            crate::web::entries(saves)
                .filter_map(|(key, value)| Some((key, value.as_string()?)))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    crate::web::seed_worker_store(saves);
    let mode = if mode == "3d" {
        Mode::ThreeD
    } else {
        Mode::TwoD
    };
    let server = JsonServer::new(mode, rate, |app| {
        crate::web::register_game_files(app);
    });
    let rate = server.rate();
    SERVER.set(Some(server));
    rate
}

#[wasm_bindgen]
pub fn server_input(json: &str) -> Result<(), JsValue> {
    SERVER.with_borrow(|server| match server {
        Some(server) => server.input(json).map_err(|e| JsValue::from_str(&e)),
        None => Ok(()),
    })
}

#[wasm_bindgen]
pub fn server_kept(why: &str) {
    crate::web::set_unsaved(why);
}

#[wasm_bindgen]
pub fn server_editor(json: &str) -> Result<(), JsValue> {
    SERVER.with_borrow(|server| match server {
        Some(server) => server.editor(json).map_err(|e| JsValue::from_str(&e)),
        None => Ok(()),
    })
}

/// One fixed tick: each tick's JSON, or nothing once the server stopped.
#[wasm_bindgen]
pub fn server_step() -> Option<Array> {
    SERVER.with_borrow_mut(|server| {
        let ticks = server.as_mut()?.step()?;
        Some(ticks.into_iter().map(JsValue::from).collect())
    })
}

//! The browser player (Phase 8): a built game as a wasm module.
//!
//! A web build (see `blockloom_core::build`) starts with a page that
//! unpacks the player, the pack, startup files and each script's wasm
//! module, then calls [`start_game`] once the player clicks to play (audio
//! needs that gesture). The files are mounted in [`blockloom_core::vfs`] and
//! served from memory. Hosted builds add scene assets as they arrive. A page
//! that passes none falls back to fetching them from its server (a folder
//! deploy). Saves live in localStorage under the pack's id, pointer lock goes
//! through the browser's own API on a click, and a fatal error lands on the
//! page as an overlay - there is no process to exit. Blocks run on the VM.

pub mod compute;
pub(crate) mod scenes;
pub mod typing;

use crate::player::Launch;
use bevy::app::PluginGroup;
use bevy::asset::io::wasm::HttpWasmAssetReader;
use bevy::asset::io::{
    AssetReader, AssetReaderError, AssetSourceBuilder, AssetSourceId, PathStream, Reader, VecReader,
};
use bevy::prelude::AssetApp;
use blockloom_core::living::shelf::Shelf;
use blockloom_core::pack::GamePack;
use blockloom_core::save::SaveData;
use js_sys::{Object, Uint8Array, WebAssembly};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::Path;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

thread_local! {
    /// Each script's compiled module, keyed by its library's path in the
    /// game folder (`.blockloom/build/player.wasm`).
    static SCRIPTS: RefCell<HashMap<String, WebAssembly::Module>> = RefCell::default();
    /// The canvas the game draws into, for pointer lock.
    static CANVAS: RefCell<Option<web_sys::Element>> = const { RefCell::new(None) };
    /// Whether the game wants the pointer locked; a click on the canvas asks
    /// the browser for it, since only a gesture can.
    static WANTS_LOCK: Cell<bool> = const { Cell::new(false) };
    static READY: Cell<bool> = const { Cell::new(false) };
}

/// Boots the game `pack_json` describes onto `canvas` (a CSS selector, or
/// nothing for a canvas Bevy appends itself). `files` maps each game file's
/// path to its bytes and `scripts` each script library's path to its compiled
/// `WebAssembly.Module`; either may be left out. Reports a bad pack back to
/// the page rather than starting half a world.
#[wasm_bindgen]
pub fn start_game(
    pack_json: &str,
    canvas: Option<String>,
    files: JsValue,
    scripts: JsValue,
    server: JsValue,
) -> Result<(), JsValue> {
    // A bare wasm trap says nothing: forward panics to the devtools console
    // with their message, the way a native run prints them to stderr.
    #[cfg(target_arch = "wasm32")]
    show_panics();
    // Before the pack is read: a saved document names Blockloom's own
    // reporter blocks, which have to be registered to evaluate.
    blockloom_core::init();
    let pack = match GamePack::from_json(pack_json, "game.pack") {
        Ok(pack) => pack,
        Err(message) => {
            show_error(&message);
            return Err(JsValue::from_str(&message));
        }
    };
    mount(&files, &scripts);
    // The page's worker runs the game; this world draws it.
    if let Ok(worker) = server.dyn_into::<web_sys::Worker>() {
        crate::web_server::connect(worker);
    }
    if let Some(selector) = &canvas {
        watch_canvas(selector);
    }
    let launch = Launch::from_pack(pack);
    let mode = launch.mode();
    let title = launch.title();

    let mut app = bevy::prelude::App::new();
    register_game_files(&mut app);
    let plugins = bevy::prelude::DefaultPlugins
        .set(bevy::prelude::WindowPlugin {
            primary_window: Some(bevy::prelude::Window {
                title: title.clone(),
                resolution: bevy::window::WindowResolution::new(
                    blockloom_protocol::GAME_SIZE.0,
                    blockloom_protocol::GAME_SIZE.1,
                ),
                canvas,
                // The page sizes the canvas's parent; the game follows it.
                fit_canvas_to_parent: true,
                ..Default::default()
            }),
            ..Default::default()
        })
        .set(crate::asset_plugin());
    crate::xr::add_plugins(&mut app, plugins, &title, mode.is_3d());
    // Bevy's panic handler replaced ours while the plugins were added.
    #[cfg(target_arch = "wasm32")]
    show_panics();
    crate::add_world(&mut app, mode, launch.into_engine());
    crate::xr::register(&mut app);
    typing::register(&mut app);
    app.run();
    Ok(())
}

/// Serves the mounted game files, and those a run makes, to the asset server. Registered ahead of
/// the asset plugin, which builds its sources then.
pub(crate) fn register_game_files(app: &mut bevy::prelude::App) {
    app.register_asset_source(
        AssetSourceId::Default,
        AssetSourceBuilder::new(|| Box::new(GameFiles::default())),
    );
    crate::worldgen::add_source(app);
}

/// Mounts the game files and script modules the page unpacked, here or in
/// the server's worker.
pub(crate) fn mount(files: &JsValue, scripts: &JsValue) {
    if let Some(files) = files.dyn_ref::<Object>() {
        blockloom_core::vfs::mount(entries(files).filter_map(|(path, bytes)| {
            Some((path, bytes.dyn_into::<Uint8Array>().ok()?.to_vec()))
        }));
    }
    // Shipped plugins read their files from what the page mounted.
    #[cfg(feature = "plugins")]
    blockloom_plugin_host::files::set_reader(blockloom_core::vfs::read);
    if let Some(scripts) = scripts.dyn_ref::<Object>() {
        SCRIPTS.with_borrow_mut(|known| {
            known.extend(entries(scripts).filter_map(|(path, module)| {
                Some((
                    blockloom_core::vfs::key(Path::new(&path)),
                    module.dyn_into::<WebAssembly::Module>().ok()?,
                ))
            }));
        });
    }
}

/// Whether this player can put a 3D game on a headset.
#[wasm_bindgen]
pub fn has_vr() -> bool {
    cfg!(feature = "xr")
}

/// The opening world has finished loading assets and warming its render pipelines.
#[wasm_bindgen]
pub fn game_ready() -> bool {
    READY.get()
}

pub(crate) fn world_ready() {
    READY.set(true);
}

/// Every actor in the running world as the blocks last sensed it, as JSON
/// `{id: {name, position}}`: what the page (or a smoke test) can ask of a
/// game without reading pixels.
#[wasm_bindgen]
pub fn game_actors() -> String {
    let actors: serde_json::Map<String, serde_json::Value> =
        blockloom_core::sense::read(|sensors| {
            sensors
                .actors
                .iter()
                .map(|(id, actor)| {
                    (
                        id.clone(),
                        serde_json::json!({ "name": actor.name, "position": actor.position }),
                    )
                })
                .collect()
        });
    serde_json::Value::Object(actors).to_string()
}

/// A JS object's own `[key, value]` pairs.
pub(crate) fn entries(object: &Object) -> impl Iterator<Item = (String, JsValue)> {
    Object::entries(object).into_iter().filter_map(|entry| {
        let pair = entry.dyn_into::<js_sys::Array>().ok()?;
        Some((pair.get(0).as_string()?, pair.get(1)))
    })
}

/// The compiled module the page handed over for the script at `relative`
/// (its source path), if the build made one.
pub(crate) fn script_module(relative: &str) -> Option<WebAssembly::Module> {
    compiled(&blockloom_core::script::library_path(
        Path::new(""),
        relative,
    ))
}

/// The module the page compiled from the build's `.wasm` at `path` in the
/// game folder: a script's own, or one of a component's core modules.
pub(crate) fn compiled(path: &Path) -> Option<WebAssembly::Module> {
    let key = blockloom_core::vfs::key(path);
    SCRIPTS.with_borrow(|known| known.get(&key).cloned())
}

/// Game files for the asset server: the mounted ones, or with none mounted,
/// whatever the page's server has at the same path.
struct GameFiles {
    server: HttpWasmAssetReader,
}

impl Default for GameFiles {
    fn default() -> Self {
        Self {
            server: HttpWasmAssetReader::new(""),
        }
    }
}

impl AssetReader for GameFiles {
    async fn read<'a>(&'a self, path: &'a Path) -> Result<VecReader, AssetReaderError> {
        if let Some(bytes) = blockloom_core::vfs::mounted(path) {
            return Ok(VecReader::new(bytes.to_vec()));
        }
        if blockloom_core::vfs::is_mounted() {
            return Err(AssetReaderError::NotFound(path.to_path_buf()));
        }
        let mut reader = self.server.read(path).await?;
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        Ok(VecReader::new(bytes))
    }

    async fn read_meta<'a>(&'a self, path: &'a Path) -> Result<VecReader, AssetReaderError> {
        // Meta files are never shipped (see `asset_plugin`).
        Err(AssetReaderError::NotFound(path.to_path_buf()))
    }

    async fn read_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> Result<Box<PathStream>, AssetReaderError> {
        Err(AssetReaderError::NotFound(path.to_path_buf()))
    }

    async fn is_directory<'a>(&'a self, _path: &'a Path) -> Result<bool, AssetReaderError> {
        Ok(false)
    }
}

/// Remembers the canvas and asks for pointer lock on a click while the game
/// wants it: the browser only grants a lock inside a user gesture.
fn watch_canvas(selector: &str) {
    let Some(canvas) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.query_selector(selector).ok().flatten())
    else {
        return;
    };
    let target = canvas.clone();
    let click = Closure::<dyn FnMut()>::new(move || {
        if WANTS_LOCK.get() && !pointer_locked() {
            target.request_pointer_lock();
        }
    });
    let _ = canvas.add_event_listener_with_callback("pointerdown", click.as_ref().unchecked_ref());
    // Listens for the whole page's life.
    click.forget();
    CANVAS.set(Some(canvas));
}

fn pointer_locked() -> bool {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.pointer_lock_element())
        .is_some()
}

/// What `lock mouse` is in a browser. Locking waits for the next click on
/// the canvas (tried now too, which a browser allows after a recent
/// gesture); unlocking lets go at once.
pub(crate) fn want_pointer_lock(wanted: bool) {
    if WANTS_LOCK.replace(wanted) == wanted {
        return;
    }
    if wanted {
        CANVAS.with_borrow(|canvas| {
            if let Some(canvas) = canvas {
                canvas.request_pointer_lock();
            }
        });
    } else {
        // The embedding page can own the lock after a fullscreen focus change.
        CANVAS.with_borrow(|canvas| {
            if let Some(canvas) = canvas
                && let Ok(event) = web_sys::Event::new("blockloom-unlock")
            {
                let _ = canvas.dispatch_event(&event);
            }
        });
        if pointer_locked()
            && let Some(document) = web_sys::window().and_then(|window| window.document())
        {
            document.exit_pointer_lock();
        }
    }
}

/// Pins a fatal message onto the page. Does nothing where there is no
/// document (a headless smoke test), so the caller still returns the error.
/// Puts a panic's message on the page as well as in the console, since the
/// trap that follows only reads "unreachable".
#[cfg(target_arch = "wasm32")]
pub(crate) fn show_panics() {
    std::panic::set_hook(Box::new(|info| {
        console_error(&format!("blockloom: panic: {info}"));
        show_error(&format!("the game stopped: {info}"));
    }));
}

pub fn show_error(message: &str) {
    // A worker has no page of its own: the page shows it.
    if crate::web_server::in_worker() {
        crate::web_server::post_error(message);
        return;
    }
    let _ = overlay(message);
}

fn overlay(message: &str) -> Option<()> {
    let document = web_sys::window()?.document()?;
    let body = document.body()?;
    let element = document.create_element("div").ok()?;
    element
        .set_attribute(
            "style",
            "position:fixed;left:16px;right:16px;bottom:16px;padding:12px 16px;\
             background:#3a1414;color:#ffd7d7;font:14px sans-serif;white-space:pre-wrap;\
             border:1px solid #a33;border-radius:8px;z-index:2147483647;",
        )
        .ok()?;
    // The page's own error box steps aside for this one.
    let _ = element.set_attribute("data-blockloom-error", "");
    element.set_text_content(Some(&format!("Blockloom: {message}")));
    body.append_child(&element).ok()?;
    Some(())
}

/// A player-side error where `eprintln!` would go on native. Standard output
/// is nowhere on wasm (printing panics), so it goes to the devtools console.
pub(crate) fn console_error(message: &str) {
    web_sys::console::error_1(&JsValue::from_str(message));
}

/// Reads one named save slot from localStorage in `branch` (`None` = author).
pub(crate) fn load_save_slot_in(
    project_id: &str,
    branch: Option<&str>,
    slot: &str,
) -> Result<SaveData, String> {
    let key = save_key_slot_in(project_id, branch, slot)?;
    let text = storage()
        .and_then(|store| store.get_item(&key).ok())
        .flatten();
    Ok(match text {
        Some(text) => serde_json::from_str(&text).unwrap_or_default(),
        None => SaveData::default(),
    })
}

/// Writes one named save slot to localStorage in `branch` (`None` = author).
pub(crate) fn store_save_slot_in(
    project_id: &str,
    branch: Option<&str>,
    slot: &str,
    data: &SaveData,
) -> Result<(), String> {
    let key = save_key_slot_in(project_id, branch, slot)?;
    let store = storage().ok_or_else(|| "this browser won't keep saves".to_string())?;
    let text = serde_json::to_string(data).map_err(|e| e.to_string())?;
    store
        .set_item(&key, &text)
        .map_err(|_| "this browser won't keep saves".to_string())
}

/// Deletes one named save slot from localStorage in `branch`.
pub(crate) fn delete_save_slot_in(
    project_id: &str,
    branch: Option<&str>,
    slot: &str,
) -> Result<(), String> {
    let key = save_key_slot_in(project_id, branch, slot)?;
    let store = storage().ok_or_else(|| "this browser won't keep saves".to_string())?;
    blockloom_core::living::shelf::delete(&LivingShelf, &key);
    store
        .remove_item(&key)
        .map_err(|_| "could not remove a save".to_string())
}

/// A save's name, for what is kept beside it.
pub(crate) fn save_name(
    project_id: &str,
    branch: Option<&str>,
    slot: &str,
) -> Result<String, String> {
    save_key_slot_in(project_id, branch, slot)
}

/// Where living worlds are kept: see `blockloom_core::living::shelf`.
pub(crate) struct LivingShelf;

impl Shelf for LivingShelf {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        storage()
            .ok_or("this browser won't keep saves")?
            .get_item(name)
            .map_err(|_| "this browser's saves can't be read".to_string())
    }

    fn set(&self, name: &str, text: &str) -> Result<(), String> {
        storage()
            .ok_or("this browser won't keep saves")?
            .set_item(name, text)
            .map_err(|_| NO_ROOM.to_string())
    }

    fn remove(&self, name: &str) -> Result<(), String> {
        storage()
            .ok_or("this browser won't keep saves")?
            .remove_item(name)
            .map_err(|_| "this browser's saves can't be changed".to_string())
    }
}

const NO_ROOM: &str = "this browser has no room left for the living world: clear other sites' data, or make the world's history shorter";

thread_local! {
    /// In the worker: why the page couldn't keep what it was sent.
    static UNSAVED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Why the last write of the living world isn't in the page's storage.
pub(crate) fn unsaved_living() -> Option<String> {
    UNSAVED.with_borrow(Clone::clone)
}

/// The page says how a write went. Empty is well.
pub(crate) fn set_unsaved(why: &str) {
    UNSAVED.set((!why.is_empty()).then(|| why.to_string()));
}

/// Every slot with an entry in localStorage for `branch`, default first.
pub(crate) fn list_save_slots_in(
    project_id: &str,
    branch: Option<&str>,
) -> Result<Vec<String>, String> {
    use blockloom_core::save::DEFAULT_SLOT;
    let plain = save_key_in(project_id, branch)?;
    let Some(store) = storage() else {
        return Ok(Vec::new());
    };
    let branched = branch
        .map(blockloom_core::save::normalize_branch)
        .transpose()?
        .flatten()
        .is_some();
    let prefix = if branched {
        plain.clone()
    } else {
        format!("{plain}__")
    };
    let Ok(len) = store.length() else {
        return Ok(Vec::new());
    };
    let mut slots = Vec::new();
    for i in 0..len {
        let Ok(Some(key)) = store.key(i) else {
            continue;
        };
        if key == plain {
            slots.push(DEFAULT_SLOT.to_string());
        } else if let Some(slot) = key.strip_prefix(&prefix)
            && !slot.is_empty()
            && slot == blockloom_core::save::normalize_slot(slot)
        {
            slots.push(slot.to_string());
        }
    }
    slots.sort();
    slots.dedup();
    if let Some(at) = slots.iter().position(|s| s == DEFAULT_SLOT) {
        let default = slots.remove(at);
        slots.insert(0, default);
    }
    Ok(slots)
}

/// localStorage as the plain table plugin saves are kept in.
pub(crate) struct LocalKv;

impl blockloom_plugin_host::storage::KvBackend for LocalKv {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        let store = storage().ok_or("this browser won't keep saves")?;
        store
            .get_item(key)
            .map_err(|_| "could not read a save".to_string())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let store = storage().ok_or("this browser won't keep saves")?;
        store
            .set_item(key, value)
            .map_err(|_| "this browser has no room for that save".to_string())
    }

    fn remove(&self, key: &str) -> Result<(), String> {
        let store = storage().ok_or("this browser won't keep saves")?;
        store
            .remove_item(key)
            .map_err(|_| "could not remove a save".to_string())
    }

    fn keys(&self) -> Result<Vec<String>, String> {
        let store = storage().ok_or("this browser won't keep saves")?;
        let count = store
            .length()
            .map_err(|_| "could not list saves".to_string())?;
        Ok((0..count)
            .filter_map(|i| store.key(i).ok().flatten())
            .collect())
    }
}

/// A project's plugin saves in `branch`, always ending in `/` so prefixes
/// never match sibling branches.
pub(crate) fn plugin_save_prefix_in(
    project_id: &str,
    branch: Option<&str>,
) -> Result<String, String> {
    match branch
        .map(blockloom_core::save::normalize_branch)
        .transpose()?
        .flatten()
    {
        Some(b) => Ok(format!("blockloom-plugin-save-branch:{project_id}:{b}/")),
        None => Ok(format!("blockloom-plugin-save:{project_id}/")),
    }
}

fn save_key_in(project_id: &str, branch: Option<&str>) -> Result<String, String> {
    match branch
        .map(blockloom_core::save::normalize_branch)
        .transpose()?
        .flatten()
    {
        Some(b) => Ok(format!("blockloom-save-branch:{project_id}:{b}/")),
        None => Ok(format!("blockloom-save:{project_id}")),
    }
}

/// The localStorage key for one named save slot inside `branch`.
/// Branched keys separate branch and slot with `/` so branch `a` + slot `b`
/// can never collide with branch `a__b`.
fn save_key_slot_in(project_id: &str, branch: Option<&str>, slot: &str) -> Result<String, String> {
    let base = save_key_in(project_id, branch)?;
    let slot = blockloom_core::save::normalize_slot(slot);
    if slot == blockloom_core::save::DEFAULT_SLOT {
        Ok(base)
    } else if base.ends_with('/') {
        Ok(format!("{base}{slot}"))
    } else {
        Ok(format!("{base}__{slot}"))
    }
}

/// localStorage, or in the server's worker (which has none) the copy the
/// page handed it, whose writes go back to the page.
enum Store {
    Page(web_sys::Storage),
    Worker,
}

thread_local! {
    static WORKER_STORE: RefCell<Option<std::collections::BTreeMap<String, String>>> =
        const { RefCell::new(None) };
    static HOST_SAVE: RefCell<Option<js_sys::Function>> = const { RefCell::new(None) };
}

/// The sandbox's parent supplies only this game's entries before the first tick.
#[wasm_bindgen]
pub fn connect_saves(saves: Object, write: js_sys::Function) {
    seed_worker_store(entries(&saves).filter_map(|(key, value)| Some((key, value.as_string()?))));
    HOST_SAVE.set(Some(write));
}

fn forward_save(key: &str, value: Option<&str>) -> Result<(), JsValue> {
    HOST_SAVE.with_borrow(|host| {
        if let Some(host) = host {
            let text = value.map_or(JsValue::NULL, JsValue::from_str);
            host.call2(&JsValue::UNDEFINED, &key.into(), &text)?;
        } else {
            crate::web_server::post_store(key, value);
        }
        Ok(())
    })
}

/// Gives a worker the page's saves.
pub(crate) fn seed_worker_store(entries: impl IntoIterator<Item = (String, String)>) {
    WORKER_STORE.set(Some(entries.into_iter().collect()));
}

impl Store {
    fn get_item(&self, key: &str) -> Result<Option<String>, JsValue> {
        match self {
            Self::Page(store) => store.get_item(key),
            Self::Worker => {
                Ok(WORKER_STORE.with_borrow(|s| s.as_ref().and_then(|s| s.get(key).cloned())))
            }
        }
    }

    fn set_item(&self, key: &str, value: &str) -> Result<(), JsValue> {
        match self {
            Self::Page(store) => store.set_item(key, value),
            Self::Worker => {
                WORKER_STORE.with_borrow_mut(|s| {
                    s.get_or_insert_default().insert(key.into(), value.into())
                });
                forward_save(key, Some(value))
            }
        }
    }

    fn remove_item(&self, key: &str) -> Result<(), JsValue> {
        match self {
            Self::Page(store) => store.remove_item(key),
            Self::Worker => {
                WORKER_STORE.with_borrow_mut(|s| s.get_or_insert_default().remove(key));
                forward_save(key, None)
            }
        }
    }

    fn length(&self) -> Result<u32, JsValue> {
        match self {
            Self::Page(store) => store.length(),
            Self::Worker => {
                Ok(WORKER_STORE.with_borrow(|s| s.as_ref().map_or(0, |s| s.len())) as u32)
            }
        }
    }

    fn key(&self, index: u32) -> Result<Option<String>, JsValue> {
        match self {
            Self::Page(store) => store.key(index),
            Self::Worker => Ok(WORKER_STORE.with_borrow(|s| {
                s.as_ref()
                    .and_then(|s| s.keys().nth(index as usize).cloned())
            })),
        }
    }
}

fn storage() -> Option<Store> {
    if WORKER_STORE.with_borrow(|s| s.is_some()) {
        return Some(Store::Worker);
    }
    let window = web_sys::window()?;
    if let Ok(Some(store)) = window.local_storage() {
        return Some(Store::Page(store));
    }
    // Without a host or storage access, keep saves for this run.
    seed_worker_store([]);
    Some(Store::Worker)
}

/// The page's saves, for its server's worker.
pub(crate) fn page_saves() -> js_sys::Object {
    let saves = js_sys::Object::new();
    if let Some(store) = storage() {
        for i in 0..store.length().unwrap_or(0) {
            if let Ok(Some(key)) = store.key(i)
                && (key.starts_with("blockloom-") || key.starts_with("blockloom:surfaces:"))
                && let Ok(Some(value)) = store.get_item(&key)
            {
                let _ = js_sys::Reflect::set(&saves, &key.into(), &value.into());
            }
        }
    }
    saves
}

pub(crate) fn surface_read(key: &str) -> Result<Option<String>, String> {
    storage()
        .ok_or("no storage")?
        .get_item(key)
        .map_err(|e| format!("{e:?}"))
}

pub(crate) fn surface_write(key: &str, text: &str) -> Result<(), String> {
    storage()
        .ok_or("no storage")?
        .set_item(key, text)
        .map_err(|e| format!("{e:?}"))
}

/// A save the worker wrote, kept on the page. Answers why a living world's
/// couldn't be, or that it could: the worker has no way to see.
pub(crate) fn keep_save(key: &str, value: Option<&str>) -> Option<String> {
    use blockloom_core::living::{shelf, store::Trouble};
    let living = key.starts_with(shelf::COPY) || key.starts_with(shelf::SINCE);
    if let Some(why) = value.and_then(|text| shelf::refusal(&LivingShelf, key, text)) {
        return Some(why.to_string());
    }
    let kept = storage().is_some_and(|store| {
        match value {
            Some(value) => store.set_item(key, value),
            None => store.remove_item(key),
        }
        .is_ok()
    });
    (living && value.is_some()).then(|| {
        if kept {
            String::new()
        } else {
            Trouble::Disk(NO_ROOM.to_string()).to_string()
        }
    })
}

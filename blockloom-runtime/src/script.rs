//! Loading and running an actor's compiled Rust script.
//!
//! The editor builds `assets/scripts/*.rs` into shared libraries before Play
//! (see `blockloom_core::script`); this half opens them, checks they were
//! built against the ABI this binary speaks, and calls their entry points
//! once a frame.
//!
//! A script reads the world through the same frame snapshot the block
//! reporters read (`sense`), and everything it does comes back as a
//! [`Effect`] - the same ones the VM emits, applied by the same systems. So a
//! script and a canvas can drive one actor between them, and neither has to
//! know about the other.

use blockloom_core::script::abi;
#[cfg(not(target_arch = "wasm32"))]
use blockloom_core::script::abi::HostApi;
#[cfg(not(target_arch = "wasm32"))]
use std::ffi::c_void;
use std::path::Path;

#[cfg(not(target_arch = "wasm32"))]
type StartFn = unsafe extern "C" fn(*mut c_void, *const HostApi);
#[cfg(not(target_arch = "wasm32"))]
type TickFn = unsafe extern "C" fn(*mut c_void, *const HostApi, f32);
#[cfg(not(target_arch = "wasm32"))]
type FrameFn = unsafe extern "C" fn(*mut c_void, *const HostApi, f32);
#[cfg(not(target_arch = "wasm32"))]
type StopFn = unsafe extern "C" fn(*mut c_void, *const HostApi);
#[cfg(not(target_arch = "wasm32"))]
type EventFn = unsafe extern "C" fn(*mut c_void, *const HostApi, u32, f64, f64, f64, f64);
#[cfg(not(target_arch = "wasm32"))]
type AbiFn = unsafe extern "C" fn() -> u32;

/// One actor's script, open and ready to call. The library is kept alive
/// alongside the pointers into it, and closing it is what dropping this does.
///
/// In a browser the script is a wasm module of its own instead, which the
/// page compiled and the player instantiates (see [`browser`]).
pub struct LoadedScript {
    #[cfg(target_arch = "wasm32")]
    instance: std::rc::Rc<browser::Instance>,
    /// Dropped last, after the pointers that live inside it.
    #[cfg(not(target_arch = "wasm32"))]
    library: libloading::Library,
    #[cfg(not(target_arch = "wasm32"))]
    start: StartFn,
    #[cfg(not(target_arch = "wasm32"))]
    tick: TickFn,
    #[cfg(not(target_arch = "wasm32"))]
    frame: Option<FrameFn>,
    #[cfg(not(target_arch = "wasm32"))]
    ui: Option<FrameFn>,
    #[cfg(not(target_arch = "wasm32"))]
    stop: Option<StopFn>,
    #[cfg(not(target_arch = "wasm32"))]
    destroy: Option<StopFn>,
    #[cfg(not(target_arch = "wasm32"))]
    event: EventFn,
}

/// Where `relative`'s library opens from. Desktop joins the project dir;
/// Android resolves the file name beside this library in the app's lib dir.
#[cfg(target_os = "android")]
fn library_path_for(project_dir: &Path, relative: &str) -> std::path::PathBuf {
    let path = blockloom_core::script::library_path(project_dir, relative);
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("libscript.so");
    crate::android::native_lib_path(name)
}

#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn library_path_for(project_dir: &Path, relative: &str) -> std::path::PathBuf {
    blockloom_core::script::library_path(project_dir, relative)
}

#[cfg(not(target_arch = "wasm32"))]
impl LoadedScript {
    /// Whether the editor has built this script yet. Before the first Play it
    /// hasn't, which is ordinary rather than a problem worth reporting. On
    /// Android the build fails when a script lib is missing, so by the time
    /// the APK exists every script rides beside the runtime: a missing one
    /// is a load error, never a silent skip.
    #[cfg(not(target_os = "android"))]
    pub fn is_built(project_dir: &Path, relative: &str) -> bool {
        blockloom_core::script::library_path(project_dir, relative).is_file()
    }

    #[cfg(target_os = "android")]
    pub fn is_built(_project_dir: &Path, _relative: &str) -> bool {
        true
    }

    /// Opens the library the editor built for `relative`, or says why it
    /// couldn't be used. On Android that library is a `lib/<abi>/` entry
    /// unpacked beside this one, found by file name.
    pub fn load(project_dir: &Path, relative: &str) -> Result<LoadedScript, String> {
        install_host();
        let path = library_path_for(project_dir, relative);
        #[cfg(not(target_os = "android"))]
        if !path.is_file() {
            return Err(format!("{relative} hasn't been built"));
        }
        // Safety: the file is one this build's editor produced with rustc,
        // and the ABI check below is what stands between us and an older one.
        let library = unsafe { libloading::Library::new(&path) }
            .map_err(|e| format!("{}: {e}", path.display()))?;
        unsafe {
            let abi = library
                .get::<AbiFn>(abi::SYM_ABI)
                .map_err(|_| format!("{relative} isn't a Blockloom script"))?;
            let version = abi();
            if version != abi::ABI_VERSION {
                return Err(format!(
                    "{relative} was built against script ABI {version}, this runtime speaks {}. \
                     Delete .blockloom/build and press Play again.",
                    abi::ABI_VERSION
                ));
            }
            let start = *library
                .get::<StartFn>(abi::SYM_START)
                .map_err(|_| missing_export(relative))?;
            let tick = *library
                .get::<TickFn>(abi::SYM_TICK)
                .map_err(|_| missing_export(relative))?;
            let event = *library
                .get::<EventFn>(abi::SYM_EVENT)
                .map_err(|_| missing_export(relative))?;
            // Phase 2 entry points are optional: a script built before them
            // simply has no symbol, and behaves as if it left them out.
            let frame = library.get::<FrameFn>(abi::SYM_FRAME).ok().map(|f| *f);
            let ui = library.get::<FrameFn>(abi::SYM_UI).ok().map(|f| *f);
            let stop = library.get::<StopFn>(abi::SYM_STOP).ok().map(|f| *f);
            let destroy = library.get::<StopFn>(abi::SYM_DESTROY).ok().map(|f| *f);
            Ok(LoadedScript {
                library,
                start,
                tick,
                frame,
                ui,
                stop,
                destroy,
                event,
            })
        }
    }

    pub fn start(&self, actor: &str, asked: &mut Asked) {
        self.call(actor, asked, |entry, ctx| unsafe {
            (self.start)(ctx, entry);
        });
    }

    pub fn tick(&self, actor: &str, asked: &mut Asked, dt: f32) {
        self.call(actor, asked, |entry, ctx| unsafe {
            (self.tick)(ctx, entry, dt);
        });
    }

    /// Once per rendered frame while unpaused. A script without a `frame`
    /// entry point does nothing here.
    pub fn frame(&self, actor: &str, asked: &mut Asked, dt: f32) {
        let Some(frame) = self.frame else {
            return;
        };
        self.call(actor, asked, |entry, ctx| unsafe {
            frame(ctx, entry, dt);
        });
    }

    /// Once per rendered frame even while paused. A script without a `ui`
    /// entry point does nothing here.
    pub fn ui(&self, actor: &str, asked: &mut Asked, dt: f32) {
        let Some(ui) = self.ui else {
            return;
        };
        self.call(actor, asked, |entry, ctx| unsafe {
            ui(ctx, entry, dt);
        });
    }

    /// Once when the run ends. A script without a `stop` entry point does
    /// nothing here.
    pub fn stop(&self, actor: &str, asked: &mut Asked) {
        let Some(stop) = self.stop else {
            return;
        };
        self.call(actor, asked, |entry, ctx| unsafe {
            stop(ctx, entry);
        });
    }

    /// Once when this actor is deleted mid-run. A script without a `destroy`
    /// entry point does nothing here.
    pub fn destroy(&self, actor: &str, asked: &mut Asked) {
        let Some(destroy) = self.destroy else {
            return;
        };
        self.call(actor, asked, |entry, ctx| unsafe {
            destroy(ctx, entry);
        });
    }

    pub fn event(&self, actor: &str, asked: &mut Asked, event: &ScriptEvent) {
        let [n0, n1, n2, n3] = event.numbers;
        with_event_words(event, || {
            self.call(actor, asked, |entry, ctx| unsafe {
                (self.event)(ctx, entry, event.kind, n0, n1, n2, n3);
            })
        });
    }

    /// Builds the context the script calls back through, runs `f`, and leaves
    /// whatever it asked for in `asked`.
    fn call(&self, actor: &str, asked: &mut Asked, f: impl FnOnce(*const HostApi, *mut c_void)) {
        blockloom_script_host::call_native(actor, asked, f);
        // Keeps the library - and so the code that just ran - alive across
        // the call, which is the whole reason it is held here.
        let _ = &self.library;
    }
}

/// A browser has no `dlopen`: the page hands the player each script's
/// compiled wasm module, keyed by its path, and loading one instantiates it.
#[cfg(target_arch = "wasm32")]
impl LoadedScript {
    pub fn is_built(_project_dir: &Path, relative: &str) -> bool {
        crate::web::script_module(relative).is_some()
            || blockloom_core::vfs::mounted(&blockloom_core::script::web_component::script(
                Path::new(""),
                relative,
            ))
            .is_some()
    }

    pub fn load(_project_dir: &Path, relative: &str) -> Result<LoadedScript, String> {
        install_host();
        Ok(LoadedScript {
            instance: browser::open(relative)?,
        })
    }

    pub fn start(&self, actor: &str, asked: &mut Asked) {
        self.instance.call(actor, asked, browser::Entry::Start);
    }

    pub fn tick(&self, actor: &str, asked: &mut Asked, dt: f32) {
        self.instance.call(actor, asked, browser::Entry::Tick(dt));
    }

    pub fn frame(&self, actor: &str, asked: &mut Asked, dt: f32) {
        self.instance.call(actor, asked, browser::Entry::Frame(dt));
    }

    pub fn ui(&self, actor: &str, asked: &mut Asked, dt: f32) {
        self.instance.call(actor, asked, browser::Entry::Ui(dt));
    }

    pub fn stop(&self, actor: &str, asked: &mut Asked) {
        self.instance.call(actor, asked, browser::Entry::Stop);
    }

    pub fn destroy(&self, actor: &str, asked: &mut Asked) {
        self.instance.call(actor, asked, browser::Entry::Destroy);
    }

    pub fn event(&self, actor: &str, asked: &mut Asked, event: &ScriptEvent) {
        with_event_words(event, || {
            self.instance
                .call(actor, asked, browser::Entry::Event(event))
        });
    }

    /// Trapped: the browser won't call back into it.
    pub fn is_stopped(&self) -> bool {
        self.instance.is_stopped()
    }
}

/// The browser's host for a guest language's component: a function body
/// taking `(host, codes)` and returning `run(instantiate, getCoreModule)`.
#[cfg(any(
    target_arch = "wasm32",
    all(test, feature = "components", not(target_os = "android"))
))]
pub(crate) const WEB_COMPONENT_HOST: &str = include_str!("script_web_component.js");

/// The ABI numbers [`WEB_COMPONENT_HOST`] maps the WIT interfaces onto, the
/// same ones the desktop component host uses, as a JSON object.
#[cfg(any(
    target_arch = "wasm32",
    all(test, feature = "components", not(target_os = "android"))
))]
pub(crate) fn web_component_codes() -> String {
    let codes = [
        ("READ_DATA", abi::READ_DATA),
        ("TEXT_DATA", abi::TEXT_DATA),
        ("ACT_SET_DATA", abi::ACT_SET_DATA),
        ("ACT_SET_DATA_TEXT", abi::ACT_SET_DATA_TEXT),
        ("ACT_CLEAR_DATA", abi::ACT_CLEAR_DATA),
        ("READ_VARIABLE", abi::READ_VARIABLE),
        ("TEXT_VARIABLE", abi::TEXT_VARIABLE),
        ("ACT_SET_VARIABLE", abi::ACT_SET_VARIABLE),
        ("ACT_SET_VARIABLE_TEXT", abi::ACT_SET_VARIABLE_TEXT),
        ("READ_LIST_LENGTH", abi::READ_LIST_LENGTH),
        ("READ_LIST_ITEM", abi::READ_LIST_ITEM),
        ("TEXT_LIST_ITEM", abi::TEXT_LIST_ITEM),
        ("ACT_LIST_ADD", abi::ACT_LIST_ADD),
        ("ACT_LIST_ADD_TEXT", abi::ACT_LIST_ADD_TEXT),
        ("ACT_LIST_INSERT", abi::ACT_LIST_INSERT),
        ("ACT_LIST_INSERT_TEXT", abi::ACT_LIST_INSERT_TEXT),
        ("ACT_LIST_REPLACE", abi::ACT_LIST_REPLACE),
        ("ACT_LIST_REPLACE_TEXT", abi::ACT_LIST_REPLACE_TEXT),
        ("ACT_LIST_DELETE", abi::ACT_LIST_DELETE),
        ("ACT_LIST_CLEAR", abi::ACT_LIST_CLEAR),
        ("ACT_PHYSICS_QUERY", abi::ACT_PHYSICS_QUERY),
        ("READ_QUERY", abi::READ_QUERY),
        ("TEXT_QUERY", abi::TEXT_QUERY),
        ("ACT_CONTROLLER", abi::ACT_CONTROLLER),
        ("READ_CONTROLLER", abi::READ_CONTROLLER),
        ("TEXT_CONTROLLER", abi::TEXT_CONTROLLER),
        ("ACT_ADD_FORCE", abi::ACT_ADD_FORCE),
        ("ACT_ADD_FORCE_OTHER", abi::ACT_ADD_FORCE_OTHER),
        ("READ_PLUGIN", abi::READ_PLUGIN),
        ("TEXT_PLUGIN", abi::TEXT_PLUGIN),
        ("ACT_PLUGIN_CALL", abi::ACT_PLUGIN_CALL),
    ];
    let mut json: serde_json::Map<String, serde_json::Value> = codes
        .iter()
        .map(|(name, code)| (name.to_string(), (*code).into()))
        .collect();
    json.insert("PLUGIN_SEP".into(), abi::PLUGIN_SEP.to_string().into());
    serde_json::Value::Object(json).to_string()
}

#[cfg(all(
    feature = "components",
    not(any(target_os = "android", target_arch = "wasm32"))
))]
pub use blockloom_script_host::act_for_asked;
#[cfg(not(target_arch = "wasm32"))]
use blockloom_script_host::missing_export;
#[cfg(any(
    target_arch = "wasm32",
    all(feature = "components", not(target_os = "android"))
))]
pub use blockloom_script_host::pose_bytes_for;
pub use blockloom_script_host::{
    Asked, ScriptEvent, clear_script_data, forget_script_data, with_event_words, with_script_stores,
};
#[cfg(target_arch = "wasm32")]
use blockloom_script_host::{Ctx, act_for, missing_export};
#[cfg(any(
    target_arch = "wasm32",
    all(feature = "components", not(target_os = "android")),
    test
))]
pub use blockloom_script_host::{number_for, text_for};

/// Tells the shared host where its run-log messages go: this player's
/// bridge. Safe to call any number of times.
pub(crate) fn install_host() {
    blockloom_script_host::set_messenger(crate::bridge::send);
}

/// Scripts in a browser. Each one is its own wasm module with its own memory,
/// so a string it passes is an offset into that memory, not a pointer the
/// player can follow: the imports here copy arguments out of it and answers
/// back in, around the same host calls a native script reaches through
/// [`HostApi`]. One instance per file, shared by every actor running it, the
/// way one library is natively.
#[cfg(target_arch = "wasm32")]
mod browser {
    use super::*;
    use blockloom_core::sense;
    use blockloom_core::vm::Effect;
    use blockloom_plugin_api::wasm::FUEL_PER_MS;
    use blockloom_script_host::sandbox::{BOOT_CALL_FACTOR, CALL_BUDGET_MS, TICK_BUDGET_MS};
    use js_sys::{Function, Object, Reflect, Uint8Array, WebAssembly};
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::rc::{Rc, Weak};
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::*;

    type Import = Closure<dyn FnMut(u32, u32, u32) -> u32>;

    pub struct Instance {
        relative: String,
        start: Function,
        tick: Function,
        frame: Option<Function>,
        ui: Option<Function>,
        stop: Option<Function>,
        destroy: Option<Function>,
        event: Function,
        /// The work budget the build gave each module that holds code (one
        /// for a script, one per runtime part for a component): filled
        /// before each call and below zero once a module stopped itself for
        /// running out, since nothing outside can stop the browser's own
        /// wasm.
        fuel: Vec<WebAssembly::Global>,
        /// A guest language's component, turned into core modules and JS
        /// when the game was built: its entry points take WIT values, and
        /// its host finds the call in progress through [`CURRENT`].
        component: bool,
        /// No call has run yet. A component's managed runtime (Mono, the
        /// JVM-style ones) finishes booting on its first call, so that call
        /// gets the same larger budget the desktop gives it.
        first_call: Cell<bool>,
        /// Set once the script traps: a wasm trap leaves its stack and heap
        /// wherever they were, so calling back in isn't safe.
        stopped: Cell<bool>,
        /// The last line it logged, which is where its panic hook put the
        /// panic's message before the trap.
        last_log: Rc<RefCell<String>>,
        /// The imports, alive for as long as the instance can call them.
        _imports: Vec<Box<dyn std::any::Any>>,
    }

    thread_local! {
        static OPEN: RefCell<HashMap<String, Weak<Instance>>> = RefCell::default();
        /// The call in progress into a component, as a `*mut Ctx`, or 0.
        static CURRENT: Cell<usize> = const { Cell::new(0) };
    }

    /// The instance for `relative`, made on first use. Once every actor
    /// running it has gone, the next run gets a fresh one, as a library
    /// closed and reopened natively does.
    pub fn open(relative: &str) -> Result<Rc<Instance>, String> {
        if let Some(open) = OPEN.with_borrow(|open| open.get(relative).and_then(Weak::upgrade)) {
            return Ok(open);
        }
        let instance = Rc::new(instantiate(relative)?);
        OPEN.with_borrow_mut(|open| {
            open.insert(relative.to_string(), Rc::downgrade(&instance));
        });
        Ok(instance)
    }

    fn js_error(error: JsValue) -> String {
        error
            .dyn_ref::<js_sys::Error>()
            .map(|error| String::from(error.message()))
            .or_else(|| error.as_string())
            .unwrap_or_else(|| format!("{error:?}"))
    }

    fn instantiate(relative: &str) -> Result<Instance, String> {
        if let Some(module) = crate::web::script_module(relative) {
            return instantiate_core(relative, module);
        }
        let script = blockloom_core::script::web_component::script(Path::new(""), relative);
        match blockloom_core::vfs::mounted(&script) {
            Some(js) => instantiate_component(relative, &js),
            None => Err(format!("{relative} wasn't built for the web")),
        }
    }

    fn instantiate_core(relative: &str, module: WebAssembly::Module) -> Result<Instance, String> {
        let memory: Rc<RefCell<Option<WebAssembly::Memory>>> = Rc::default();
        let last_log: Rc<RefCell<String>> = Rc::default();

        let imports = [
            import(&memory, |memory, ctx, what, call| {
                let a = text(memory, call.a_ptr, call.a_len);
                let b = text(memory, call.b_ptr, call.b_len);
                match number_for(ctx.actor, what, &a, &b, call.arg) {
                    Some(value) => {
                        write(memory, call.out, &value.to_le_bytes());
                        abi::OK
                    }
                    None => abi::MISSING,
                }
            }),
            import(&memory, |memory, ctx, what, call| {
                let a = text(memory, call.a_ptr, call.a_len);
                let b = text(memory, call.b_ptr, call.b_len);
                if what == abi::BYTES_POSE {
                    let Some(answer) = pose_bytes_for(ctx.actor, &a) else {
                        return abi::MISSING;
                    };
                    write(memory, call.out_len, &(answer.len() as u32).to_le_bytes());
                    if answer.len() > call.out_cap as usize {
                        return abi::TOO_LONG;
                    }
                    write(memory, call.out, &answer);
                    return abi::OK;
                }
                let Some(answer) = text_for(ctx.actor, what, &a, &b) else {
                    return abi::MISSING;
                };
                write(memory, call.out_len, &(answer.len() as u32).to_le_bytes());
                if answer.len() > call.out_cap as usize {
                    return abi::TOO_LONG;
                }
                write(memory, call.out, answer.as_bytes());
                abi::OK
            }),
            {
                let last_log = last_log.clone();
                import(&memory, move |memory, ctx, what, call| {
                    let a = text(memory, call.a_ptr, call.a_len);
                    let b = text(memory, call.b_ptr, call.b_len);
                    let c = text(memory, call.c_ptr, call.c_len);
                    let raw = bytes(memory, call.numbers, call.count.saturating_mul(8));
                    let numbers: Vec<f64> = raw
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .map(|chunk| f64::from_le_bytes(*chunk))
                        .collect();
                    if what == abi::ACT_LOG {
                        last_log.replace(a.clone());
                    }
                    act_for(ctx, what, &a, &b, &c, &numbers);
                    abi::OK
                })
            },
        ];

        let calls = Object::new();
        for (name, import) in [abi::WASM_READ_NUMBER, abi::WASM_READ_TEXT, abi::WASM_ACT]
            .iter()
            .zip(&imports)
        {
            Reflect::set(&calls, &JsValue::from_str(name), import.as_ref()).map_err(js_error)?;
        }
        let wanted = Object::new();
        Reflect::set(&wanted, &JsValue::from_str(abi::WASM_MODULE), &calls).map_err(js_error)?;
        let instance = WebAssembly::Instance::new(&module, &wanted)
            .map_err(|error| format!("{relative} couldn't start: {}", js_error(error)))?;
        let exports = instance.exports();
        let export = |name: &[u8]| -> Result<Function, String> {
            let name = String::from_utf8_lossy(name);
            Reflect::get(&exports, &JsValue::from_str(&name))
                .ok()
                .and_then(|value| value.dyn_into::<Function>().ok())
                .ok_or_else(|| missing_export(relative))
        };
        let version = export(abi::SYM_ABI)
            .map_err(|_| format!("{relative} isn't a Blockloom script"))?
            .call0(&JsValue::NULL)
            .map_err(js_error)?
            .as_f64()
            .unwrap_or(0.0) as u32;
        if version != abi::ABI_VERSION {
            return Err(format!(
                "{relative} was built against script ABI {version}, this player speaks {}. \
                 Build the game again.",
                abi::ABI_VERSION
            ));
        }
        let start = export(abi::SYM_START)?;
        let tick = export(abi::SYM_TICK)?;
        let event = export(abi::SYM_EVENT)?;
        let optional = |name: &[u8]| -> Option<Function> {
            let name = String::from_utf8_lossy(name);
            Reflect::get(&exports, &JsValue::from_str(&name))
                .ok()
                .and_then(|value| value.dyn_into::<Function>().ok())
        };
        let frame = optional(abi::SYM_FRAME);
        let ui = optional(abi::SYM_UI);
        let stop = optional(abi::SYM_STOP);
        let destroy = optional(abi::SYM_DESTROY);
        let own_memory = Reflect::get(&exports, &JsValue::from_str("memory"))
            .ok()
            .and_then(|value| value.dyn_into::<WebAssembly::Memory>().ok())
            .ok_or_else(|| format!("{relative} exports no memory"))?;
        memory.replace(Some(own_memory));
        let fuel = Reflect::get(&exports, &JsValue::from_str(abi::WASM_FUEL))
            .ok()
            .and_then(|value| value.dyn_into::<WebAssembly::Global>().ok())
            .ok_or_else(|| {
                format!("{relative} was built without a work budget. Build the game again.")
            })?;
        Ok(Instance {
            relative: relative.to_string(),
            start,
            tick,
            frame,
            ui,
            stop,
            destroy,
            event,
            fuel: vec![fuel],
            component: false,
            first_call: Cell::new(true),
            stopped: Cell::new(false),
            last_log,
            _imports: imports
                .into_iter()
                .map(|import| Box::new(import) as Box<dyn std::any::Any>)
                .collect(),
        })
    }

    /// Runs `f` on the call in progress into a component, if there is one.
    fn current<T>(f: impl FnOnce(&mut Ctx) -> T) -> Option<T> {
        let pointer = CURRENT.get();
        if pointer == 0 {
            return None;
        }
        // Safety: `call` sets `CURRENT` to its own `Ctx` for the duration
        // of one entry call, and a host function runs only inside one.
        Some(f(unsafe { &mut *(pointer as *mut Ctx) }))
    }

    /// Instantiates a component's browser files: `js` is the function body
    /// the build made of jco's output, and the host it gets is
    /// `script_web_component.js`, which answers every WIT import through
    /// the same reads and acts a core script's three imports reach.
    fn instantiate_component(relative: &str, js: &[u8]) -> Result<Instance, String> {
        let failed = |error: JsValue| format!("{relative} couldn't start: {}", js_error(error));
        let js =
            std::str::from_utf8(js).map_err(|_| format!("{relative}'s browser code isn't text"))?;
        let last_log: Rc<RefCell<String>> = Rc::default();
        let mut keep: Vec<Box<dyn std::any::Any>> = Vec::new();
        let host = Object::new();
        let set = |name: &str, value: &JsValue| {
            Reflect::set(&host, &JsValue::from_str(name), value).map_err(js_error)
        };

        let read_number = Closure::<dyn FnMut(u32, String, String, f64) -> JsValue>::new(
            |what, a: String, b: String, arg| {
                current(|ctx| number_for(ctx.actor, what, &a, &b, arg))
                    .flatten()
                    .map_or(JsValue::UNDEFINED, JsValue::from)
            },
        );
        set("readNumber", read_number.as_ref())?;
        keep.push(Box::new(read_number));

        let read_text = Closure::<dyn FnMut(u32, String, String) -> JsValue>::new(
            |what, a: String, b: String| {
                current(|ctx| text_for(ctx.actor, what, &a, &b))
                    .flatten()
                    .map_or(JsValue::UNDEFINED, |text| JsValue::from_str(&text))
            },
        );
        set("readText", read_text.as_ref())?;
        keep.push(Box::new(read_text));

        let logged = last_log.clone();
        let act = Closure::<dyn FnMut(u32, String, String, String, JsValue)>::new(
            move |what, a: String, b: String, c: String, numbers: JsValue| {
                let numbers = js_sys::Float64Array::new(&numbers).to_vec();
                if what == abi::ACT_LOG {
                    logged.replace(a.clone());
                }
                current(|ctx| act_for(ctx, what, &a, &b, &c, &numbers));
            },
        );
        set("act", act.as_ref())?;
        keep.push(Box::new(act));

        let pose = Closure::<dyn FnMut(String) -> JsValue>::new(|target: String| {
            current(|ctx| pose_bytes_for(ctx.actor, &target))
                .flatten()
                .map_or(JsValue::UNDEFINED, |bytes| {
                    Uint8Array::from(&bytes[..]).into()
                })
        });
        set("pose", pose.as_ref())?;
        keep.push(Box::new(pose));

        // What the guest's runtime prints goes to the console, as a native
        // run's would go to the terminal.
        let name = relative.to_string();
        let log = Closure::<dyn FnMut(u32, String)>::new(move |stream, line: String| {
            let line = JsValue::from_str(&format!("{name}: {line}"));
            if stream == 2 {
                web_sys::console::warn_1(&line);
            } else {
                web_sys::console::log_1(&line);
            }
        });
        set("log", log.as_ref())?;
        keep.push(Box::new(log));

        let dir = blockloom_core::script::web_component::dir(Path::new(""), relative);
        let core_module =
            Closure::<dyn FnMut(String) -> Result<JsValue, JsValue>>::new(move |file: String| {
                crate::web::compiled(&dir.join(&file))
                    .map(JsValue::from)
                    .ok_or_else(|| JsValue::from_str(&format!("{file} wasn't built for the web")))
            });

        let codes = js_sys::JSON::parse(&web_component_codes()).map_err(js_error)?;
        let run = Function::new_with_args("host, codes", WEB_COMPONENT_HOST)
            .call2(&JsValue::NULL, &host, &codes)
            .map_err(failed)?
            .dyn_into::<Function>()
            .map_err(|_| format!("{relative} couldn't start: no host"))?;
        let instantiate = Function::new_no_args(js)
            .call0(&JsValue::NULL)
            .map_err(failed)?;
        let made = run
            .call2(&JsValue::NULL, &instantiate, core_module.as_ref())
            .map_err(failed)?;
        keep.push(Box::new(core_module));
        let entry = Reflect::get(&made, &JsValue::from_str("entry")).map_err(failed)?;
        let instances: js_sys::Array = Reflect::get(&made, &JsValue::from_str("instances"))
            .map_err(failed)?
            .dyn_into()
            .map_err(|_| format!("{relative} couldn't start: no instances"))?;
        let fuel: Vec<WebAssembly::Global> = instances
            .iter()
            .filter_map(|instance| {
                let exports = Reflect::get(&instance, &JsValue::from_str("exports")).ok()?;
                Reflect::get(&exports, &JsValue::from_str(abi::WASM_FUEL))
                    .ok()?
                    .dyn_into::<WebAssembly::Global>()
                    .ok()
            })
            .collect();
        if fuel.is_empty() {
            return Err(format!(
                "{relative} was built without a work budget. Build the game again."
            ));
        }
        let export = |name: &str| -> Result<Function, String> {
            Reflect::get(&entry, &JsValue::from_str(name))
                .ok()
                .and_then(|value| value.dyn_into::<Function>().ok())
                .ok_or_else(|| missing_export(relative))
        };
        Ok(Instance {
            relative: relative.to_string(),
            start: export("start")?,
            tick: export("tick")?,
            frame: Some(export("frame")?),
            ui: Some(export("ui")?),
            stop: Some(export("stop")?),
            destroy: Some(export("destroy")?),
            event: export("onEvent")?,
            fuel,
            component: true,
            first_call: Cell::new(true),
            stopped: Cell::new(false),
            last_log,
            _imports: keep,
        })
    }

    /// One import: `(ctx, what, call)`, where `ctx` is the player's own
    /// pointer handed through untouched and `call` a [`abi::WasmCall`] in
    /// the script's memory.
    fn import(
        memory: &Rc<RefCell<Option<WebAssembly::Memory>>>,
        answer: impl Fn(&WebAssembly::Memory, &mut Ctx, u32, abi::WasmCall) -> u32 + 'static,
    ) -> Import {
        let memory = memory.clone();
        Closure::new(move |ctx: u32, what: u32, call: u32| -> u32 {
            let memory = memory.borrow();
            let Some(memory) = memory.as_ref() else {
                return abi::MISSING;
            };
            let record = bytes(memory, call, std::mem::size_of::<abi::WasmCall>() as u32);
            if record.len() < std::mem::size_of::<abi::WasmCall>() {
                return abi::MISSING;
            }
            // Safety: every field is a plain number, so any bytes are one.
            let call = unsafe { std::ptr::read_unaligned(record.as_ptr().cast::<abi::WasmCall>()) };
            // Safety: `ctx` is the pointer `call` below handed the script
            // for the duration of this one call, coming back unchanged.
            let ctx = unsafe { &mut *(ctx as usize as *mut Ctx) };
            answer(memory, ctx, what, call)
        })
    }

    fn bytes(memory: &WebAssembly::Memory, at: u32, len: u32) -> Vec<u8> {
        if len == 0 {
            return Vec::new();
        }
        let view = Uint8Array::new(&memory.buffer());
        let end = at.saturating_add(len).min(view.length());
        view.subarray(at.min(end), end).to_vec()
    }

    fn text(memory: &WebAssembly::Memory, at: u32, len: u32) -> String {
        String::from_utf8(bytes(memory, at, len)).unwrap_or_default()
    }

    fn write(memory: &WebAssembly::Memory, at: u32, data: &[u8]) {
        let view = Uint8Array::new(&memory.buffer());
        let end = at as u64 + data.len() as u64;
        if at == 0 || end > view.length() as u64 {
            return;
        }
        view.subarray(at, end as u32).copy_from(data);
    }

    /// Which entry point a call runs.
    pub enum Entry<'a> {
        Start,
        Tick(f32),
        Frame(f32),
        Ui(f32),
        Stop,
        Destroy,
        Event(&'a super::ScriptEvent),
    }

    impl Entry<'_> {
        /// The work this call may do, the same budget the desktop sandbox
        /// gives: hot entry points get a frame's share, rare ones more.
        fn budget_ms(&self) -> u32 {
            match self {
                Entry::Tick(_) | Entry::Frame(_) | Entry::Ui(_) => TICK_BUDGET_MS,
                _ => CALL_BUDGET_MS,
            }
        }
    }

    impl Instance {
        /// Runs `start`, `tick` or `event`, inside the actor's sensing
        /// scope as natively. A trap stops the script for the rest of the
        /// game, with the panic's own message where it left one.
        pub fn is_stopped(&self) -> bool {
            self.stopped.get()
        }

        pub fn call(&self, actor: &str, asked: &mut Asked, entry: Entry) {
            if self.stopped.get() {
                return;
            }
            let mut ctx = Ctx { actor, asked };
            let boot = if self.first_call.replace(false) && self.component {
                BOOT_CALL_FACTOR
            } else {
                1
            };
            let budget_ms = entry.budget_ms().saturating_mul(boot);
            let fuel = i64::from(budget_ms).saturating_mul(FUEL_PER_MS as i64);
            for global in &self.fuel {
                global.set_value(&js_sys::BigInt::from(fuel).into());
            }
            let pointer = (&raw mut ctx) as usize;
            // A core script gets the player's pointer and a null `HostApi`,
            // and uses its imports instead; a component's host finds the
            // call through `CURRENT`.
            let lead = if self.component {
                Vec::new()
            } else {
                vec![JsValue::from(pointer as u32), JsValue::from(0u32)]
            };
            let run = |function: &Function, rest: &[JsValue]| {
                let args: js_sys::Array = lead.iter().chain(rest).collect();
                function.apply(&JsValue::NULL, &args)
            };
            let maybe = |function: &Option<Function>, rest: &[JsValue]| match function {
                Some(function) => run(function, rest),
                None => Ok(JsValue::UNDEFINED),
            };
            let previous = CURRENT.replace(if self.component { pointer } else { 0 });
            let result = sense::with_actor(actor, || match entry {
                Entry::Start => run(&self.start, &[]),
                Entry::Tick(dt) => run(&self.tick, &[JsValue::from(dt)]),
                Entry::Frame(dt) => maybe(&self.frame, &[JsValue::from(dt)]),
                Entry::Ui(dt) => maybe(&self.ui, &[JsValue::from(dt)]),
                Entry::Stop => maybe(&self.stop, &[]),
                Entry::Destroy => maybe(&self.destroy, &[]),
                Entry::Event(event) => {
                    let mut rest = vec![JsValue::from(event.kind)];
                    rest.extend(event.numbers.iter().map(|&n| JsValue::from(n)));
                    run(&self.event, &rest)
                }
            });
            CURRENT.set(previous);
            if let Err(error) = result {
                self.stopped.set(true);
                let logged = self.last_log.borrow();
                let ran_out = self.fuel.iter().any(|global| {
                    i64::try_from(global.value().unchecked_into::<js_sys::BigInt>())
                        .is_ok_and(|left| left < 0)
                });
                let why = if ran_out {
                    format!(
                        "used more than its {budget_ms} ms of work for one call and was stopped"
                    )
                } else if logged.starts_with("the script panicked") {
                    logged.clone()
                } else {
                    format!("the script trapped: {}", js_error(error))
                };
                ctx.asked.effects.push(Effect::Error {
                    actor: actor.to_string(),
                    message: format!("{}: {why}. It won't run again this game.", self.relative),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::physics::{ContactKind, ContactPhase};
    use blockloom_core::scene::Axis;
    use blockloom_core::sense;
    use blockloom_core::sense::{ActorSense, Sensors};
    use blockloom_core::value::Evaluated;
    use blockloom_core::vm::{Dicts, Effect, Lists, Variables};
    use std::collections::{HashMap, HashSet};

    /// A project folder of its own, removed when the test ends.
    struct TempProject(std::path::PathBuf);

    impl TempProject {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("blockloom-script-{name}"));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(path.join("assets/scripts")).expect("a temp project");
            Self(path)
        }

        /// Writes a script and builds it, or `None` when this machine has no
        /// toolchain - which is a reason to skip, not to fail.
        fn build(&self, source: &str) -> Option<LoadedScript> {
            if blockloom_core::script::toolchain_version().is_err() {
                return None;
            }
            let relative = "assets/scripts/test.rs";
            std::fs::write(self.0.join(relative), source).expect("the script");
            let built = blockloom_core::script::compile(&self.0, relative)
                .unwrap_or_else(|e| panic!("the test script didn't compile:\n{e}"));
            assert!(built.is_file());
            Some(LoadedScript::load(&self.0, relative).expect("a loadable script"))
        }
    }

    impl Drop for TempProject {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Publishes one actor the script can read, as the runtime would.
    fn publish_one(actor: &str) {
        let mut sensors = Sensors::default();
        sensors.actors.insert(
            actor.to_string(),
            ActorSense {
                name: "Player".to_string(),
                position: [3.0, 7.0, 0.0],
                attached: HashSet::from(["Place", "Body"].map(String::from)).into(),
                components: HashMap::from([(
                    "Stats".to_string(),
                    HashMap::from([("hp".to_string(), Evaluated::Number(5.0))]),
                )]),
                ..Default::default()
            },
        );
        sense::publish(sensors);
    }

    #[test]
    fn a_script_hears_events_through_its_event_entry_point() {
        use blockloom_core::vfx::{ParticleEvent, ParticleSense};
        use blockloom_core::vm::Event;
        let project = TempProject::new("events");
        // Only `event`: the other two entry points are filled in empty.
        let Some(script) = project.build(
            r#"
use blockloom::*;

fn event(me: &Actor, event: &Event) {
    match event {
        Event::Message(message) => me.say(&format!("heard {message}")),
        Event::Particles { kind: ParticleKind::Collide, count, at } => {
            me.say(&format!("{count} hit at {} {}", at.0, at.1))
        }
        Event::Collision { with, id } => me.say(&format!("touched {with} ({id})")),
        Event::EnteredRoom(room) => me.say(&format!("entered {room}")),
        _ => {}
    }
}

blockloom::export!(event = event);
"#,
        ) else {
            return;
        };

        let mut sensors = Sensors::default();
        let particles = ParticleSense {
            collided: 3,
            collide_at: Some([1.5, 2.0, 0.0]),
            ..Default::default()
        };
        sensors.actors.insert(
            "a1".to_string(),
            ActorSense {
                name: "Hose".to_string(),
                particles,
                ..Default::default()
            },
        );
        sense::publish(sensors);

        let names = |id: &str| {
            if id == "b2" {
                "Wall".to_string()
            } else {
                String::new()
            }
        };
        let mut asked = Asked::default();
        script.start("a1", &mut asked);
        script.tick("a1", &mut asked, 0.1);
        for event in [
            Event::Message("go".to_string()),
            Event::Particles {
                actor: "a1".to_string(),
                event: ParticleEvent::Collide,
            },
            Event::Collision {
                actor: "a1".to_string(),
                with: "b2".to_string(),
                phase: ContactPhase::Enter,
                kind: ContactKind::Collision,
                impulse: 0.0,
                speed: 0.0,
            },
            Event::EnteredRoom {
                actor: "a1".to_string(),
                room: "Cave".to_string(),
            },
        ] {
            let (to, heard) = ScriptEvent::of(&event, names).expect("a script event");
            assert!(to.is_none_or(|to| to == "a1"));
            script.event("a1", &mut asked, &heard);
        }
        let said: Vec<_> = asked
            .effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Say { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            said,
            [
                "heard go",
                "3 hit at 1.5 2",
                "touched Wall (b2)",
                "entered Cave"
            ]
        );
    }

    #[test]
    fn a_script_calls_and_reads_plugin_blocks_and_hears_their_events() {
        use blockloom_core::vm::Event;
        blockloom_core::init();
        let project = TempProject::new("plugins");
        let Some(script) = project.build(
            r#"
use blockloom::*;

fn start(me: &Actor) {
    let hp = me.plugin_number("com.example.health", "amount", &["Hero".into()]).unwrap_or(-1.0);
    me.plugin_call("com.example.health", "heal", &["Hero \"one\"".into(), hp.into(), true.into()]);
    let label = me.plugin_text("com.example.health", "label", &[2.5.into()]);
    me.say(&format!("{label:?}"));
}

fn event(me: &Actor, event: &Event) {
    if let Event::Plugin { plugin, event, args } = event {
        me.say(&format!("{plugin} {event} {args:?}"));
    }
}

blockloom::export!(start = start, event = event);
"#,
        ) else {
            return;
        };

        sense::set_plugin_reader(Some(Box::new(|plugin, block, args| {
            assert_eq!(plugin, "com.example.health");
            match block {
                "amount" => Ok(Evaluated::Number(25.0)),
                "label" => Ok(Evaluated::Text(format!("{args:?}"))),
                other => Err(format!("no {other}")),
            }
        })));
        let mut asked = Asked::default();
        script.start("a1", &mut asked);
        let event = Event::Plugin {
            plugin: "com.example.health".to_string(),
            event: "changed".to_string(),
            args: vec!["Hero".to_string(), "5".to_string()],
            actor: Some("a1".to_string()),
        };
        let (to, heard) = ScriptEvent::of(&event, |_| String::new()).expect("a script event");
        assert_eq!(to.as_deref(), Some("a1"));
        script.event("a1", &mut asked, &heard);
        sense::set_plugin_reader(None);

        assert_eq!(
            asked.effects,
            vec![
                Effect::PluginCall {
                    actor: "a1".to_string(),
                    plugin: "com.example.health".to_string(),
                    block: "heal".to_string(),
                    args: vec![
                        serde_json::json!("Hero \"one\""),
                        serde_json::json!(25),
                        serde_json::json!(true),
                    ],
                },
                Effect::Say {
                    actor: "a1".to_string(),
                    text: "Some(\"[Number(2.5)]\")".to_string(),
                },
                Effect::Say {
                    actor: "a1".to_string(),
                    text: "com.example.health changed [\"Hero\", \"5\"]".to_string(),
                },
            ]
        );
    }

    #[test]
    fn a_script_runs_and_reads_declared_verbs_like_blocks() {
        blockloom_core::init();
        let project = TempProject::new("verbs");
        let Some(script) = project.build(
            r#"
use blockloom::*;

fn start(me: &Actor) {
    let lit = me.property("Light.intensity", "Lamp");
    me.set_property("Light.intensity", "myself", 900.0);
    me.say(&format!("{lit:?} {:?}", me.screen_open("pause")));
    me.verb("set_property", &["Light.range".into()]);
}

blockloom::export!(start = start);
"#,
        ) else {
            return;
        };
        let mut light = blockloom_core::components::Components::default();
        light.insert(
            blockloom_core::registry::default_component(
                "Light",
                blockloom_core::scene::Mode::ThreeD,
            )
            .unwrap(),
        );
        let mut actors = sense::IdMap::default();
        actors.insert(
            "a1".to_string(),
            sense::ActorSense {
                name: "Lamp".to_string(),
                spec: Some(std::sync::Arc::new(sense::ActorSpec::new(light))),
                ..Default::default()
            },
        );
        sense::publish(sense::Sensors {
            actors,
            screens: vec![("assets/ui/pause.blockui".to_string(), true)],
            ..Default::default()
        });
        let mut asked = Asked::default();
        script.start("a1", &mut asked);
        let intensity = blockloom_core::verbs::read(
            "property",
            &[
                Evaluated::Text("Light.intensity".into()),
                Evaluated::Text("a1".into()),
            ],
        );
        assert_eq!(
            asked.effects,
            vec![
                blockloom_core::verbs::effect(
                    "a1",
                    "set_property",
                    &[
                        Evaluated::Text("Light.intensity".into()),
                        Evaluated::Text("myself".into()),
                        Evaluated::Number(900.0),
                    ],
                ),
                Effect::Say {
                    actor: "a1".to_string(),
                    text: format!(
                        "{:?} Some(true)",
                        intensity.ok().map(|value| value.as_text())
                    ),
                },
                blockloom_core::verbs::effect(
                    "a1",
                    "set_property",
                    &[Evaluated::Text("Light.range".into())],
                ),
            ]
        );
    }

    #[test]
    fn a_compiled_script_reads_the_snapshot_and_asks_for_effects() {
        let project = TempProject::new("effects");
        let Some(script) = project.build(
            r#"
use blockloom::*;

fn start(me: &Actor) {
    me.say(&format!("{} at {}", me.name(), me.x()));
    me.set_field("Stats", "hp", me.field_or("Stats", "hp", 0.0) - 1.0);
}

fn tick(me: &Actor, dt: f32) {
    me.change_position(Axis::Y, 10.0 * dt);
    if me.has("Body") {
        me.detach("Body");
    }
}

blockloom::export!(start = start, tick = tick);
"#,
        ) else {
            return;
        };

        publish_one("a1");
        let mut asked = Asked::default();
        script.start("a1", &mut asked);
        script.tick("a1", &mut asked, 0.5);

        assert_eq!(
            asked.effects,
            vec![
                // Reads answered from the published snapshot, not from a
                // document the script never sees.
                Effect::Say {
                    actor: "a1".to_string(),
                    text: "Player at 3".to_string(),
                },
                Effect::SetComponentField {
                    actor: "a1".to_string(),
                    component: "Stats".to_string(),
                    field: "hp".to_string(),
                    value: Evaluated::Number(4.0),
                },
                Effect::ChangePosition {
                    actor: "a1".to_string(),
                    axis: Axis::Y,
                    by: 5.0,
                },
                Effect::DetachComponent {
                    actor: "a1".to_string(),
                    component: "Body".to_string(),
                },
            ]
        );
    }

    #[test]
    fn a_compiled_script_keeps_per_actor_state_across_ticks() {
        let project = TempProject::new("data");
        let Some(script) = project.build(
            r#"
use blockloom::*;

fn tick(me: &Actor, dt: f32) {
    me.set_data("ticks", me.data("ticks") + 1.0);
    if !me.has_data("mode") {
        me.set_data_text("mode", "hot");
    }
    let _ = dt;
}

blockloom::export!(tick = tick);
"#,
        ) else {
            return;
        };

        clear_script_data();
        publish_one("a1");
        let mut asked = Asked::default();
        script.tick("a1", &mut asked, 0.5);
        script.tick("a1", &mut asked, 0.5);

        // Two ticks accumulated in the host map, with no effects queued.
        assert!(asked.effects.is_empty());
        assert_eq!(
            number_for("a1", abi::READ_DATA, "ticks", "", 0.0),
            Some(2.0)
        );
        assert_eq!(
            text_for("a1", abi::TEXT_DATA, "mode", ""),
            Some("hot".to_string())
        );
        clear_script_data();
    }

    #[test]
    fn a_compiled_script_shares_block_variables_and_lists_with_the_vm() {
        let project = TempProject::new("varlist");
        let Some(script) = project.build(
            r#"
use blockloom::*;

fn tick(me: &Actor, _dt: f32) {
    me.set_variable("score", me.variable("score") + 1.0);
    if me.variable_text("mode") == "0" {
        me.set_variable_text("mode", "hot");
    }
    me.list_add("bag", 1.0);
    me.list_add_text("bag", "two");
    me.say("shared");
}

blockloom::export!(tick = tick);
"#,
        ) else {
            return;
        };

        let variables = Variables::default();
        let lists = Lists::default();
        let mut list_project =
            blockloom_core::project::Project::starter("varlist", blockloom_core::scene::Mode::TwoD);
        list_project.create_global_list("bag").unwrap();
        lists.load(&list_project);
        publish_one("a1");
        let mut asked = Asked::default();
        with_script_stores(&variables, &lists, &Dicts::default(), || {
            script.tick("a1", &mut asked, 0.5);
            script.tick("a1", &mut asked, 0.5);
        });

        // Two ticks accumulated in the shared stores; the only effect is the say.
        assert_eq!(
            variables.read("a1", "score"),
            blockloom_core::value::Evaluated::Number(2.0)
        );
        assert_eq!(
            variables.read("a1", "mode"),
            blockloom_core::value::Evaluated::Text("hot".to_string())
        );
        with_script_stores(&variables, &lists, &Dicts::default(), || {
            assert_eq!(
                number_for("a1", abi::READ_LIST_LENGTH, "bag", "", 0.0),
                Some(4.0)
            );
            assert_eq!(
                text_for("a1", abi::TEXT_LIST_ITEM, "bag", "2"),
                Some("two".to_string())
            );
        });
        assert_eq!(asked.effects.len(), 2);
    }

    #[test]
    fn two_scripts_on_one_actor_run_in_component_order() {
        use blockloom_core::script::{compile, source_path};
        if blockloom_core::script::toolchain_version().is_err() {
            return;
        }
        let project = TempProject::new("twoscripts");
        let build_named = |relative: &str, source: &str| -> Option<LoadedScript> {
            std::fs::write(project.0.join(relative), source).expect("the script");
            let built = compile(&project.0, relative)
                .unwrap_or_else(|e| panic!("the test script didn't compile:\n{e}"));
            assert!(built.is_file());
            // `source_path` is covered by the write above.
            let _ = source_path(&project.0, relative);
            Some(LoadedScript::load(&project.0, relative).expect("a loadable script"))
        };
        let Some(first) = build_named(
            "assets/scripts/a.rs",
            r#"
use blockloom::*;
fn tick(me: &Actor, _dt: f32) {
    me.set_variable("score", me.variable("score") + 1.0);
    me.say("a");
}
blockloom::export!(tick = tick);
"#,
        ) else {
            return;
        };
        let Some(second) = build_named(
            "assets/scripts/b.rs",
            r#"
use blockloom::*;
fn tick(me: &Actor, _dt: f32) {
    me.set_variable("score", me.variable("score") + 10.0);
    me.say("b");
}
blockloom::export!(tick = tick);
"#,
        ) else {
            return;
        };

        let variables = Variables::default();
        let lists = Lists::default();
        publish_one("a1");
        let mut asked = Asked::default();
        with_script_stores(&variables, &lists, &Dicts::default(), || {
            // Component order: `a` then `b`, like `open_scripts` loads them.
            first.tick("a1", &mut asked, 0.5);
            second.tick("a1", &mut asked, 0.5);
        });
        // Both ran, sharing one counter: 0 + 1 + 10.
        assert_eq!(
            variables.read("a1", "score"),
            blockloom_core::value::Evaluated::Number(11.0)
        );
        let says: Vec<String> = asked
            .effects
            .iter()
            .filter_map(|effect| match effect {
                blockloom_core::vm::Effect::Say { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(says, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn per_actor_timers_fire_on_dt_without_statics() {
        let project = TempProject::new("timers");
        let Some(script) = project.build(
            r#"
use blockloom::*;

fn tick(me: &Actor, dt: f32) {
    if me.after("hello", 0.3, dt) {
        me.say("waited");
    }
    for _ in 0..me.every("beat", 0.2, dt) {
        me.change_variable("beats", 1.0);
    }
    me.cooldown_tick("jump", dt);
    if me.action_pressed("jump") && me.cooldown_ready("jump") {
        me.cooldown_trigger("jump", 1.0);
        me.say("jumped");
    }
}

blockloom::export!(tick = tick);
"#,
        ) else {
            return;
        };

        // Drive the script by hand over fixed 0.1 steps with its stores
        // visible, the way `step_scripts` would.
        let variables = Variables::default();
        let lists = Lists::default();
        publish_one("a1");
        // Fake an action press on the first step only.
        let mut asked = Asked::default();
        with_script_stores(&variables, &lists, &Dicts::default(), || {
            script.tick("a1", &mut asked, 0.1);
        });
        // Not yet: 0.1 of 0.3 waited, no full 0.2 beat.
        assert!(asked.effects.is_empty());
        let mut asked = Asked::default();
        with_script_stores(&variables, &lists, &Dicts::default(), || {
            script.tick("a1", &mut asked, 0.1);
        });
        // One 0.2 beat elapsed over two 0.1 steps.
        assert_eq!(
            variables.read("a1", "beats"),
            blockloom_core::value::Evaluated::Number(1.0)
        );
        // `after` fires once the accumulated `dt` covers the wait; f32
        // rounding may need one more step past the nominal count.
        let mut says: Vec<String> = Vec::new();
        for _ in 0..5 {
            let mut asked = Asked::default();
            with_script_stores(&variables, &lists, &Dicts::default(), || {
                script.tick("a1", &mut asked, 0.1);
            });
            says.extend(asked.effects.iter().filter_map(|effect| match effect {
                Effect::Say { text, .. } => Some(text.clone()),
                _ => None,
            }));
        }
        assert!(says.contains(&"waited".to_string()));
    }

    #[test]
    fn frame_ui_stop_and_destroy_run_where_tick_does() {
        let project = TempProject::new("lifecycle");
        let Some(script) = project.build(
            r#"
use blockloom::*;

fn tick(me: &Actor, _dt: f32) {
    me.say("tick");
}

fn frame(me: &Actor, _dt: f32) {
    me.say("frame");
}

fn ui(me: &Actor, _dt: f32) {
    me.say("ui");
}

fn stop(me: &Actor) {
    me.say("stop");
}

fn destroy(me: &Actor) {
    me.say("destroy");
}

blockloom::export!(tick = tick, frame = frame, ui = ui, stop = stop, destroy = destroy);
"#,
        ) else {
            return;
        };

        publish_one("a1");
        let mut asked = Asked::default();
        script.tick("a1", &mut asked, 0.1);
        script.frame("a1", &mut asked, 0.016);
        script.ui("a1", &mut asked, 0.016);
        script.stop("a1", &mut asked);
        script.destroy("a1", &mut asked);
        let says: Vec<String> = asked
            .effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Say { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(says, vec!["tick", "frame", "ui", "stop", "destroy"]);
    }

    #[test]
    fn scripts_without_the_new_entries_still_load_and_tick() {
        // Built before `frame`/`ui`/`stop`/`destroy` existed: the old
        // three-entry `export!` keeps working, and the missing entries are
        // no-ops rather than load errors.
        let project = TempProject::new("legacy");
        let Some(script) = project.build(
            r#"
use blockloom::*;

fn tick(me: &Actor, _dt: f32) {
    me.say("old tick");
}

blockloom::export!(tick = tick);
"#,
        ) else {
            return;
        };

        publish_one("a1");
        let mut asked = Asked::default();
        script.tick("a1", &mut asked, 0.1);
        script.frame("a1", &mut asked, 0.016);
        script.ui("a1", &mut asked, 0.016);
        script.stop("a1", &mut asked);
        script.destroy("a1", &mut asked);
        let says: Vec<String> = asked
            .effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Say { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(says, vec!["old tick"]);
    }

    #[test]
    fn typed_enums_compile_and_ask_like_their_string_spellings() {
        // The checked spellings ride the same verbs as the strings, so one
        // tick through each proves the whole typed surface builds and runs.
        let project = TempProject::new("typed");
        let Some(script) = project.build(
            r#"
use blockloom::*;

fn tick(me: &Actor, _dt: f32) {
    me.add_force_mode(ForceMode::Impulse, 1.0, 0.0, 0.0);
    me.add_torque_mode(ForceMode::Force, 0.0, 0.0, 1.0);
    me.set_wind_dial(WindDial::Speed, 3.0);
    me.set_water_dial(WaterDial::Chop, 0.5);
    me.set_clouds_dial(CloudDial::Coverage, 0.5);
    me.set_precipitation_kind(Precipitation::Snow, 0.5);
    me.set_color_rgb(Color::RED);
    me.tween_scale_eased(2.0, 1.0, Easing::EaseOut);
    me.tween_rotation_eased(Axis::Z, 90.0, 1.0, Easing::Linear);
    me.tween_color_eased(Color::BLUE, 1.0, Easing::EaseIn);
}

blockloom::export!(tick = tick);
"#,
        ) else {
            return;
        };

        publish_one("a1");
        let mut asked = Asked::default();
        script.tick("a1", &mut asked, 0.1);
        assert_eq!(asked.effects.len(), 10);
    }

    #[test]
    fn a_broadcast_is_carried_out_separately_and_a_panic_stays_inside() {
        let project = TempProject::new("broadcast");
        let Some(script) = project.build(
            r#"
use blockloom::*;

fn start(me: &Actor) {
    me.broadcast("go");
}

fn tick(me: &Actor, _dt: f32) {
    // Crossing the C boundary with this would abort the whole game window,
    // so `export!` catches it.
    let empty: Vec<i32> = Vec::new();
    me.say(&format!("{}", empty[1]));
}

blockloom::export!(start = start, tick = tick);
"#,
        ) else {
            return;
        };

        publish_one("a1");
        let mut asked = Asked::default();
        script.start("a1", &mut asked);
        // A broadcast isn't a change to the world, so it isn't an effect.
        assert_eq!(asked.messages, vec!["go".to_string()]);
        assert!(asked.effects.is_empty());

        // The panic is swallowed and the process is still here to assert it.
        script.tick("a1", &mut asked, 0.1);
        assert!(asked.effects.is_empty());
    }

    #[test]
    fn a_compiled_script_drives_the_2d_look_and_reads_the_camera() {
        let project = TempProject::new("look2d");
        let Some(script) = project.build(
            r#"
use blockloom::*;

fn tick(me: &Actor, _dt: f32) {
    me.set_look_2d("cover kind", "wipe");
    me.shake_2d(0.5);
    me.say(&format!("{} {} {}", me.camera_zoom(), me.camera_at_bounds(), me.is_night()));
}

blockloom::export!(tick = tick);
"#,
        ) else {
            return;
        };
        publish_one("a1");
        let mut sensors = blockloom_core::sense::Sensors::default();
        sensors.camera2d.zoom = 32.0;
        sensors.camera2d.at_bounds = true;
        sense::publish(sensors);
        let mut asked = Asked::default();
        script.tick("a1", &mut asked, 0.5);
        use blockloom_core::blocks::Look2dDial;
        assert!(asked.effects.contains(&Effect::SetLook2d {
            dial: Look2dDial::CoverKind,
            value: "wipe".to_string(),
        }));
        assert!(asked.effects.contains(&Effect::SetLook2d {
            dial: Look2dDial::Shake,
            value: "0.5".to_string(),
        }));
        assert!(asked.effects.iter().any(|e| matches!(
            e,
            Effect::Say { text, .. } if text == "32 true false"
        )));
    }

    #[test]
    fn a_compiled_script_drives_save_slots_and_language_like_blocks() {
        let project = TempProject::new("slots");
        let Some(script) = project.build(
            r#"
use blockloom::*;

fn tick(me: &Actor, _dt: f32) {
    me.switch_save_slot("Slot 2");
    me.delete_save_slot("Slot 1");
    me.set_language("fr");
    me.say(&me.save_slot());
    me.say(&me.save_slots());
    me.say(&me.language());
    me.say(&me.text_for("greeting"));
}

blockloom::export!(tick = tick);
"#,
        ) else {
            return;
        };
        publish_one("a1");
        blockloom_core::sense::publish_saves(
            "Slot 2",
            &["default".to_string(), "Slot 2".to_string()],
        );
        blockloom_core::sense::publish_language("fr");
        blockloom_core::sense::set_locale_table(Some(blockloom_core::locale::Localization {
            default_language: "en".to_string(),
            strings: HashMap::from([(
                "greeting".to_string(),
                HashMap::from([
                    ("en".to_string(), "Hello".to_string()),
                    ("fr".to_string(), "Bonjour".to_string()),
                ]),
            )]),
        }));
        let mut asked = Asked::default();
        script.tick("a1", &mut asked, 0.5);
        let said: Vec<_> = asked
            .effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Say { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert!(
            asked.effects.iter().any(|effect| matches!(
                effect,
                Effect::SwitchSaveSlot { actor, slot }
                if actor == "a1" && slot == "Slot 2"
            )),
            "{:?}",
            asked.effects
        );
        assert!(
            asked.effects.iter().any(|effect| matches!(
                effect,
                Effect::DeleteSaveSlot { actor, slot }
                if actor == "a1" && slot == "Slot 1"
            )),
            "{:?}",
            asked.effects
        );
        assert!(
            asked.effects.iter().any(|effect| matches!(
                effect,
                Effect::SetLanguage { actor, language }
                if actor == "a1" && language == "fr"
            )),
            "{:?}",
            asked.effects
        );
        assert_eq!(
            said,
            vec!["Slot 2", "[\"default\",\"Slot 2\"]", "fr", "Bonjour"]
        );
        assert!(
            asked
                .effects
                .iter()
                .all(|effect| !matches!(effect, Effect::Error { .. }))
        );
        blockloom_core::sense::set_locale_table(None);
        publish_one("a1");
    }

    #[test]
    fn a_compiled_script_reads_batched_poses_without_observing_queued_writes() {
        let project = TempProject::new("poses");
        let Some(script) = project.build(
            r#"
use blockloom::*;
extern "C" fn counted_read(ctx: *mut std::ffi::c_void, what: u32, _: Str, _: Str,
    out: *mut u8, capacity: usize, length: *mut usize) -> u32 {
    if what != BYTES_POSE || capacity != POSE_BYTES { return MISSING; }
    unsafe {
        *ctx.cast::<usize>() += 1;
        std::ptr::write_bytes(out, 0, POSE_BYTES);
        *length = POSE_BYTES;
    }
    OK
}
fn tick(me: &Actor, _dt: f32) {
    let mut calls = 0usize;
    let api = HostApi { abi: ABI_VERSION, read_text: counted_read,
        read_number: unused_number, act: unused_act };
    let counted = unsafe { Actor::from_raw((&raw mut calls).cast(), &api) };
    assert_eq!(counted.pose().position, [0.0; 3]);
    assert_eq!(calls, 1);
    let pose = me.pose();
    assert_eq!(pose.position, [3.0, 7.0, -2.0]);
    assert_eq!(pose.rotation, [10.0, 20.0, 30.0]);
    assert_eq!(pose.scale, 1.5);
    assert_eq!(pose.position[0], me.x());
    assert_eq!(pose.rotation[1], me.rotation(Axis::Y));
    assert_eq!(pose.scale, me.scale());
    assert_eq!(me.pose_of(" Player "), Some(pose));
    assert_eq!(me.pose_of("player"), Some(pose));
    assert_eq!(me.pose_of(""), Some(pose));
    assert_eq!(me.pose_of("a1"), Some(pose));
    assert_eq!(me.pose_of("missing"), None);
    let friend = me.pose_of("Friend").unwrap();
    assert_eq!(friend.position, [-4.0, 5.0, 6.0]);
    assert_eq!(friend.rotation, [0.0, 0.0, -90.0]);
    assert_eq!(friend.scale, 2.0);
    me.go_to(100.0, 200.0, 300.0);
    assert_eq!(me.pose(), pose);
    me.say("pose reads passed");
}
extern "C" fn unused_number(_: *mut std::ffi::c_void, _: u32, _: Str, _: Str,
    _: f64, _: *mut f64) -> u32 { MISSING }
extern "C" fn unused_act(_: *mut std::ffi::c_void, _: u32, _: Str, _: Str, _: Str,
    _: *const f64, _: usize) {}
blockloom::export!(tick = tick);
"#,
        ) else {
            return;
        };
        let mut sensors = Sensors::default();
        sensors.actors.insert(
            "a1".into(),
            ActorSense {
                name: "Player".into(),
                position: [3.0, 7.0, -2.0],
                rotation: [10.0, 20.0, 30.0],
                scale: 1.5,
                ..Default::default()
            },
        );
        sensors.actors.insert(
            "b1".into(),
            ActorSense {
                name: "Friend".into(),
                position: [-4.0, 5.0, 6.0],
                rotation: [0.0, 0.0, -90.0],
                scale: 2.0,
                ..Default::default()
            },
        );
        sense::publish(sensors);
        let mut asked = Asked::default();
        script.tick("a1", &mut asked, 0.1);
        assert_eq!(asked.effects.len(), 2);
        assert!(
            matches!(&asked.effects[1], Effect::Say { text, .. } if text == "pose reads passed")
        );
    }

    #[test]
    fn a_script_can_read_another_actor() {
        let project = TempProject::new("crossactor");
        let Some(script) = project.build(
            r#"
use blockloom::*;

fn start(me: &Actor) {}

fn tick(me: &Actor, _dt: f32) {
    me.say(&format!(
        "{} is at {},{}",
        "Friend",
        me.position_of("Friend", Axis::X),
        me.position_of("Friend", Axis::Y)
    ));
}

blockloom::export!(start = start, tick = tick);
"#,
        ) else {
            return;
        };

        let mut sensors = Sensors::default();
        sensors.actors.insert(
            "a1".to_string(),
            ActorSense {
                name: "Me".to_string(),
                ..Default::default()
            },
        );
        sensors.actors.insert(
            "b1".to_string(),
            ActorSense {
                name: "Friend".to_string(),
                position: [3.0, 7.0, 0.0],
                ..Default::default()
            },
        );
        sense::publish(sensors);

        let mut asked = Asked::default();
        script.tick("a1", &mut asked, 0.1);
        assert_eq!(
            asked.effects,
            vec![Effect::Say {
                actor: "a1".to_string(),
                text: "Friend is at 3,7".to_string(),
            }]
        );
    }

    #[test]
    fn a_compiled_script_drives_another_actor_through_a_handle() {
        let project = TempProject::new("actorref");
        let Some(script) = project.build(
            r#"
use blockloom::*;

fn tick(me: &Actor, _dt: f32) {
    let ball = me.world().actor("Friend");
    let pose = ball.pose().unwrap();
    // Reads see the snapshot, so this is where it stands now.
    me.say(&format!("friend at {}", pose.position[0]));
    ball.go_to(pose.position[0] + 10.0, pose.position[1], pose.position[2]);
    ball.set_color("red");
    ball.push(1.0, 0.0, 0.0);
    // A read straight after a write still sees the old value.
    assert_eq!(ball.pose(), Some(pose));
    me.actor("Nobody").go_to(0.0, 0.0, 0.0);
}

blockloom::export!(tick = tick);
"#,
        ) else {
            return;
        };

        let mut sensors = Sensors::default();
        sensors.actors.insert(
            "a1".to_string(),
            ActorSense {
                name: "Me".to_string(),
                ..Default::default()
            },
        );
        sensors.actors.insert(
            "b1".to_string(),
            ActorSense {
                name: "Friend".to_string(),
                position: [3.0, 7.0, 0.0],
                ..Default::default()
            },
        );
        sense::publish(sensors);

        let mut asked = Asked::default();
        script.tick("a1", &mut asked, 0.1);
        assert_eq!(
            asked.effects,
            vec![
                Effect::Say {
                    actor: "a1".to_string(),
                    text: "friend at 3".to_string(),
                },
                Effect::GoTo {
                    actor: "b1".to_string(),
                    position: [13.0, 7.0, 0.0],
                },
                Effect::SetColor {
                    actor: "b1".to_string(),
                    color: "red".to_string(),
                },
                Effect::ApplyImpulse {
                    actor: "b1".to_string(),
                    impulse: [1.0, 0.0, 0.0],
                },
                Effect::Error {
                    actor: "a1".to_string(),
                    message: "there's no actor named \"Nobody\"".to_string(),
                },
            ]
        );
    }

    #[test]
    fn a_library_that_never_called_export_is_refused() {
        let project = TempProject::new("notascript");
        // A real cdylib, but one that never called `export!`.
        let Some(_) = (blockloom_core::script::toolchain_version().is_ok()).then(|| {
            std::fs::write(
                project.0.join("assets/scripts/test.rs"),
                "pub fn unused() {}\n",
            )
            .expect("the script");
            blockloom_core::script::compile(&project.0, "assets/scripts/test.rs")
                .expect("an empty script still compiles");
        }) else {
            return;
        };

        let Err(error) = LoadedScript::load(&project.0, "assets/scripts/test.rs") else {
            panic!("a library with no entry points isn't a script");
        };
        // It fails at the ABI stamp, which `export!` is what writes - so the
        // version check is also the "is this ours at all" check.
        assert!(error.contains("isn't a Blockloom script"), "{error}");
    }
}

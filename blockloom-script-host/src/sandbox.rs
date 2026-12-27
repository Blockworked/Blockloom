//! Running a script as WebAssembly on the desktop, beside the native path.
//!
//! The module is a core wasm binary (no component model, no WASI) importing
//! only the same three host calls a web script imports
//! (`blockloom.read_number/read_text/act` over [`abi::WasmCall`]) and
//! exporting its memory plus the `blockloom_script_*` entry points. Any
//! language that can emit that shape - Rust through
//! `compile_for(..., WEB_TARGET)`, or a TinyGo/componentize toolchain over
//! the frozen [`blockloom_core::script::wit`] world - runs here sandboxed:
//! its own linear memory with a ceiling, no imports but the three calls, and
//! a fuel budget per entry point. A call that runs out of fuel or traps stops
//! the script for the rest of the run, exactly like a trapped web script,
//! while native scripts keep their speed.
//!
//! Play builds the wasm beside the native library when this machine has the
//! wasm target installed, and the engine loads native first with wasm as the
//! fallback (`ScriptBackend`), or wasm first under
//! `BLOCKLOOM_SCRIPT_BACKEND=wasm`.

use crate::{Asked, ScriptEvent};
use blockloom_core::script::abi;
use blockloom_core::sense;
use blockloom_core::vm::Effect;
use blockloom_plugin_api::wasm::FUEL_PER_MS;
use std::cell::RefCell;
use wasmi::{
    Caller, Config, Engine, Extern, Linker, Memory, Module, Store, StoreLimitsBuilder, TrapCode,
    TypedFunc,
};

/// The actor's name (offset, length), the event kind and its four numbers.
type EventArgs = (i32, i32, i32, f64, f64, f64, f64);

/// Fuel budget for a hot entry point (`tick`/`frame`/`ui`): ten milliseconds
/// of work, after which the call stops rather than the frame.
pub const TICK_BUDGET_MS: u32 = 10;
/// Budget for a rare entry point (`start`/`event`/`stop`/`destroy`), matching
/// the plugin host's per-call default.
pub const CALL_BUDGET_MS: u32 = 50;
/// How many times its budget a guest language component's first call gets:
/// a managed runtime (Mono, the JVM-style ones) finishes booting there.
pub const BOOT_CALL_FACTOR: u32 = 20;
/// Linear-memory ceiling, matching the plugin host's default.
pub const MEMORY_LIMIT_MIB: u32 = 64;

/// Whether `bytes` look like a wasm module rather than a native library.
pub fn is_wasm(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\0asm")
}

struct HostState {
    /// Who is running while a guest call is in progress.
    actor: String,
    /// Where effects land. Set for the entry call in progress and null
    /// otherwise; host functions run only during guest execution on this
    /// thread, so the pointer is live whenever they can see it.
    asked: *mut Asked,
    stopped: bool,
    stop_reason: String,
    /// The last line the guest logged, which is where its panic hook puts the
    /// panic's message before the trap.
    last_log: String,
    limits: wasmi::StoreLimits,
}

fn guest_memory(caller: &Caller<'_, HostState>) -> Option<Memory> {
    match caller.get_export("memory") {
        Some(Extern::Memory(memory)) => Some(memory),
        _ => None,
    }
}

fn read_guest(caller: &Caller<'_, HostState>, ptr: u32, len: u32) -> Option<Vec<u8>> {
    if len == 0 {
        return Some(Vec::new());
    }
    let memory = guest_memory(caller)?;
    let mut bytes = vec![0u8; len as usize];
    memory.read(caller, ptr as usize, &mut bytes).ok()?;
    Some(bytes)
}

fn read_text(caller: &Caller<'_, HostState>, ptr: u32, len: u32) -> String {
    String::from_utf8(read_guest(caller, ptr, len).unwrap_or_default()).unwrap_or_default()
}

/// The `abi::WasmCall` at `at` in the guest's memory.
fn read_call(caller: &Caller<'_, HostState>, at: u32) -> Option<abi::WasmCall> {
    let bytes = read_guest(caller, at, std::mem::size_of::<abi::WasmCall>() as u32)?;
    if bytes.len() < std::mem::size_of::<abi::WasmCall>() {
        return None;
    }
    // Safety: every field is a plain number, so any bytes are one.
    Some(unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<abi::WasmCall>()) })
}

fn write_guest(caller: &mut Caller<'_, HostState>, at: u32, bytes: &[u8]) {
    if bytes.is_empty() || at == 0 {
        return;
    }
    let Some(memory) = guest_memory(caller) else {
        return;
    };
    let _ = memory.write(caller, at as usize, bytes);
}

fn host_read_number(mut caller: Caller<'_, HostState>, ctx: i32, what: i32, at: i32) -> i32 {
    let _ = ctx;
    let Some(call) = read_call(&caller, at as u32) else {
        return abi::MISSING as i32;
    };
    let a = read_text(&caller, call.a_ptr, call.a_len);
    let b = read_text(&caller, call.b_ptr, call.b_len);
    let actor = caller.data().actor.clone();
    match crate::number_for(&actor, what as u32, &a, &b, call.arg) {
        Some(value) => {
            write_guest(&mut caller, call.out, &value.to_le_bytes());
            abi::OK as i32
        }
        None => abi::MISSING as i32,
    }
}

fn host_read_text(mut caller: Caller<'_, HostState>, ctx: i32, what: i32, at: i32) -> i32 {
    let _ = ctx;
    let Some(call) = read_call(&caller, at as u32) else {
        return abi::MISSING as i32;
    };
    let a = read_text(&caller, call.a_ptr, call.a_len);
    let b = read_text(&caller, call.b_ptr, call.b_len);
    let actor = caller.data().actor.clone();
    let answer: Option<Vec<u8>> = if what as u32 == abi::BYTES_POSE {
        crate::pose_bytes_for(&actor, &a).map(|bytes| bytes.to_vec())
    } else {
        crate::text_for(&actor, what as u32, &a, &b).map(|text| text.into_bytes())
    };
    let Some(answer) = answer else {
        return abi::MISSING as i32;
    };
    write_guest(
        &mut caller,
        call.out_len,
        &(answer.len() as u32).to_le_bytes(),
    );
    if answer.len() > call.out_cap as usize {
        return abi::TOO_LONG as i32;
    }
    write_guest(&mut caller, call.out, &answer);
    abi::OK as i32
}

fn host_act(mut caller: Caller<'_, HostState>, ctx: i32, what: i32, at: i32) -> i32 {
    let _ = ctx;
    let Some(call) = read_call(&caller, at as u32) else {
        return abi::MISSING as i32;
    };
    let a = read_text(&caller, call.a_ptr, call.a_len);
    let b = read_text(&caller, call.b_ptr, call.b_len);
    let c = read_text(&caller, call.c_ptr, call.c_len);
    let raw = read_guest(&caller, call.numbers, call.count.saturating_mul(8)).unwrap_or_default();
    let numbers: Vec<f64> = raw
        .as_chunks::<8>()
        .0
        .iter()
        .map(|chunk| f64::from_le_bytes(*chunk))
        .collect();
    if what as u32 == abi::ACT_LOG {
        caller.data_mut().last_log = a.clone();
    }
    let actor = caller.data().actor.clone();
    // Safety: `asked` is set for the entry call in progress and this host
    // function runs only inside it, on this thread.
    let asked = caller.data_mut().asked;
    let asked = unsafe { &mut *asked };
    crate::act_for_asked(&actor, asked, what as u32, &a, &b, &c, &numbers);
    abi::OK as i32
}

/// One actor's script as a sandboxed wasm module. Not thread-safe by itself:
/// the engine holds it on the main thread, as with the VM.
pub struct WasmScript {
    relative: String,
    store: RefCell<Store<HostState>>,
    memory: Memory,
    start: TypedFunc<(i32, i32), ()>,
    tick: TypedFunc<(i32, i32, f32), ()>,
    frame: Option<TypedFunc<(i32, i32, f32), ()>>,
    ui: Option<TypedFunc<(i32, i32, f32), ()>>,
    stop: Option<TypedFunc<(i32, i32), ()>>,
    destroy: Option<TypedFunc<(i32, i32), ()>>,
    event: TypedFunc<EventArgs, ()>,
}

impl WasmScript {
    /// Compiles and starts `bytes` as `relative`'s script. Refuses anything
    /// but a core module importing only the three host calls, so no WASI or
    /// component-model imports reach the tick path.
    pub fn load_bytes(bytes: &[u8], relative: &str) -> Result<WasmScript, String> {
        if !is_wasm(bytes) {
            return Err(format!("{relative} isn't a WebAssembly module"));
        }
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module = Module::new(&engine, bytes).map_err(|e| format!("{relative}: {e}"))?;
        for import in module.imports() {
            let (module_name, name) = (import.module(), import.name());
            let allowed = module_name == abi::WASM_MODULE
                && [abi::WASM_READ_NUMBER, abi::WASM_READ_TEXT, abi::WASM_ACT].contains(&name);
            if !allowed {
                return Err(format!(
                    "{relative} imports {module_name}.{name}, but scripts may only import the three blockloom host calls"
                ));
            }
        }
        let limits = StoreLimitsBuilder::new()
            .memory_size(MEMORY_LIMIT_MIB as usize * 1024 * 1024)
            .memories(1)
            .instances(1)
            .tables(8)
            .trap_on_grow_failure(false)
            .build();
        let mut store = Store::new(
            &engine,
            HostState {
                actor: String::new(),
                asked: std::ptr::null_mut(),
                stopped: false,
                stop_reason: String::new(),
                last_log: String::new(),
                limits,
            },
        );
        store.limiter(|state| &mut state.limits);
        store
            .set_fuel(u64::from(CALL_BUDGET_MS) * FUEL_PER_MS)
            .map_err(|e| e.to_string())?;
        let mut linker = <Linker<HostState>>::new(&engine);
        linker
            .func_wrap(abi::WASM_MODULE, abi::WASM_READ_NUMBER, host_read_number)
            .map_err(|e| e.to_string())?;
        linker
            .func_wrap(abi::WASM_MODULE, abi::WASM_READ_TEXT, host_read_text)
            .map_err(|e| e.to_string())?;
        linker
            .func_wrap(abi::WASM_MODULE, abi::WASM_ACT, host_act)
            .map_err(|e| e.to_string())?;
        let instance = linker
            .instantiate_and_start(&mut store, &module)
            .map_err(|e| format!("{relative} couldn't start: {e}"))?;
        let export = |name: &str| format!("{relative} doesn't export {name}");
        let version = instance
            .get_typed_func::<(), i32>(&store, "blockloom_script_abi")
            .map_err(|_| format!("{relative} isn't a Blockloom script"))?
            .call(&mut store, ())
            .map_err(|e| e.to_string())?;
        if version as u32 != abi::ABI_VERSION {
            return Err(format!(
                "{relative} was built against script ABI {version}, this runtime speaks {}. Build the game again.",
                abi::ABI_VERSION
            ));
        }
        let start = instance
            .get_typed_func(&store, "blockloom_script_start")
            .map_err(|_| export("blockloom_script_start"))?;
        let tick = instance
            .get_typed_func(&store, "blockloom_script_tick")
            .map_err(|_| export("blockloom_script_tick"))?;
        let event = instance
            .get_typed_func(&store, "blockloom_script_event")
            .map_err(|_| export("blockloom_script_event"))?;
        let optional_frame = |name: &str| instance.get_typed_func(&store, name).ok();
        let optional_lifecycle = |name: &str| instance.get_typed_func(&store, name).ok();
        let frame: Option<TypedFunc<(i32, i32, f32), ()>> =
            optional_frame("blockloom_script_frame");
        let ui: Option<TypedFunc<(i32, i32, f32), ()>> = optional_frame("blockloom_script_ui");
        let stop: Option<TypedFunc<(i32, i32), ()>> = optional_lifecycle("blockloom_script_stop");
        let destroy: Option<TypedFunc<(i32, i32), ()>> =
            optional_lifecycle("blockloom_script_destroy");
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or_else(|| format!("{relative} exports no memory"))?;
        Ok(WasmScript {
            relative: relative.to_string(),
            store: RefCell::new(store),
            memory,
            start,
            tick,
            frame,
            ui,
            stop,
            destroy,
            event,
        })
    }

    /// Loads the wasm build of `relative` the editor produced with
    /// `compile_for(..., WEB_TARGET)`. Play builds it alongside the native
    /// library; this is the seam that wiring reads through.
    pub fn load_file(project_dir: &std::path::Path, relative: &str) -> Result<WasmScript, String> {
        let path = blockloom_core::script::library_path_for(
            project_dir,
            relative,
            Some(blockloom_core::script::WEB_TARGET),
        );
        let bytes =
            blockloom_core::vfs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::load_bytes(&bytes, relative)
    }

    /// Whether this script already trapped or ran out of fuel. Its memory may
    /// be half-updated, so the engine drops it rather than calling back in.
    pub fn is_stopped(&self) -> bool {
        self.store.borrow().data().stopped
    }

    fn budget_ms(hot: bool) -> u32 {
        if hot { TICK_BUDGET_MS } else { CALL_BUDGET_MS }
    }

    /// Runs one entry point with `actor`'s sensing scope and event words, the
    /// way a native script runs. A trap or an empty fuel tank stops the
    /// script with an error effect instead of taking the run down.
    fn call(
        &self,
        actor: &str,
        asked: &mut Asked,
        hot: bool,
        event: Option<&ScriptEvent>,
        f: impl FnOnce(&mut Store<HostState>) -> Result<(), wasmi::Error>,
    ) {
        if self.is_stopped() {
            return;
        }
        let run = |store: &mut Store<HostState>| {
            store.set_fuel(u64::from(Self::budget_ms(hot)) * FUEL_PER_MS)?;
            store.data_mut().actor = actor.to_string();
            store.data_mut().asked = asked as *mut Asked;
            let result = f(store);
            store.data_mut().asked = std::ptr::null_mut();
            result
        };
        let mut result: Result<(), wasmi::Error> = Ok(());
        sense::with_actor(actor, || {
            if let Some(event) = event {
                crate::with_event_words(event, || {
                    result = run(&mut self.store.borrow_mut());
                });
            } else {
                result = run(&mut self.store.borrow_mut());
            }
        });
        if let Err(error) = result {
            self.stop_with(actor, asked, hot, error);
        }
        let _ = &self.memory;
    }

    fn stop_with(&self, actor: &str, asked: &mut Asked, hot: bool, error: wasmi::Error) {
        let mut store = self.store.borrow_mut();
        store.data_mut().stopped = true;
        let reason = match error.as_trap_code() {
            Some(TrapCode::OutOfFuel) => format!(
                "used more than its {} ms of work for one call and was stopped",
                Self::budget_ms(hot)
            ),
            _ => {
                let logged = store.data().last_log.clone();
                if logged.starts_with("the script panicked") {
                    logged
                } else {
                    format!("trapped: {error}")
                }
            }
        };
        store.data_mut().stop_reason = reason.clone();
        asked.effects.push(Effect::Error {
            actor: actor.to_string(),
            message: format!("{}: {reason}. It won't run again this game.", self.relative),
        });
    }

    pub fn start(&self, actor: &str, asked: &mut Asked) {
        let start = self.start;
        self.call(actor, asked, false, None, |store| start.call(store, (0, 0)));
    }

    pub fn tick(&self, actor: &str, asked: &mut Asked, dt: f32) {
        let tick = self.tick;
        self.call(actor, asked, true, None, |store| {
            tick.call(store, (0, 0, dt))
        });
    }

    /// Once per rendered frame while unpaused. A module without a `frame`
    /// export does nothing here.
    pub fn frame(&self, actor: &str, asked: &mut Asked, dt: f32) {
        let Some(frame) = self.frame else {
            return;
        };
        self.call(actor, asked, true, None, |store| {
            frame.call(store, (0, 0, dt))
        });
    }

    /// Once per rendered frame even while paused. A module without a `ui`
    /// export does nothing here.
    pub fn ui(&self, actor: &str, asked: &mut Asked, dt: f32) {
        let Some(ui) = self.ui else {
            return;
        };
        self.call(actor, asked, true, None, |store| ui.call(store, (0, 0, dt)));
    }

    /// Once when the run ends. A module without a `stop` export does nothing.
    pub fn stop(&self, actor: &str, asked: &mut Asked) {
        let Some(stop) = self.stop else {
            return;
        };
        self.call(actor, asked, false, None, |store| stop.call(store, (0, 0)));
    }

    /// Once when this actor is deleted mid-run. A module without a `destroy`
    /// export does nothing.
    pub fn destroy(&self, actor: &str, asked: &mut Asked) {
        let Some(destroy) = self.destroy else {
            return;
        };
        self.call(actor, asked, false, None, |store| {
            destroy.call(store, (0, 0))
        });
    }

    pub fn event(&self, actor: &str, asked: &mut Asked, event: &ScriptEvent) {
        let [n0, n1, n2, n3] = event.numbers;
        let kind = event.kind;
        let event_func = self.event;
        self.call(actor, asked, false, Some(event), |store| {
            event_func.call(store, (0, 0, kind as i32, n0, n1, n2, n3))
        });
    }
}

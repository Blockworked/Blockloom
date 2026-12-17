//! Game systems: the project's script entry files that run once per fixed tick
//! with no actor, in the order the Systems list gives. See
//! `blockloom_core::systems` for the list itself.
//!
//! Each system is sandboxed: a core wasm module (Rust, C) under wasmi or a
//! component (the other guest languages) under wasmtime. It hears the gameplay events
//! of the tick before, once each, in the order they fired, and nothing while
//! the game is paused. What one call asks for is kept apart until the call
//! returns: a system that traps loses everything it asked for that tick,
//! variable, list and dict writes included, stops for the rest of the scene,
//! and the others carry on.

use crate::bridge;
use crate::engine::Engine;
use crate::script::{Asked, ScriptEvent};
use blockloom_core::project::Project;
use blockloom_core::systems as list;
use blockloom_core::vm::{Effect, Event};
use blockloom_protocol::RuntimeMessage;

/// How many events wait for the systems at most. Past this the newest are
/// dropped and the systems are told once.
pub const INBOX_LIMIT: usize = 1024;

/// What a system's code has to answer to. The core wasm sandbox and the
/// component host both implement it; another host only needs these.
/// Every call fills the `Asked` it is handed and nothing else, so the caller
/// can drop a trapped call's asks whole.
pub trait SystemModule {
    fn start(&self, owner: &str, asked: &mut Asked);
    fn tick(&self, owner: &str, asked: &mut Asked, dt: f32);
    fn event(&self, owner: &str, asked: &mut Asked, event: &ScriptEvent);
    /// Trapped or out of fuel: never called again.
    fn is_stopped(&self) -> bool;
}

/// In a browser a system is a wasm module the page compiled, opened the way
/// an actor's script is.
#[cfg(target_arch = "wasm32")]
impl SystemModule for crate::script::LoadedScript {
    fn start(&self, owner: &str, asked: &mut Asked) {
        crate::script::LoadedScript::start(self, owner, asked);
    }
    fn tick(&self, owner: &str, asked: &mut Asked, dt: f32) {
        crate::script::LoadedScript::tick(self, owner, asked, dt);
    }
    fn event(&self, owner: &str, asked: &mut Asked, event: &ScriptEvent) {
        crate::script::LoadedScript::event(self, owner, asked, event);
    }
    fn is_stopped(&self) -> bool {
        crate::script::LoadedScript::is_stopped(self)
    }
}

/// Opens one system's module: sandboxed under wasmi or wasmtime on a desktop
/// (see `open_module`), the page's compiled module in a browser.
fn load_module(engine: &Engine, path: &str) -> Result<Box<dyn SystemModule>, String> {
    crate::script::install_host();
    #[cfg(target_arch = "wasm32")]
    {
        let _ = engine;
        crate::script::LoadedScript::load(std::path::Path::new(""), path)
            .map(|script| Box::new(script) as Box<dyn SystemModule>)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = engine
            .project_dir
            .clone()
            .ok_or_else(|| "the game has no folder to load it from".to_string())?;
        open_module(&dir, path)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl SystemModule for crate::script_wasm::WasmScript {
    fn start(&self, owner: &str, asked: &mut Asked) {
        crate::script_wasm::WasmScript::start(self, owner, asked);
    }
    fn tick(&self, owner: &str, asked: &mut Asked, dt: f32) {
        crate::script_wasm::WasmScript::tick(self, owner, asked, dt);
    }
    fn event(&self, owner: &str, asked: &mut Asked, event: &ScriptEvent) {
        crate::script_wasm::WasmScript::event(self, owner, asked, event);
    }
    fn is_stopped(&self) -> bool {
        crate::script_wasm::WasmScript::is_stopped(self)
    }
}

#[cfg(all(
    feature = "components",
    not(any(target_arch = "wasm32", target_os = "android"))
))]
impl SystemModule for crate::script_component::ComponentScript {
    fn start(&self, owner: &str, asked: &mut Asked) {
        crate::script_component::ComponentScript::start(self, owner, asked);
    }
    fn tick(&self, owner: &str, asked: &mut Asked, dt: f32) {
        crate::script_component::ComponentScript::tick(self, owner, asked, dt);
    }
    fn event(&self, owner: &str, asked: &mut Asked, event: &ScriptEvent) {
        crate::script_component::ComponentScript::event(self, owner, asked, event);
    }
    fn is_stopped(&self) -> bool {
        crate::script_component::ComponentScript::is_stopped(self)
    }
}

/// Opens one system's built module: a Rust system's core wasm build, or the
/// module a guest language's toolchain (or the user) built, as a component
/// when it is one.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn open_module(
    project_dir: &std::path::Path,
    relative: &str,
) -> Result<Box<dyn SystemModule>, String> {
    use blockloom_core::script::lang::Language;
    if Language::of(relative).is_none_or(|language| language.is_rust()) {
        return crate::script_wasm::WasmScript::load_file(project_dir, relative)
            .map(|script| Box::new(script) as Box<dyn SystemModule>);
    }
    #[cfg(target_os = "android")]
    return Err(format!(
        "{relative} isn't Rust, and Android runs only Rust systems"
    ));
    #[cfg(not(target_os = "android"))]
    match crate::engine::load_prebuilt(project_dir, relative)? {
        crate::engine::ScriptBackend::Wasm(script) => Ok(script),
        #[cfg(feature = "components")]
        crate::engine::ScriptBackend::Component(script) => Ok(script),
        crate::engine::ScriptBackend::Native(_) => Err(format!(
            "{relative} opened as a native library, which a system never is"
        )),
    }
}

/// What to do when a system's module won't open.
fn load_fix(relative: &str) -> String {
    use blockloom_core::script::lang::Language;
    match Language::of(relative) {
        Some(language) if language.is_prebuilt() => {
            "Rebuild the .wasm with its own toolchain".to_string()
        }
        Some(language) if !language.is_rust() => format!(
            "Press Play to build it, with the {} toolchain installed ({})",
            language.name(),
            language.install_hint()
        ),
        _ => "Press Play to build it, with the wasm32-unknown-unknown target installed".to_string(),
    }
}

/// One system open for the active scene.
pub struct RunningSystem {
    pub id: String,
    pub owner: String,
    pub script: Box<dyn SystemModule>,
    pub started: bool,
    /// Trapped or ran out of fuel: never called again this scene.
    pub stopped: bool,
    /// Already told it asked to change itself, so the log says it once.
    pub warned: bool,
}

/// Opens the active scene's systems, fresh: no state, no queued events, the
/// tick count back at zero. Called on every world rebuild, scene switches
/// included.
pub(crate) fn open_systems(engine: &mut Engine, project: &Project) {
    for system in &engine.systems {
        crate::script::forget_script_data(&system.owner);
    }
    engine.systems.clear();
    engine.system_inbox.clear();
    engine.system_inbox_full = false;
    engine.system_tick = 0;
    if let Err(problems) = list::validate(project) {
        for message in problems {
            report(message);
        }
        return;
    }
    let wanted: Vec<&list::GameSystem> = list::for_scene(project, &project.active_scene).collect();
    if wanted.is_empty() {
        return;
    }
    // A desktop run with no project folder (a bare test world) has nowhere
    // to load modules from, and nothing to say about it.
    #[cfg(not(target_arch = "wasm32"))]
    if engine.project_dir.is_none() {
        return;
    }
    for system in wanted {
        let owner = system.owner();
        crate::script::forget_script_data(&owner);
        match load_module(engine, &system.path) {
            Ok(script) => engine.systems.push(RunningSystem {
                id: system.id.clone(),
                owner,
                script,
                started: false,
                stopped: false,
                warned: false,
            }),
            Err(error) => report(format!(
                "System \"{}\" couldn't load {}: {error}. {}",
                system.id,
                system.path,
                load_fix(&system.path)
            )),
        }
    }
}

fn report(message: String) {
    bridge::send(&RuntimeMessage::Error {
        actor: String::new(),
        message,
    });
}

/// Queues an event for the systems' next tick. Only gameplay while running:
/// paused UI traffic is the scripts' `ui` business, not the rules'.
pub(crate) fn queue(engine: &mut Engine, event: &Event) {
    if !engine.running || engine.paused || engine.systems.is_empty() {
        return;
    }
    if engine.system_inbox.len() < INBOX_LIMIT {
        engine
            .system_inbox
            .push((engine.system_tick, event.clone()));
    } else {
        engine.system_inbox_full = true;
    }
}

/// Moves the systems' clock on one fixed tick. Runs first in the step, so
/// everything fired during tick N carries N and is heard on N + 1.
pub fn begin_system_tick(mut engine: bevy::prelude::NonSendMut<Engine>) {
    if engine.running && !engine.paused && !engine.systems.is_empty() {
        engine.system_tick += 1;
    }
}

/// Runs every open system for this fixed tick, in list order, and applies
/// what they asked the way scripts' asks are applied.
pub fn step_systems(
    mut engine: bevy::prelude::NonSendMut<Engine>,
    time: bevy::prelude::Res<bevy::prelude::Time>,
    mut effects: bevy::prelude::ResMut<crate::engine::PendingEffects>,
    queries: crate::queries::QueryAccess,
) {
    if !engine.running || engine.paused || engine.systems.is_empty() {
        return;
    }
    let dt = time.delta_secs();
    let ticks = engine.contact_ticks;
    let asked = run_systems(&mut engine, dt, |calls| queries.scope(ticks, calls));
    crate::world::apply_script_asks(&mut engine, asked, &mut effects.0);
}

/// The testable core of [`step_systems`]: one tick of every system, with
/// `sensing` wrapping the calls in whatever world view they read.
pub(crate) fn run_systems(
    engine: &mut Engine,
    dt: f32,
    sensing: impl FnOnce(&mut dyn FnMut()),
) -> Asked {
    let now = engine.system_tick;
    let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut engine.system_inbox)
        .into_iter()
        .partition(|(stamp, _)| *stamp < now);
    engine.system_inbox = later;
    let name_of = |id: &str| {
        engine
            .actor(id)
            .map(|actor| actor.name.clone())
            .unwrap_or_default()
    };
    // Broadcast-shaped events only: a contact belongs to the actors touching.
    let heard: Vec<ScriptEvent> = due
        .iter()
        .filter_map(|(_, event)| ScriptEvent::of(event, name_of))
        .filter(|(to, _)| to.is_none())
        .map(|(_, event)| event)
        .collect();

    let mut merged = Asked::default();
    if std::mem::take(&mut engine.system_inbox_full) {
        merged.effects.push(Effect::Error {
            actor: String::new(),
            message: format!(
                "More than {INBOX_LIMIT} events fired in one tick, so the game systems missed some: broadcast less often"
            ),
        });
    }
    let outcomes = call_all(engine, dt, &heard, sensing);
    for (system, asked) in engine.systems.iter_mut().zip(outcomes) {
        system.started = true;
        settle(system, asked, &mut merged);
    }
    merged
}

fn call_all(
    engine: &Engine,
    dt: f32,
    heard: &[ScriptEvent],
    sensing: impl FnOnce(&mut dyn FnMut()),
) -> Vec<Asked> {
    let mut outcomes = Vec::with_capacity(engine.systems.len());
    let systems = &engine.systems;
    let (variables, lists, dicts) = (&engine.variables, &engine.lists, &engine.dicts);
    crate::script::with_script_stores(variables, lists, dicts, || {
        sensing(&mut || {
            for system in systems {
                // Each call gets its own buffer, so a trap can drop it whole,
                // and its store writes are kept until it returns.
                let mut asked = Asked::default();
                if !system.stopped {
                    variables.begin_undo();
                    lists.begin_undo();
                    dicts.begin_undo();
                    let script = &system.script;
                    if !system.started {
                        script.start(&system.owner, &mut asked);
                    }
                    for event in heard {
                        if script.is_stopped() {
                            break;
                        }
                        script.event(&system.owner, &mut asked, event);
                    }
                    script.tick(&system.owner, &mut asked, dt);
                    let trapped = script.is_stopped();
                    variables.finish_undo(trapped);
                    lists.finish_undo(trapped);
                    dicts.finish_undo(trapped);
                }
                outcomes.push(asked);
            }
        });
    });
    outcomes
}

/// Keeps what one system asked for this tick, or only its diagnostic if it
/// trapped, and refuses anything aimed at the system itself.
fn settle(system: &mut RunningSystem, mut asked: Asked, merged: &mut Asked) {
    if system.stopped {
        return;
    }
    if system.script.is_stopped() {
        system.stopped = true;
        let reason = asked
            .effects
            .iter()
            .rev()
            .find_map(|effect| match effect {
                Effect::Error { message, .. } => Some(message.clone()),
                _ => None,
            })
            .unwrap_or_else(|| "it stopped".to_string());
        merged.effects.push(Effect::Error {
            actor: String::new(),
            message: format!("System \"{}\" stopped: {reason}", system.id),
        });
        return;
    }
    let owner = system.owner.clone();
    let mut refused = false;
    asked.effects.retain_mut(|effect| match effect {
        Effect::Error { actor, message } => {
            *message = format!("System \"{}\": {message}", system.id);
            actor.clear();
            true
        }
        Effect::SwitchScene { .. } => true,
        _ => {
            let mine = effect_actor(effect).as_deref() == Some(owner.as_str());
            refused |= mine;
            !mine
        }
    });
    asked.clones.retain(|(_, wanted)| {
        let mine = means_self(wanted);
        refused |= mine;
        !mine
    });
    asked.deleted.retain(|(_, wanted)| {
        let mine = means_self(wanted);
        refused |= mine;
        !mine
    });
    if refused && !system.warned {
        system.warned = true;
        merged.effects.push(Effect::Error {
            actor: String::new(),
            message: format!(
                "System \"{}\" asked to change itself, but a system has no actor: name the actor it should change",
                system.id
            ),
        });
    }
    merged.effects.append(&mut asked.effects);
    merged.messages.append(&mut asked.messages);
    merged.clones.append(&mut asked.clones);
    merged.created.append(&mut asked.created);
    merged.deleted.append(&mut asked.deleted);
}

/// Who an effect acts on, when it names one.
fn effect_actor(effect: &Effect) -> Option<String> {
    let value = serde_json::to_value(effect).ok()?;
    value.get("actor")?.as_str().map(str::to_string)
}

/// Whether a clone or delete request names the caller, the way the VM reads
/// it. A system has no self to copy or remove.
fn means_self(wanted: &str) -> bool {
    let wanted = wanted.trim();
    wanted.is_empty() || wanted.eq_ignore_ascii_case("myself") || wanted.eq_ignore_ascii_case("me")
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use blockloom_core::scene::Mode;
    use blockloom_core::script::abi;
    use blockloom_core::value::Evaluated;

    /// A system module in WAT. `tick` and `event` are WAT bodies with a
    /// mutable `$n` counter and `$act_text` (act code, text address, length)
    /// and `$act_num` (code, text address, length, number) to hand them. Text
    /// lives at 2048 ("wave"), 2056 ("Enemy"), 2064 ("first"), 2072
    /// ("second"), 2080 ("heard"), 2088 ("score") and 2096 ("log").
    fn module(tick: &str, event: &str) -> String {
        format!(
            r#"
(module
  (import "blockloom" "read_number" (func $rn (param i32 i32 i32) (result i32)))
  (import "blockloom" "read_text" (func $rt (param i32 i32 i32) (result i32)))
  (import "blockloom" "act" (func $act (param i32 i32 i32) (result i32)))
  (memory (export "memory") 1)
  (global $n (mut i32) (i32.const 0))
  (data (i32.const 2048) "wave")
  (data (i32.const 2056) "Enemy")
  (data (i32.const 2064) "first")
  (data (i32.const 2072) "second")
  (data (i32.const 2080) "heard")
  (data (i32.const 2088) "score")
  (data (i32.const 2096) "log")

  (func (export "blockloom_script_abi") (result i32) (i32.const {abi}))

  (func $act_text (param $code i32) (param $ptr i32) (param $len i32)
    (memory.fill (i32.const 1024) (i32.const 0) (i32.const 56))
    (i32.store (i32.const 1024) (local.get $ptr))
    (i32.store (i32.const 1028) (local.get $len))
    (drop (call $act (i32.const 0) (local.get $code) (i32.const 1024))))

  (func $act_num (param $code i32) (param $ptr i32) (param $len i32) (param $value f64)
    (memory.fill (i32.const 1024) (i32.const 0) (i32.const 56))
    (i32.store (i32.const 1024) (local.get $ptr))
    (i32.store (i32.const 1028) (local.get $len))
    (f64.store (i32.const 4112) (local.get $value))
    (i32.store (i32.const 1048) (i32.const 4112))
    (i32.store (i32.const 1052) (i32.const 1))
    (drop (call $act (i32.const 0) (local.get $code) (i32.const 1024))))

  (func (export "blockloom_script_start") (param i32 i32))
  (func (export "blockloom_script_tick") (param i32 i32 f32)
    (global.set $n (i32.add (global.get $n) (i32.const 1)))
    {tick})
  (func (export "blockloom_script_event") (param i32 i32 i32 f64 f64 f64 f64)
    {event})
)
"#,
            abi = abi::ABI_VERSION,
        )
    }

    const WAVE_EVERY_120: &str = "
    (if (i32.eqz (i32.rem_u (global.get $n) (i32.const 120)))
      (then (call $act_text (i32.const BROADCAST) (i32.const 2048) (i32.const 4))))";

    fn code(text: &str) -> String {
        text.replace("BROADCAST", &abi::ACT_BROADCAST.to_string())
            .replace("CLONE", &abi::ACT_CREATE_CLONE.to_string())
            .replace("SAY", &abi::ACT_SAY.to_string())
            .replace("SET_VAR", &abi::ACT_SET_VARIABLE.to_string())
            .replace("LIST_ADD", &abi::ACT_LIST_ADD.to_string())
    }

    fn engine() -> Engine {
        let (_sender, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::TwoD);
        engine.running = true;
        engine
    }

    fn add(engine: &mut Engine, id: &str, tick: &str, event: &str) {
        let wat = module(&code(tick), &code(event));
        let bytes = wat::parse_str(&wat).expect("the fixture is valid");
        let path = format!("assets/scripts/{id}.rs");
        let script = crate::script_wasm::WasmScript::load_bytes(&bytes, &path).expect("loads");
        engine.systems.push(RunningSystem {
            id: id.to_string(),
            owner: list::owner_id(id),
            script: Box::new(script),
            started: false,
            stopped: false,
            warned: false,
        });
    }

    /// One fixed tick: the clock moves first, then the systems run.
    fn tick(engine: &mut Engine) -> Asked {
        engine.system_tick += 1;
        run_systems(engine, 1.0 / 60.0, |calls| calls())
    }

    fn errors(asked: &Asked) -> Vec<String> {
        asked
            .effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Error { message, .. } => Some(message.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_wave_director_runs_with_no_actors() {
        let mut engine = engine();
        engine.project.actors.clear();
        add(&mut engine, "waves", WAVE_EVERY_120, "");
        let mut waves = 0;
        for _ in 0..600 {
            let asked = tick(&mut engine);
            waves += asked.messages.iter().filter(|m| *m == "wave").count();
            assert!(asked.effects.is_empty(), "{:?}", asked.effects);
        }
        assert_eq!(waves, 5, "a wave every 120 ticks from tick 120");
        assert!(engine.project.actors.is_empty(), "no hidden manager actor");
    }

    #[test]
    fn events_arrive_the_tick_after_once_and_never_while_paused() {
        let mut engine = engine();
        add(
            &mut engine,
            "listener",
            "",
            "(call $act_text (i32.const BROADCAST) (i32.const 2080) (i32.const 5))",
        );
        engine.system_tick += 1;
        queue(&mut engine, &Event::Message("go".to_string()));
        let same_tick = run_systems(&mut engine, 1.0 / 60.0, |calls| calls());
        assert!(same_tick.messages.is_empty(), "heard on the tick it fired");
        assert_eq!(tick(&mut engine).messages, ["heard"]);
        assert!(tick(&mut engine).messages.is_empty(), "heard once");

        engine.paused = true;
        queue(&mut engine, &Event::Message("menu".to_string()));
        assert!(engine.system_inbox.is_empty(), "paused traffic is dropped");
    }

    #[test]
    fn a_trap_drops_everything_that_call_asked_for() {
        let mut engine = engine();
        add(
            &mut engine,
            "spawner",
            "(call $act_text (i32.const CLONE) (i32.const 2056) (i32.const 5))
             (call $act_text (i32.const BROADCAST) (i32.const 2048) (i32.const 4))
             unreachable",
            "",
        );
        let asked = tick(&mut engine);
        assert!(asked.clones.is_empty() && asked.messages.is_empty());
        let errors = errors(&asked);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].starts_with("System \"spawner\" stopped"),
            "{}",
            errors[0]
        );
        // Stopped for the rest of the scene, and quiet about it.
        let later = tick(&mut engine);
        assert!(later.effects.is_empty() && later.clones.is_empty());
    }

    #[test]
    fn systems_run_in_list_order_and_one_trap_leaves_the_rest_running() {
        let mut engine = engine();
        add(
            &mut engine,
            "first",
            "(call $act_text (i32.const BROADCAST) (i32.const 2064) (i32.const 5))
             (if (i32.eq (global.get $n) (i32.const 40)) (then unreachable))",
            "",
        );
        add(
            &mut engine,
            "second",
            "(call $act_text (i32.const BROADCAST) (i32.const 2072) (i32.const 6))",
            "",
        );
        add(&mut engine, "waves", WAVE_EVERY_120, "");
        assert_eq!(tick(&mut engine).messages, ["first", "second"]);
        let mut stopped = Vec::new();
        let mut waves = 0;
        for _ in 1..160 {
            let asked = tick(&mut engine);
            stopped.extend(errors(&asked));
            waves += asked.messages.iter().filter(|m| *m == "wave").count();
        }
        assert_eq!(stopped.len(), 1, "{stopped:?}");
        assert!(stopped[0].contains("\"first\""), "{}", stopped[0]);
        assert_eq!(waves, 1, "the director carried on past the trap");
        assert_eq!(tick(&mut engine).messages, ["second"]);
    }

    #[test]
    fn a_system_cant_act_on_itself_and_is_told_once() {
        let mut engine = engine();
        add(
            &mut engine,
            "proud",
            "(call $act_text (i32.const SAY) (i32.const 2048) (i32.const 4))
             (call $act_text (i32.const CLONE) (i32.const 0) (i32.const 0))",
            "",
        );
        let first = tick(&mut engine);
        assert!(first.clones.is_empty());
        let errors = errors(&first);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("name the actor"), "{}", errors[0]);
        assert!(tick(&mut engine).effects.is_empty(), "said once");
    }

    #[test]
    fn reopening_starts_the_systems_fresh() {
        let mut engine = engine();
        add(&mut engine, "waves", WAVE_EVERY_120, "");
        for _ in 0..10 {
            tick(&mut engine);
        }
        queue(&mut engine, &Event::Message("go".to_string()));
        let project = engine.project.clone();
        open_systems(&mut engine, &project);
        assert!(engine.systems.is_empty());
        assert!(engine.system_inbox.is_empty());
        assert_eq!(engine.system_tick, 0);
    }

    #[test]
    fn a_rust_system_compiled_from_source_runs_with_no_actor() {
        use blockloom_core::script::{
            WEB_TARGET, compile_for, target_installed, toolchain_version,
        };
        if toolchain_version().is_err() || target_installed(WEB_TARGET).is_err() {
            return;
        }
        let dir =
            std::env::temp_dir().join(format!("blockloom-rust-system-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = "assets/scripts/systems/waves.rs";
        std::fs::create_dir_all(dir.join("assets/scripts/systems")).unwrap();
        std::fs::write(
            dir.join(path),
            r#"use blockloom::*;

fn tick(game: &System, dt: f32) {
    if game.every("wave", 1.0, dt) > 0 {
        game.create_clone("Enemy");
        game.broadcast("wave");
    }
}

fn event(game: &System, event: &Event) {
    if let Event::Message(message) = event {
        match message.as_str() {
            "ping" => game.broadcast("pong"),
            "be yourself" => game.delete(""),
            _ => {}
        }
    }
}

blockloom::export_system!(tick = tick, event = event);
"#,
        )
        .unwrap();
        compile_for(&dir, path, Some(WEB_TARGET)).expect("the system compiles");

        let mut engine = engine();
        engine.project.actors.clear();
        engine.project_dir = Some(dir.clone());
        engine.project.systems = vec![list::GameSystem::new("waves", path)];
        let project = engine.project.clone();
        open_systems(&mut engine, &project);
        assert_eq!(engine.systems.len(), 1, "the built module opened");

        let mut clones = Vec::new();
        let mut messages = Vec::new();
        for _ in 0..125 {
            let asked = tick(&mut engine);
            assert!(asked.effects.is_empty(), "{:?}", asked.effects);
            clones.extend(asked.clones.into_iter().map(|(_, wanted)| wanted));
            messages.extend(asked.messages);
        }
        assert_eq!(clones, ["Enemy", "Enemy"], "a wave each second");
        assert_eq!(messages, ["wave", "wave"]);

        queue(&mut engine, &Event::Message("ping".to_string()));
        assert_eq!(tick(&mut engine).messages, ["pong"]);
        queue(&mut engine, &Event::Message("be yourself".to_string()));
        let refused = tick(&mut engine);
        assert!(refused.deleted.is_empty());
        assert!(errors(&refused)[0].contains("name the actor"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_trapped_tick_takes_back_its_variable_and_list_writes() {
        let mut engine = engine();
        engine.project.create_global("score").unwrap();
        engine.project.create_global_list("log").unwrap();
        let project = engine.project.clone();
        engine.variables.load(&project);
        engine.lists.load(&project);
        add(
            &mut engine,
            "scorer",
            "(call $act_num (i32.const SET_VAR) (i32.const 2088) (i32.const 5) (f64.const 7))
             (call $act_num (i32.const LIST_ADD) (i32.const 2096) (i32.const 3) (f64.const 1))
             (if (i32.eq (global.get $n) (i32.const 2)) (then
               (call $act_num (i32.const SET_VAR) (i32.const 2088) (i32.const 5) (f64.const 99))
               (call $act_num (i32.const LIST_ADD) (i32.const 2096) (i32.const 3) (f64.const 2))
               unreachable))",
            "",
        );
        let state = |engine: &Engine| {
            (
                engine.variables.read("", "score"),
                engine.lists.snapshot_for("")["log"].len(),
            )
        };
        assert!(tick(&mut engine).effects.is_empty());
        assert_eq!(state(&engine), (Evaluated::Number(7.0), 1));
        let trapped = tick(&mut engine);
        assert_eq!(errors(&trapped).len(), 1, "{:?}", trapped.effects);
        assert_eq!(
            state(&engine),
            (Evaluated::Number(7.0), 1),
            "the trapped tick's writes are gone"
        );
    }

    /// The research's first acceptance run: one director built from a
    /// nested helper and one scorer, in an empty scene, for 600 fixed ticks.
    /// Waves every 120 ticks from 120 give exactly five; the scorer traps on
    /// tick 40 and stops alone, keeping only its earlier writes; a scene
    /// restart starts both at zero; and editing only the helper rebuilds.
    #[test]
    fn five_waves_in_600_ticks_survive_a_trapped_scorer_and_a_helper_edit() {
        use blockloom_core::script::{
            WEB_TARGET, compile_for, target_installed, toolchain_version,
        };
        if toolchain_version().is_err() || target_installed(WEB_TARGET).is_err() {
            return;
        }
        let dir =
            std::env::temp_dir().join(format!("blockloom-wave-director-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let director = "assets/scripts/systems/director.rs";
        let scorer = "assets/scripts/systems/score.rs";
        std::fs::create_dir_all(dir.join("assets/scripts/systems")).unwrap();
        std::fs::create_dir_all(dir.join("assets/scripts/shared")).unwrap();
        let helper = |every: u32| {
            std::fs::write(
                dir.join("assets/scripts/shared/waves.rs"),
                format!(
                    "pub fn due(tick: f64) -> bool {{\n    tick > 0.0 && tick % {every}.0 == 0.0\n}}\n"
                ),
            )
            .unwrap();
        };
        helper(120);
        std::fs::write(
            dir.join(director),
            r#"use blockloom::*;

#[path = "../shared/waves.rs"]
mod waves;

fn tick(game: &System, _dt: f32) {
    let tick = game.data("tick") + 1.0;
    game.set_data("tick", tick);
    if waves::due(tick) {
        game.create_clone("Enemy");
        game.broadcast("wave");
    }
}

blockloom::export_system!(tick = tick);
"#,
        )
        .unwrap();
        std::fs::write(
            dir.join(scorer),
            r#"use blockloom::*;

fn tick(game: &System, _dt: f32) {
    let tick = game.data("tick") + 1.0;
    game.set_data("tick", tick);
    game.set_variable("score", tick);
    if tick == 40.0 {
        panic!("the scorer gave up");
    }
}

blockloom::export_system!(tick = tick);
"#,
        )
        .unwrap();
        for path in [director, scorer] {
            compile_for(&dir, path, Some(WEB_TARGET)).expect("the system compiles");
        }

        let mut engine = engine();
        engine.project.actors.clear();
        engine.project.create_global("score").unwrap();
        let project = engine.project.clone();
        engine.variables.load(&project);
        engine.project_dir = Some(dir.clone());
        engine.project.systems = vec![
            list::GameSystem::new("director", director),
            list::GameSystem::new("score", scorer),
        ];
        let run = |engine: &mut Engine, ticks: usize| {
            let project = engine.project.clone();
            open_systems(engine, &project);
            assert_eq!(engine.systems.len(), 2, "both modules opened");
            let (mut waves, mut errors_seen) = (Vec::new(), Vec::new());
            for n in 1..=ticks {
                let asked = tick(engine);
                if !asked.clones.is_empty() {
                    assert_eq!(asked.messages, ["wave"], "tick {n}");
                    waves.push(n);
                }
                errors_seen.extend(errors(&asked));
            }
            (waves, errors_seen)
        };

        let (waves, errors_seen) = run(&mut engine, 600);
        assert_eq!(waves, [120, 240, 360, 480, 600], "exactly five waves");
        assert_eq!(errors_seen.len(), 1, "one diagnostic: {errors_seen:?}");
        assert!(errors_seen[0].contains("score"), "{errors_seen:?}");
        assert_eq!(
            engine.variables.read("", "score"),
            Evaluated::Number(39.0),
            "the trapped tick's write is gone and nothing came after it"
        );

        // A scene restart opens fresh instances at tick zero.
        let (waves, _) = run(&mut engine, 120);
        assert_eq!(waves, [120]);

        // Editing only the nested helper rebuilds the director.
        helper(60);
        compile_for(&dir, director, Some(WEB_TARGET)).expect("the edit compiles");
        let (waves, _) = run(&mut engine, 120);
        assert_eq!(waves, [60, 120], "the new helper is in the build");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The companion's first demonstration: a game system, not the pet,
    /// decides when the pet appears. It brings one pet when the game wants
    /// it, never a second, and says when it leaves; the pet's own blocks
    /// then set how it moves (`wag my tail`), never its joints.
    #[test]
    fn a_companion_system_brings_one_pet_when_the_game_wants_one() {
        use blockloom_core::script::{
            WEB_TARGET, compile_for, target_installed, toolchain_version,
        };
        if toolchain_version().is_err() || target_installed(WEB_TARGET).is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("blockloom-companion-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = "assets/scripts/systems/companion.rs";
        std::fs::create_dir_all(dir.join("assets/scripts/systems")).unwrap();
        std::fs::write(
            dir.join(path),
            r#"use blockloom::*;

fn tick(game: &System, _dt: f32) {
    let wanted = game.variable("pet wanted") > 0.0;
    let out = game.data("out") > 0.0;
    if wanted && !out {
        game.create_clone("Pet");
        game.set_data("out", 1.0);
        game.broadcast("pet arrived");
    } else if !wanted && out {
        game.set_data("out", 0.0);
        game.broadcast("pet leaves");
    }
}

blockloom::export_system!(tick = tick);
"#,
        )
        .unwrap();
        compile_for(&dir, path, Some(WEB_TARGET)).expect("the system compiles");

        let mut engine = engine();
        engine.project.actors.clear();
        engine.project.create_global("pet wanted").unwrap();
        let project = engine.project.clone();
        engine.variables.load(&project);
        engine.project_dir = Some(dir.clone());
        engine.project.systems = vec![list::GameSystem::new("companion", path)];
        let project = engine.project.clone();
        open_systems(&mut engine, &project);
        assert_eq!(engine.systems.len(), 1);
        let mut seen = Vec::new();
        for n in 1..=90 {
            let wanted = (30..60).contains(&n);
            engine.variables.write(
                "",
                "pet wanted",
                Evaluated::Number(f64::from(u8::from(wanted))),
            );
            let asked = tick(&mut engine);
            assert!(errors(&asked).is_empty(), "{:?}", errors(&asked));
            if !asked.clones.is_empty() {
                seen.push((n, "clone"));
            }
            for message in &asked.messages {
                seen.push((
                    n,
                    if message == "pet arrived" {
                        "arrived"
                    } else {
                        "leaves"
                    },
                ));
            }
        }
        assert_eq!(
            seen,
            [(30, "clone"), (30, "arrived"), (60, "leaves")],
            "one pet, brought when wanted and sent off once"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every guest language's system template builds, opens as a system and
    /// runs with no actor: it broadcasts "beat" every ten seconds and asks
    /// nothing of itself. A language whose toolchain is missing is skipped,
    /// unless `BLOCKLOOM_REQUIRE_GUESTS` names it, as in the script test.
    #[cfg(feature = "components")]
    #[test]
    fn a_system_in_every_guest_language_runs_with_no_actor() {
        use blockloom_core::script::lang::{Language, build_guest};
        let required = std::env::var("BLOCKLOOM_REQUIRE_GUESTS").unwrap_or_default();
        let required: Vec<&str> = required.split(',').map(str::trim).collect();
        let languages = [
            Language::C,
            Language::Python,
            Language::TypeScript,
            Language::JavaScript,
            Language::Go,
            Language::CSharp,
            Language::Kotlin,
        ];
        for language in languages {
            let extension = language.extension();
            if let Err(missing) = language.available() {
                assert!(!required.contains(&extension), "{missing}");
                eprintln!("skipped: {missing}");
                continue;
            }
            let dir = std::env::temp_dir().join(format!(
                "blockloom-system-{extension}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            let relative = list::unused_path(&dir, "Beat Keeper", language);
            list::create_file(&dir, &relative, "Beat Keeper").unwrap();
            build_guest(&dir, &relative).unwrap_or_else(|error| {
                panic!("the {} system template builds: {error}", language.name())
            });
            let script = open_module(&dir, &relative)
                .unwrap_or_else(|error| panic!("the {} system opens: {error}", language.name()));

            let mut engine = engine();
            engine.project.actors.clear();
            engine.systems.push(RunningSystem {
                id: "beat".to_string(),
                owner: list::owner_id("beat"),
                script,
                started: false,
                stopped: false,
                warned: false,
            });
            let first = run_systems(&mut engine, 4.0, |calls| calls());
            let second = run_systems(&mut engine, 6.0, |calls| calls());
            let name = language.name();
            assert!(first.messages.is_empty(), "{name}: {:?}", first.messages);
            assert_eq!(second.messages, ["beat"], "{name}");
            assert!(errors(&first).is_empty(), "{name}: {:?}", first.effects);
            assert!(errors(&second).is_empty(), "{name}: {:?}", second.effects);
            assert!(!engine.systems[0].stopped, "{name}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

//! The WebAssembly sandbox lives in the shared script host
//! (`blockloom_script_host::sandbox`); these are the runtime's tests of it,
//! beside the engine and native loaders they compare it with.

pub use blockloom_script_host::sandbox::*;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::script::{Asked, ScriptEvent};
    use blockloom_core::scene::Axis;
    use blockloom_core::script::abi;
    use blockloom_core::sense;
    use blockloom_core::sense::{ActorSense, Sensors};
    use blockloom_core::vm::Effect;

    /// Publishes one actor the module can read, as the runtime would.
    pub(crate) fn publish_one(actor: &str) {
        let mut sensors = Sensors::default();
        sensors.actors.insert(
            actor.to_string(),
            ActorSense {
                name: "Player".to_string(),
                position: [3.0, 7.0, 0.0],
                ..Default::default()
            },
        );
        sense::publish(sensors);
    }

    /// A non-Rust script's shape: hand-written WAT standing in for whatever a
    /// TinyGo/componentize toolchain emits - the imports, memory and entry
    /// points are the contract, not the source language. `start` says hello,
    /// `tick` reads its x and steps +1 along it, `event` answers.
    fn fixture_wat() -> String {
        format!(
            r#"
(module
  (import "blockloom" "read_number" (func $rn (param i32 i32 i32) (result i32)))
  (import "blockloom" "read_text" (func $rt (param i32 i32 i32) (result i32)))
  (import "blockloom" "act" (func $act (param i32 i32 i32) (result i32)))
  (memory (export "memory") 1)
  (data (i32.const 2048) "hello from wasm")
  (data (i32.const 2064) "event heard")

  (func (export "blockloom_script_abi") (result i32) (i32.const {abi}))

  ;; Zeroes the 56-byte call struct at 1024.
  (func $clear
    (i32.store (i32.const 1024) (i32.const 0))
    (i32.store (i32.const 1028) (i32.const 0))
    (i32.store (i32.const 1032) (i32.const 0))
    (i32.store (i32.const 1036) (i32.const 0))
    (i32.store (i32.const 1040) (i32.const 0))
    (i32.store (i32.const 1044) (i32.const 0))
    (i32.store (i32.const 1048) (i32.const 0))
    (i32.store (i32.const 1052) (i32.const 0))
    (i32.store (i32.const 1056) (i32.const 0))
    (i32.store (i32.const 1060) (i32.const 0))
    (i32.store (i32.const 1064) (i32.const 0))
    (i32.store (i32.const 1068) (i32.const 0))
    (i32.store (i32.const 1072) (i32.const 0))
    (i32.store (i32.const 1076) (i32.const 0)))

  (func $say (param $ptr i32) (param $len i32)
    (call $clear)
    (i32.store (i32.const 1024) (local.get $ptr))
    (i32.store (i32.const 1028) (local.get $len))
    (drop (call $act (i32.const 0) (i32.const {say}) (i32.const 1024))))

  (func (export "blockloom_script_start") (param i32 i32)
    (call $say (i32.const 2048) (i32.const 15)))

  (func (export "blockloom_script_tick") (param i32 i32 f32)
    (call $clear)
    ;; Read this actor's x (axis 0) into the f64 at 4096.
    (f64.store (i32.const 1056) (f64.const 0))
    (i32.store (i32.const 1064) (i32.const 4096))
    (i32.store (i32.const 1068) (i32.const 8))
    (drop (call $rn (i32.const 0) (i32.const {pos}) (i32.const 1024)))
    ;; Step +1 along x: numbers [axis 0, amount 1] at 4112.
    (call $clear)
    (f64.store (i32.const 4112) (f64.const 0))
    (f64.store (i32.const 4120) (f64.const 1))
    (i32.store (i32.const 1048) (i32.const 4112))
    (i32.store (i32.const 1052) (i32.const 2))
    (drop (call $act (i32.const 0) (i32.const {mv}) (i32.const 1024))))

  (func (export "blockloom_script_event") (param i32 i32 i32 f64 f64 f64 f64)
    (call $say (i32.const 2064) (i32.const 11)))

  (func (export "blockloom_script_frame") (param i32 i32 f32))
  (func (export "blockloom_script_ui") (param i32 i32 f32))
  (func (export "blockloom_script_stop") (param i32 i32)
    (call $say (i32.const 2064) (i32.const 11)))
  (func (export "blockloom_script_destroy") (param i32 i32)
    (call $say (i32.const 2048) (i32.const 15)))
)
"#,
            abi = abi::ABI_VERSION,
            say = abi::ACT_SAY,
            pos = abi::READ_POSITION,
            mv = abi::ACT_CHANGE_POSITION,
        )
    }

    fn load_fixture() -> WasmScript {
        let bytes = wat::parse_str(fixture_wat()).expect("the fixture is valid");
        WasmScript::load_bytes(&bytes, "assets/scripts/test.wasm").expect("loads")
    }

    #[test]
    fn wasm_start_tick_and_event_drive_the_actor() {
        publish_one("a1");
        let script = load_fixture();
        assert!(!script.is_stopped());
        let mut asked = Asked::default();
        script.start("a1", &mut asked);
        assert!(
            asked.effects.iter().any(|effect| matches!(
                effect,
                Effect::Say { actor, text }
                if actor == "a1" && text == "hello from wasm"
            )),
            "{:?}",
            asked.effects
        );
        let mut asked = Asked::default();
        script.tick("a1", &mut asked, 1.0 / 60.0);
        assert!(
            asked.effects.iter().any(|effect| matches!(
                effect,
                Effect::ChangePosition { actor, axis: Axis::X, by }
                if actor == "a1" && (*by - 1.0).abs() < f32::EPSILON
            )),
            "{:?}",
            asked.effects
        );
        let mut asked = Asked::default();
        script.event(
            "a1",
            &mut asked,
            &ScriptEvent::new(abi::EVENT_MESSAGE, "hi"),
        );
        assert!(
            asked.effects.iter().any(|effect| matches!(
                effect,
                Effect::Say { text, .. } if text == "event heard"
            )),
            "{:?}",
            asked.effects
        );
        assert!(!script.is_stopped());
    }

    #[test]
    fn wasm_optional_entries_run_where_present() {
        publish_one("a1");
        let script = load_fixture();
        let mut asked = Asked::default();
        // Present but quiet: no effects, no stop.
        script.frame("a1", &mut asked, 1.0 / 60.0);
        script.ui("a1", &mut asked, 1.0 / 60.0);
        assert!(asked.effects.is_empty());
        script.stop("a1", &mut asked);
        script.destroy("a1", &mut asked);
        let said: Vec<_> = asked
            .effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Say { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(said, vec!["event heard", "hello from wasm"]);
        assert!(!script.is_stopped());
    }

    #[test]
    fn wasm_loads_the_web_build_from_the_project_folder() {
        let dir = std::env::temp_dir().join(format!("blockloom-wasm-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let relative = "assets/scripts/test.rs";
        let path = blockloom_core::script::library_path_for(
            &dir,
            relative,
            Some(blockloom_core::script::WEB_TARGET),
        );
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, wat::parse_str(fixture_wat()).unwrap()).unwrap();
        let script = WasmScript::load_file(&dir, relative).expect("loads the web build");
        publish_one("a1");
        let mut asked = Asked::default();
        script.start("a1", &mut asked);
        assert!(asked.effects.iter().any(|effect| matches!(
            effect,
            Effect::Say { text, .. } if text == "hello from wasm"
        )));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wasm_refuses_foreign_imports_and_missing_exports() {
        // Anything but the three host calls is refused, so no WASI.
        let wasi = wat::parse_str(
            r#"(module (import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32))))"#,
        )
        .unwrap();
        let error = WasmScript::load_bytes(&wasi, "wasi.wasm")
            .err()
            .expect("refused");
        assert!(error.contains("only import the three"), "{error}");
        assert!(
            WasmScript::load_bytes(b"not wasm", "x.wasm")
                .err()
                .expect("refused")
                .contains("isn't a WebAssembly")
        );
        // No entry points, no script.
        let bare = wat::parse_str(format!(
            r#"(module (memory (export "memory") 1) (func (export "blockloom_script_abi") (result i32) i32.const {}))"#,
            abi::ABI_VERSION
        ))
        .unwrap();
        assert!(
            WasmScript::load_bytes(&bare, "bare.wasm")
                .err()
                .expect("refused")
                .contains("doesn't export")
        );
        // A wrong ABI is refused like a native library's.
        let wrong = wat::parse_str(
            r#"(module (memory (export "memory") 1) (func (export "blockloom_script_abi") (result i32) i32.const 1))"#,
        )
        .unwrap();
        assert!(
            WasmScript::load_bytes(&wrong, "old.wasm")
                .err()
                .expect("refused")
                .contains("script ABI 1")
        );
    }

    #[test]
    fn wasm_runaway_is_stopped_with_a_budget_error() {
        let spinning = wat::parse_str(format!(
            r#"(module
  (import "blockloom" "read_number" (func $rn (param i32 i32 i32) (result i32)))
  (import "blockloom" "read_text" (func $rt (param i32 i32 i32) (result i32)))
  (import "blockloom" "act" (func $act (param i32 i32 i32) (result i32)))
  (memory (export "memory") 1)
  (func (export "blockloom_script_abi") (result i32) i32.const {})
  (func (export "blockloom_script_start") (param i32 i32))
  (func (export "blockloom_script_tick") (param i32 i32 f32) (loop $s (br $s)))
  (func (export "blockloom_script_event") (param i32 i32 i32 f64 f64 f64 f64))
)"#,
            abi::ABI_VERSION
        ))
        .unwrap();
        publish_one("a1");
        let script = WasmScript::load_bytes(&spinning, "spin.wasm").expect("loads");
        let mut asked = Asked::default();
        script.tick("a1", &mut asked, 1.0 / 60.0);
        assert!(script.is_stopped());
        let errors: Vec<_> = asked
            .effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Error { message, .. } => Some(message.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("10 ms of work"), "{}", errors[0]);
        // Stopped means stopped: no second error, no effects.
        let mut asked = Asked::default();
        script.tick("a1", &mut asked, 1.0 / 60.0);
        assert!(asked.effects.is_empty());
    }

    /// The browser runs a web build as its own WebAssembly, so the build's
    /// own work budget is what stops a runaway there. Run the metered module
    /// as a bare engine with no fuel of its own, the way a browser does.
    #[test]
    fn a_metered_web_build_stops_itself_once_its_budget_is_spent() {
        use wasmi::{Engine, Linker, Module, Store, Val};
        let spin = wat::parse_str(format!(
            r#"(module
  (import "blockloom" "read_number" (func $rn (param i32 i32 i32) (result i32)))
  (import "blockloom" "read_text" (func $rt (param i32 i32 i32) (result i32)))
  (import "blockloom" "act" (func $act (param i32 i32 i32) (result i32)))
  (global $sp (mut i32) (i32.const 0))
  (memory (export "memory") 1)
  (func (export "blockloom_script_abi") (result i32) i32.const {})
  (func (export "blockloom_script_start") (param i32 i32))
  (func (export "blockloom_script_tick") (param i32 i32 f32) (loop $s (br $s)))
  (func (export "blockloom_script_event") (param i32 i32 i32 f64 f64 f64 f64))
)"#,
            abi::ABI_VERSION
        ))
        .unwrap();
        let metered = blockloom_core::script::meter::instrument(&spin).unwrap();

        let engine = Engine::default();
        let module = Module::new(&engine, &metered).unwrap();
        let mut store = Store::new(&engine, ());
        let mut linker = Linker::<()>::new(&engine);
        for name in [abi::WASM_READ_NUMBER, abi::WASM_READ_TEXT, abi::WASM_ACT] {
            linker
                .func_wrap(abi::WASM_MODULE, name, |_: i32, _: i32, _: i32| -> i32 {
                    0
                })
                .unwrap();
        }
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let fuel = instance.get_global(&store, abi::WASM_FUEL).unwrap();
        assert_eq!(
            fuel.get(&store).i64(),
            Some(i64::MAX),
            "unlimited until filled"
        );
        let start = instance
            .get_typed_func::<(i32, i32), ()>(&store, "blockloom_script_start")
            .unwrap();
        let tick = instance
            .get_typed_func::<(i32, i32, f32), ()>(&store, "blockloom_script_tick")
            .unwrap();

        fuel.set(&mut store, Val::from(1_000_i64)).unwrap();
        start.call(&mut store, (0, 0)).unwrap();
        let left = fuel.get(&store).i64().unwrap();
        assert!((0..1_000).contains(&left), "start ran and paid: {left}");

        fuel.set(&mut store, Val::from(1_000_000_i64)).unwrap();
        assert!(
            tick.call(&mut store, (0, 0, 0.016)).is_err(),
            "the loop trapped"
        );
        assert!(fuel.get(&store).i64().unwrap() < 0, "and it was the budget");

        // The desktop sandbox never fills it and runs the metered build as
        // before, stopping it with its own fuel.
        publish_one("a1");
        let script = WasmScript::load_bytes(&metered, "spin.wasm").expect("loads");
        let mut asked = Asked::default();
        script.tick("a1", &mut asked, 1.0 / 60.0);
        assert!(script.is_stopped());
        assert!(asked.effects.iter().any(|effect| matches!(
            effect,
            Effect::Error { message, .. } if message.contains("10 ms of work")
        )));
    }

    /// What every `minimal` guest (Rust, C) must produce: hello and the
    /// slot/language switches on `start`, a +1 step on `tick`, an answer to
    /// an `event`, and a script that is still running afterwards.
    fn assert_minimal_guest(script: &WasmScript) {
        publish_one("a1");
        let variables = blockloom_core::vm::Variables::default();
        let lists = blockloom_core::vm::Lists::default();
        crate::script::with_script_stores(
            &variables,
            &lists,
            &blockloom_core::vm::Dicts::default(),
            || {
                let mut asked = Asked::default();
                script.start("a1", &mut asked);
                assert!(
                    asked.effects.iter().any(|effect| matches!(
                        effect,
                        Effect::Say { actor, text }
                        if actor == "a1" && text == "hello from wasm"
                    )),
                    "{:?}",
                    asked.effects
                );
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
                        Effect::SetLanguage { actor, language }
                        if actor == "a1" && language == "fr"
                    )),
                    "{:?}",
                    asked.effects
                );
                let mut asked = Asked::default();
                script.tick("a1", &mut asked, 1.0 / 60.0);
                assert!(
                    asked.effects.iter().any(|effect| matches!(
                        effect,
                        Effect::ChangePosition { actor, axis: Axis::X, by }
                        if actor == "a1" && (*by - 1.0).abs() < f32::EPSILON
                    )),
                    "{:?}",
                    asked.effects
                );
                let mut asked = Asked::default();
                script.event(
                    "a1",
                    &mut asked,
                    &ScriptEvent::new(abi::EVENT_MESSAGE, "hi"),
                );
                assert!(
                    asked.effects.iter().any(|effect| matches!(
                        effect,
                        Effect::Say { text, .. } if text == "event heard"
                    )),
                    "{:?}",
                    asked.effects
                );
                assert!(!script.is_stopped());
            },
        );
    }

    /// The C guest as a sandboxed module: one `clang --target=wasm32` run over
    /// the header binding, then the same assertions as the Rust guest. Skipped
    /// without clang and wasm-ld.
    #[test]
    fn c_guest_script_runs_in_sandbox() {
        let Some(bytes) = build_c_guest() else {
            return;
        };
        let script = WasmScript::load_bytes(&bytes, "minimal.wasm").expect("loads");
        assert_minimal_guest(&script);
    }

    /// The whole Play path for a guest language: a `.c` script in a project
    /// folder, built the way Play builds it and opened the way the runtime
    /// opens it. Skipped without clang.
    #[test]
    fn a_c_script_is_built_and_opened_the_way_play_does() {
        use blockloom_core::script::lang::{Language, build_guest};
        if Language::C.available().is_err() {
            return;
        }
        let guest =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../blockloom-script-guest");
        let dir = std::env::temp_dir().join(format!("blockloom-c-play-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let relative = "assets/scripts/walker.c";
        let source = dir.join(relative);
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::copy(guest.join("templates/minimal.c"), &source).unwrap();
        assert!(!crate::engine::ScriptBackend::is_built(&dir, relative));
        let module = match build_guest(&dir, relative) {
            Ok(module) => module,
            // No wasm backend or linker on this machine: nothing to test.
            Err(error) if error.contains("wasm-ld") || error.contains("unable to execute") => {
                let _ = std::fs::remove_dir_all(&dir);
                return;
            }
            Err(error) => panic!("the C script builds: {error}"),
        };
        assert!(module.is_file());
        assert!(crate::engine::ScriptBackend::is_built(&dir, relative));
        // Nothing changed, so the second build is the stamp saying so.
        let built = std::fs::metadata(&module).unwrap().modified().unwrap();
        build_guest(&dir, relative).expect("reuses the build");
        assert_eq!(
            std::fs::metadata(&module).unwrap().modified().unwrap(),
            built
        );
        match crate::engine::ScriptBackend::load(&dir, relative).expect("opens") {
            crate::engine::ScriptBackend::Wasm(script) => assert_minimal_guest(&script),
            _ => panic!("a guest module runs in the sandbox"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Builds `templates/minimal.c`; `None` when this machine has no wasm clang.
    fn build_c_guest() -> Option<Vec<u8>> {
        let guest =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../blockloom-script-guest");
        let dir = std::env::temp_dir().join(format!("blockloom-c-guest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let module = dir.join("minimal.wasm");
        let output = std::process::Command::new("clang")
            .args(["--target=wasm32", "-O2", "-nostdlib"])
            .args(["-Wl,--no-entry", "-Wl,--export-memory"])
            .arg("-I")
            .arg(guest.join("c"))
            .arg("-o")
            .arg(&module)
            .arg(guest.join("templates/minimal.c"))
            .output()
            .ok()?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            // No wasm backend or linker here: nothing to test, not a failure.
            if stderr.contains("unable to execute") || stderr.contains("wasm-ld") {
                return None;
            }
            panic!("the C guest builds: {stderr}");
        }
        let bytes = std::fs::read(&module).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        Some(bytes)
    }

    /// The guest crate's template as a sandboxed module: two `rustc` runs (the
    /// guest `rlib` for the wasm target, then the template as a `cdylib` over
    /// it - the documented `cargo build --target wasm32-unknown-unknown`
    /// without the cargo), then the same start/tick/event assertions the
    /// hand-written fixture holds. Skipped without a toolchain and target.
    #[test]
    fn guest_crate_script_runs_in_sandbox() {
        use blockloom_core::script::{
            WEB_TARGET, rustc_command, target_installed, toolchain_version,
        };
        if toolchain_version().is_err() || target_installed(WEB_TARGET).is_err() {
            return;
        }
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let guest = manifest.join("../blockloom-script-guest");
        let dir = std::env::temp_dir().join(format!("blockloom-guest-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rlib = dir.join("libblockloom_script_guest.rlib");
        let status = rustc_command()
            .arg("--edition")
            .arg("2024")
            .arg("--crate-type")
            .arg("rlib")
            .arg("--crate-name")
            .arg("blockloom_script_guest")
            .arg("--target")
            .arg(WEB_TARGET)
            .arg("-C")
            .arg("opt-level=2")
            .arg("-o")
            .arg(&rlib)
            .arg(guest.join("src/lib.rs"))
            .status()
            .expect("rustc runs");
        assert!(status.success(), "the guest crate builds for {WEB_TARGET}");
        let module = dir.join("minimal.wasm");
        let output = rustc_command()
            .arg("--edition")
            .arg("2024")
            .arg("--crate-type")
            .arg("cdylib")
            .arg("--crate-name")
            .arg("minimal")
            .arg("--target")
            .arg(WEB_TARGET)
            .arg("--extern")
            .arg(format!("blockloom_script_guest={}", rlib.display()))
            .arg("-C")
            .arg("opt-level=2")
            .arg("-o")
            .arg(&module)
            .arg(guest.join("templates/minimal.rs"))
            .output()
            .expect("rustc runs");
        assert!(
            output.status.success(),
            "the guest template builds: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bytes = std::fs::read(&module).unwrap();
        let script = WasmScript::load_bytes(&bytes, "minimal.wasm").expect("loads");
        assert_minimal_guest(&script);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `cargo test -p blockloom-runtime --lib script_wasm -- --ignored --nocapture wasm_tick_cost`
    /// prints per-tick costs for a wasm script next to a native one (when this
    /// machine has a toolchain), which is Phase 5's gate number.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn wasm_tick_cost() {
        use std::time::Instant;
        publish_one("a1");
        let script = load_fixture();
        // Warm the interpreter before timing it.
        let mut asked = Asked::default();
        for _ in 0..100 {
            script.tick("a1", &mut asked, 1.0 / 60.0);
        }
        let calls = 5_000u32;
        let start = Instant::now();
        for _ in 0..calls {
            script.tick("a1", &mut asked, 1.0 / 60.0);
        }
        let per_call = start.elapsed().as_nanos() as f64 / f64::from(calls);
        println!("script wasm: {per_call:.0} ns per tick (read + act)");
        if let Some(bytes) = build_c_guest() {
            let c_script = WasmScript::load_bytes(&bytes, "minimal.wasm").expect("loads");
            let mut asked = Asked::default();
            for _ in 0..100 {
                c_script.tick("a1", &mut asked, 1.0 / 60.0);
                asked.effects.clear();
            }
            let start = Instant::now();
            for _ in 0..calls {
                c_script.tick("a1", &mut asked, 1.0 / 60.0);
                asked.effects.clear();
            }
            let per_call = start.elapsed().as_nanos() as f64 / f64::from(calls);
            println!("script wasm (C guest): {per_call:.0} ns per tick (read + 2 sets + act)");
        }
        if blockloom_core::script::toolchain_version().is_err() {
            println!("script native: no toolchain, skipping");
            return;
        }
        let dir = std::env::temp_dir().join(format!("blockloom-wasm-cost-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let relative = "assets/scripts/test.rs";
        std::fs::create_dir_all(dir.join("assets/scripts")).unwrap();
        std::fs::write(
            dir.join(relative),
            "use blockloom::*;\nfn tick(me: &Actor, _dt: f32) {\n    let _ = me.position(Axis::X);\n    me.change_position(Axis::X, 1.0);\n}\nblockloom::export!(tick = tick);\n",
        )
        .unwrap();
        let built = blockloom_core::script::compile(&dir, relative).expect("compiles");
        assert!(built.is_file());
        let native = crate::script::LoadedScript::load(&dir, relative).expect("loads");
        let mut asked = Asked::default();
        for _ in 0..100 {
            native.tick("a1", &mut asked, 1.0 / 60.0);
        }
        let start = Instant::now();
        for _ in 0..calls {
            native.tick("a1", &mut asked, 1.0 / 60.0);
        }
        let native_per_call = start.elapsed().as_nanos() as f64 / f64::from(calls);
        println!("script native: {native_per_call:.0} ns per tick (read + act)");
        println!(
            "script overhead: wasm is {:.1}x native",
            per_call / native_per_call.max(1.0)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

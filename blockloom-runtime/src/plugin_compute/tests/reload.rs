//! Real portable reload through the editor channel, renderer and gpu.result.
use super::*;
use blockloom_plugin_api::compute::{BindingKind, KernelBinding, KernelSchema};
use blockloom_plugin_api::loadout::{CodeRuntime, Loadout, LoadoutPlugin, PortableLibrary};
use blockloom_plugin_api::manifest::{Capability, PortableEntry};
use blockloom_protocol::EditorMessage;
use serde_json::json;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

const PLUGIN: &str = "com.example.marker";

fn module() -> Vec<u8> {
    // Start, save and stop all ask for the same job. Only start may reach the new owner.
    let effects = json!({"effects": [
        {"effect":"gpu_buffer", "name":"out", "words":1},
        {"effect":"gpu_dispatch", "kernel":"mark", "bindings":{"out":"out"}, "groups":[1]},
        {"effect":"gpu_read", "buffer":"out", "tag":"marker", "words":1}
    ]})
    .to_string();
    wat::parse_str(format!(
        r#"
    (module
      (memory (export "memory") 2)
      (data (i32.const 0) {body})
      (global $next (mut i32) (i32.const 4096))
      (global $len (mut i32) (i32.const 0))
      (func (export "blockloom_abi") (result i32) (i32.const 1))
      (func (export "blockloom_alloc") (param $size i32) (result i32)
        (global.get $next)
        (global.set $next (i32.add (global.get $next) (local.get $size))))
      (func (export "blockloom_free") (param i32 i32))
      (func (export "blockloom_call")
          (param $op i32) (param i32) (param $arg i32) (param $size i32)
          (param $out i32) (result i32)
        ;; world.start, world.save and world.stop
        (if (i32.eq (i32.load8_u (local.get $op)) (i32.const 119))
          (then
            (global.set $len (i32.const 0))
            (i32.store offset=4 (local.get $out) (i32.const {len}))
            (return (i32.const 0))))
        ;; gpu.result: record the exact first result, flag duplicate deliveries.
        (if (i32.eq (i32.load8_u (local.get $op)) (i32.const 103))
          (then
            (if (global.get $len)
              (then
                (i32.store8 (i32.const 1024) (i32.const 48))
                (global.set $len (i32.const 1)))
              (else
                (memory.copy (i32.const 1024) (local.get $arg) (local.get $size))
                (global.set $len (local.get $size))))
            (return (i32.const 0))))
        ;; inspect
        (i32.store (local.get $out) (i32.const 1024))
        (i32.store offset=4 (local.get $out) (global.get $len))
        (i32.const 0)))
    "#,
        body = json!(effects),
        len = effects.len()
    ))
    .unwrap()
}

fn loadout(path: &Path, marker: u32) -> Loadout {
    Loadout {
        plugins: vec![LoadoutPlugin {
            id: PLUGIN.into(),
            runtime: CodeRuntime::Portable(PortableLibrary {
                path: path.to_owned(),
                hash: marker.to_string(),
                capabilities: BTreeSet::from([Capability::GpuCompute]),
                entry: PortableEntry {
                    module: "marker.wasm".into(),
                    memory_limit_mib: 2,
                    call_limit_ms: 20,
                },
            }),
            hooks: vec![],
            blocks: vec![],
            preview: false,
            nodes: vec![],
        }],
        kernels: vec![LoadoutKernel {
            plugin: PLUGIN.into(),
            source: format!(
                "@group(0) @binding(0) var<storage, read_write> result: array<u32>;
                 @compute @workgroup_size(1) fn main() {{ result[0] = {marker}u; }}"
            ),
            schema: KernelSchema {
                name: "mark".into(),
                file: "mark.wgsl".into(),
                entry: "main".into(),
                workgroup_size: [1, 1, 1],
                bindings: vec![KernelBinding {
                    name: "out".into(),
                    binding: 0,
                    kind: BindingKind::ReadWrite,
                }],
                description: String::new(),
            },
        }],
        shaders: vec![],
    }
}

fn wait_for_marker(app: &mut App, value: u32) {
    let start = Instant::now();
    let mut landed = 0;
    for _ in 0..2048 {
        app.update();
        let engine = app.world().non_send::<Engine>();
        let answer = crate::plugins::query_for_test(engine, PLUGIN, "inspect", &json!({}));
        if !answer.is_null() {
            assert_eq!(
                answer,
                json!({"tag":"marker","buffer":"out","offset":0,"values":[value]})
            );
            landed += 1;
            if landed == 4 {
                return;
            }
        }
        assert!(start.elapsed() < Duration::from_secs(20));
    }
    panic!("GPU marker {value} never reached the current portable module");
}

#[test]
#[ignore = "needs a GPU or lavapipe"]
fn portable_reload_keeps_only_current_results_with_both_render_schedules() {
    let path = std::env::temp_dir().join(format!("blockloom-marker-{}.wasm", std::process::id()));
    std::fs::File::create_new(&path)
        .unwrap()
        .write_all(&module())
        .unwrap();
    for pipelined in [false, true] {
        let mut app = rendered_app(pipelined);
        let (editor, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.plugins.loadout = loadout(&path, 11);
        engine.plugins.kernels_serial = 1;
        engine.running = true;
        crate::plugins::begin(&mut engine);
        assert_eq!(engine.plugins.gpu.len(), 3);
        app.insert_engine(engine)
            .init_resource::<crate::ui::UiManager>()
            .add_systems(Update, crate::world::pump_editor);
        wait_for_marker(&mut app, 11);

        // Put a second old job in flight and reload before its next feed.
        crate::plugins::scene_changed(&mut app.world_mut().non_send_mut::<Engine>());
        app.update();
        editor
            .send(EditorMessage::Plugins {
                loadout: loadout(&path, 22),
            })
            .unwrap();
        wait_for_marker(&mut app, 22);

        // Reuse the tag and buffer across a scene reset with a ready old report.
        let link = app.world().resource::<ComputeLink>();
        link.0.lock().unwrap().reports.push(read(PLUGIN));
        crate::plugins::scene_changed(&mut app.world_mut().non_send_mut::<Engine>());
        wait_for_marker(&mut app, 22);
        crate::plugins::end(&mut app.world_mut().non_send_mut::<Engine>());
    }
    std::fs::remove_file(path).unwrap();
}

//! Native window probe driven by scripts/presentation.py on a private display.

use super::*;
use bevy::diagnostic::DiagnosticsStore;
use bevy::render::pipelined_rendering::PipelinedRenderingPlugin;
use bevy::render::{
    Extract, ExtractSchedule, Render, RenderApp, RenderSystems, renderer::RenderAdapterInfo,
};
use bevy::window::PresentMode;
use blockloom_core::blocks::{Instruction, InstructionKind as K, Strand};
use blockloom_core::value::Value;
use blockloom_protocol::EditorMessage;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

// The observer timestamps input and compositor reads on this same clock.
pub(crate) fn now() -> i64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts is writable for the duration of the call.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) },
        0
    );
    ts.tv_sec as i64 * 1_000_000_000 + ts.tv_nsec as i64
}

#[derive(Resource, Clone, Copy, Default)]
struct Frame(u64);

#[derive(Resource)]
struct Probe {
    runner: String,
    start: Instant,
    ready: usize,
}

fn keyboard(
    mut frame: ResMut<Frame>,
    keys: Res<ButtonInput<KeyCode>>,
    mut exit: MessageWriter<AppExit>,
) {
    frame.0 += 1;
    for (key, name) in [
        (KeyCode::KeyA, "a"),
        (KeyCode::KeyD, "d"),
        (KeyCode::Space, "space"),
    ] {
        if keys.just_pressed(key) {
            eprintln!("092 key {} {} {name}", frame.0, now());
        }
    }
    if keys.just_pressed(KeyCode::Escape) {
        exit.write(AppExit::Success);
    }
}

fn draw(
    engine: NonSend<Engine>,
    mut probe: ResMut<Probe>,
    frame: Res<Frame>,
    transforms: Query<&Transform>,
    link: Option<Res<Following>>,
    gpu: Res<DiagnosticsStore>,
) {
    assert!(
        probe.start.elapsed().as_secs() < 600,
        "desktop probe timed out"
    );
    if !engine.running
        || engine.rebuild
        || link
            .as_ref()
            .is_some_and(|l| l.prediction.predicted() != Some(&probe.runner))
    {
        return;
    }
    let Some(&entity) = engine.entities.get(&probe.runner) else {
        return;
    };
    let Ok(transform) = transforms.get(entity) else {
        return;
    };
    let p = transform.translation;
    let ms = gpu
        .get(&crate::gpu::FRAME_GPU)
        .and_then(|d| d.value())
        .unwrap_or(-1.);
    eprintln!("092 draw {} {} {} {} {ms}", frame.0, now(), p.x, p.y);
    probe.ready += 1;
    if probe.ready == 90 {
        eprintln!("092 ready");
    }
}

fn extract(mut commands: Commands, frame: Extract<Res<Frame>>) {
    commands.insert_resource(**frame);
}

fn submitted(frame: Res<Frame>, adapter: Res<RenderAdapterInfo>) {
    if frame.0 == 2 {
        eprintln!(
            "092 adapter {:?} {:?} {}",
            adapter.backend, adapter.device_type, adapter.name
        );
    }
    eprintln!("092 submit {} {}", frame.0, now());
}

fn moving_deck(project: &mut Project) {
    let deck = project
        .actors
        .iter_mut()
        .find(|a| a.name == "Ledge")
        .unwrap();
    let u = f64::from(Mode::TwoD.units_per_metre());
    let glide = |x| {
        Instruction::new(K::Glide {
            seconds: Value::number(2.),
            x: Value::number(x * u),
            y: Value::number(-0.5 * u),
            z: Value::number(0.),
            easing: Default::default(),
        })
    };
    deck.graph.push_strand(Strand::with_instructions(
        0,
        0,
        vec![
            Instruction::new(K::WhenStarted),
            Instruction::new(K::Forever {
                body: [glide(-9.), glide(-10.)].into_iter().collect(),
            }),
        ],
    ));
}

fn join(
    app: &mut App,
    project: Project,
    rtt: u64,
    loss: f64,
    stop: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        crate::bridge::mark_server_thread();
        let (mut host, _editor, target) =
            open_host_with(&project, Impairment::one_way(rtt, loss, 1));
        tx.send(target).unwrap();
        let mut next = Instant::now();
        let mut steps = 0;
        while !stop.load(Ordering::Relaxed) {
            host.update();
            steps += 1;
            if steps % 30 == 0
                && let Some((peer, _)) = link(&host).seats().first()
                && let Some(stats) = link(&host).peer_stats(*peer)
            {
                eprintln!("092 rtt {} {}", now(), stats.rtt_ms);
            }
            next += Duration::from_secs_f64(1. / 60.);
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
            next = next.max(Instant::now());
        }
    });
    let remote = RemoteServer::connect_with(
        &rx.recv().unwrap(),
        ClientOptions {
            impairment: Impairment::one_way(rtt, loss, 2),
            ..default()
        },
    )
    .unwrap();
    crate::server::follow(app, remote);
    thread
}

#[test]
#[ignore = "run scripts/presentation.py on Linux with Vulkan and Sway"]
fn desktop_presentation() {
    let Ok(route) = std::env::var("BLOCKLOOM_PRESENT_ROUTE") else {
        return;
    };
    blockloom_core::init();
    let network = route_settings(&route);
    let mode = Mode::TwoD;
    let (project, runner) = fixture(network.is_some());
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(EditorMessage::Load {
        project: Box::new(project.clone()),
        dir: None,
    })
    .unwrap();
    tx.send(EditorMessage::Start).unwrap();
    let mut engine = Engine::new(rx, mode);
    engine.link = Some(tx);
    let mut app = App::new();
    let mut vulkan = bevy::render::renderer::raw_vulkan_init::RawVulkanInitSettings::default();
    crate::display::add_vulkan_extensions(&mut vulkan);
    let present_mode = match std::env::var("BLOCKLOOM_PRESENT_MODE").unwrap().as_str() {
        "fifo" => PresentMode::Fifo,
        "mailbox" => PresentMode::Mailbox,
        "immediate" => PresentMode::Immediate,
        mode => panic!("unknown presentation mode {mode}"),
    };
    let latency = std::env::var("BLOCKLOOM_PRESENT_LATENCY")
        .unwrap()
        .parse::<std::num::NonZeroU32>()
        .unwrap();
    let mut plugins = DefaultPlugins
        .set(bevy::winit::WinitPlugin {
            run_on_any_thread: true,
        })
        .set(WindowPlugin {
            primary_window: Some(Window {
                title: "Blockloom study 092".into(),
                present_mode,
                desired_maximum_frame_latency: Some(latency),
                resolution: (960, 540).into(),
                ..default()
            }),
            ..default()
        })
        .set(crate::asset_plugin());
    if std::env::var("BLOCKLOOM_PRESENT_PIPELINE").unwrap() == "off" {
        plugins = plugins.disable::<PipelinedRenderingPlugin>();
    }
    app.insert_resource(vulkan).add_plugins(plugins);
    let pipeline = if app.is_plugin_added::<PipelinedRenderingPlugin>() {
        "on"
    } else {
        "off"
    };
    eprintln!("092 config {present_mode:?} {latency} {pipeline}");
    app.insert_resource(crate::hdr::HdrPolicy {
        allow: false,
        windowed: true,
    });
    crate::add_world(&mut app, mode, engine);
    observe(&mut app, project, runner, network);
    app.add_systems(PreUpdate, keyboard.after(bevy::input::InputSystems));
    let status = app.run();
    assert_eq!(status, AppExit::Success);
}

fn route_settings(route: &str) -> Option<(u64, f64)> {
    let network = match route {
        "direct" | "solo" => None,
        "lan" => Some((0, 0.)),
        "shaped" => Some((50, 0.)),
        "loss" => Some((100, 0.05)),
        _ => panic!("unknown route {route}"),
    };
    assert_eq!(crate::server::integrated(), route == "solo");
    network
}

fn fixture(lan: bool) -> (Project, String) {
    let mode = Mode::TwoD;
    let (mut project, runner) = course(mode, u8::from(lan));
    let actor = project.active_scene_mut().actor_mut(&runner).unwrap();
    let Visual::Rect { size, .. } = actor.visual().unwrap() else {
        unreachable!()
    };
    actor.components.set_visual(Visual::Rect {
        color: "#ff0080".into(),
        size: *size,
    });
    if std::env::var_os("BLOCKLOOM_PRESENT_DECK").is_some() {
        moving_deck(&mut project);
    }
    (project, runner)
}

struct Host(Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>);

impl Drop for Host {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
        self.1.take().unwrap().join().unwrap();
    }
}

fn observe(app: &mut App, project: Project, runner: String, network: Option<(u64, f64)>) {
    let stop = Arc::new(AtomicBool::new(false));
    let host = network.map(|(rtt, loss)| join(app, project, rtt, loss, stop.clone()));
    if let Some(thread) = host {
        app.insert_non_send(Host(stop, Some(thread)));
    }
    app.init_resource::<Frame>()
        .insert_resource(Probe {
            runner,
            start: Instant::now(),
            ready: 0,
        })
        .add_systems(Last, draw);
    app.sub_app_mut(RenderApp)
        .add_systems(ExtractSchedule, extract)
        .add_systems(Render, submitted.in_set(RenderSystems::Cleanup));
}

// Only the ignored editor child sets this, on the thread building its world.
thread_local! {
    static EDITOR: std::cell::RefCell<Option<Project>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn observe_editor(app: &mut App) {
    let Some(project) = EDITOR.take() else { return };
    let runner = project
        .actors
        .iter()
        .find(|a| a.name == "Runner")
        .unwrap()
        .id
        .clone();
    let network = route_settings(&std::env::var("BLOCKLOOM_PRESENT_ROUTE").unwrap());
    observe(app, project, runner, network);
    app.add_systems(Update, keyboard.after(crate::preview::drain_preview_inputs));
}

#[test]
#[ignore = "run scripts/presentation.py --editor on a private Linux display"]
fn editor_presentation() {
    use blockloom_core::project::{read_project_dir, save_project};
    let Some(path) = std::env::var_os("BLOCKLOOM_PRESENT_PROJECT") else {
        return;
    };
    let dir = std::path::Path::new(&path);
    blockloom_core::init();
    let route = std::env::var("BLOCKLOOM_PRESENT_ROUTE").unwrap();
    if !dir.exists() {
        let (project, _) = fixture(route_settings(&route).is_some());
        std::fs::create_dir(dir).unwrap();
        save_project(&project, dir).unwrap();
        return;
    }
    EDITOR.set(Some(read_project_dir(dir).unwrap()));
    // Keep libtest's header separate from protocol lines on stdout.
    println!();
    if let Ok(fd) = std::env::var("BLOCKLOOM_PRESENT_FD") {
        eprintln!("092 editor native");
        crate::embed::run_child(fd.parse().unwrap(), Mode::TwoD);
    } else {
        eprintln!("092 editor mjpeg");
        crate::preview::run_offscreen(Mode::TwoD, Engine::new(crate::bridge::listen(), Mode::TwoD));
    }
}

//! Blockloom's game world.
//!
//! A Bevy app that renders one project and runs its blocks. It runs either as
//! its own process, talking to the editor over its pipes (see
//! `blockloom-protocol`), or on a thread inside the editor (see [`embed`]),
//! rendering offscreen into images the editor's Game view shows. Both
//! dimensions' pipelines register at launch and the live `Dimension` follows
//! the active scene, so a project or scene switch across dimensions swaps
//! live under the next rebuild.
//!
//! The same binary is what a built game ships: with a pack beside it (see
//! `blockloom_core::pack`) it loads that instead of waiting for an editor,
//! takes its dimension from the document, and presses its own green flag.
//! `player::Launch` is the whole of the difference.
//!

#![cfg_attr(test, allow(clippy::field_reassign_with_default))]
// A Bevy system declares every query and resource it touches as an argument, so
// the usual argument-count limit doesn't apply here.
#![allow(clippy::too_many_arguments)]
#![allow(clippy::chunks_exact_to_as_chunks)]
// Bevy system queries and params are long by nature.
#![allow(clippy::type_complexity)]

#[cfg(all(
    feature = "plugins",
    not(any(target_arch = "wasm32", target_os = "android"))
))]
mod adapter_check;
mod ai;
#[cfg(target_os = "android")]
pub mod android;
mod anim2d;
mod anim_layers;
pub mod api;
mod atmosphere;
mod attached;
mod batching;
mod beams;
mod bounce_gpu;
mod bridge;
mod camera2d;
mod capture;
mod catchup;
#[cfg(all(test, not(any(target_arch = "wasm32", target_os = "android"))))]
mod checkpoint_baseline;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
mod checkpoint_bridge;
mod cinematic;
mod cloth;
mod cloud_layers;
mod clouds;
#[cfg(all(feature = "multiplayer", target_os = "linux", target_arch = "x86_64"))]
mod cohort;
mod constraints;
mod contacts;
mod controller;
pub mod corridors;
mod culling;
mod decals;
mod decals_deferred;
mod dense;
mod destruction;
mod dim2;
mod dim3;
mod director;
mod display;
mod doorways;
mod doorways3;
mod dynamic_bounce;
mod edit;
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub mod embed;
mod encounters;
mod engine;
mod environment;
mod finish;
mod fog;
mod fx;
mod gpu;
mod grab;
mod hdr;
mod hearing;
mod holds;
mod ik3d;
mod indirect;
mod input_caret;
mod lan;
#[cfg(all(
    feature = "dedicated",
    not(any(target_arch = "wasm32", target_os = "android"))
))]
pub use lan::dedicated::DedicatedServer;
mod light2d;
mod light_probes;
mod lightning;
mod lights;
mod living;
mod logic;
mod luminance;
pub mod machines;
mod materials;
mod matter;
mod model;
pub mod module;
mod moisture;
mod motor;
mod player_camera;
mod post2d;
mod wind;
// Plumbing the Phase 5 passes build on; nothing reads most of it yet.
mod floaters;
#[cfg(feature = "plugins")]
mod mesh_installation;
mod onion;
mod overlay;
mod panels;
#[allow(dead_code)]
mod passes;
mod pbr_patch;
mod performance;
mod physics_debug;
mod physics_install;
mod pilot;
pub mod player;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub mod playtest;
mod plugin_arrays;
#[cfg(feature = "plugins")]
mod plugin_compute;
mod plugin_joints;
#[cfg(feature = "plugins")]
mod plugin_lod;
mod plugin_meshes;
mod plugin_quads;
#[cfg(feature = "plugins")]
mod plugin_services;
mod plugins;
mod post;
mod predict;
mod preview;
mod probes;
mod profile;
mod quality;
mod queries;
mod ragdoll;
mod ray_tracing;
mod record;
mod routes;
mod scene_gizmos;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
mod score;
#[cfg(any(target_arch = "wasm32", target_os = "android"))]
mod score {
    #[derive(Default)]
    pub(crate) struct ScoreState;
}
mod screenfx;
mod script;
#[cfg(all(
    feature = "components",
    not(any(target_arch = "wasm32", target_os = "android"))
))]
pub(crate) mod script_component;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod script_wasm;
mod server;
mod shadows;
mod simulation;
mod sky;
#[cfg(feature = "ray_tracing")]
mod solari_patch;
mod sound;
mod sound_fx;
mod space;
mod sprites;
mod ssr;
mod streaming;
pub(crate) mod systems;
mod terrain;
mod tiles;
mod touch_controls;
#[cfg(feature = "ray_tracing")]
mod traced;
mod transition;
mod ui;
mod ui_access;
mod ui_core;
mod ui_design;
#[cfg(test)]
mod ui_parity;
mod ui_systems;
mod verbs;
mod vfx;
mod visual_simulation;
mod volume_heat;
mod volumes;
#[cfg_attr(
    not(headset),
    // Only a player that can draw to a headset uses all of it.
    allow(dead_code)
)]
mod vr_player;
mod vr_seen;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub mod walkthrough;
mod watched;
mod water;
mod weather2d;
#[cfg(target_arch = "wasm32")]
pub mod web;
#[cfg(target_arch = "wasm32")]
mod web_rays;
#[cfg(target_arch = "wasm32")]
mod web_server;
/// For a project runtime's own wasm exports.
#[cfg(target_arch = "wasm32")]
pub use wasm_bindgen;
mod workbench;
mod world;
mod worldgen;
#[cfg_attr(
    not(headset),
    // Only a player that can draw to a headset uses all of it.
    allow(dead_code)
)]
mod xr;

use bevy::asset::{AssetPlugin, UnapprovedPathMode};
use bevy::prelude::*;
use bevy::render::diagnostic::{MeshAllocatorDiagnosticPlugin, RenderDiagnosticsPlugin};
use bevy::window::WindowResolution;
use blockloom_core::scene::Mode;
use blockloom_plugin_api::schema::Stage;
use blockloom_protocol::{GAME_SIZE, PROTOCOL_VERSION, RuntimeMessage};
use engine::Dimension;
use player::Launch;
use simulation::SimStep;

/// True while the live world is 2D: what gates the 2D simulation chain when
/// both dimensions' pipelines are registered for live cross-dimension switches.
fn is_2d(dimension: Res<Dimension>) -> bool {
    dimension.0 == Mode::TwoD
}

/// True while the live world is 3D.
fn is_3d(dimension: Res<Dimension>) -> bool {
    dimension.0 == Mode::ThreeD
}

/// Rebuild gating for the unified world: 3D rebuilds at once, 2D waits for
/// the sprite shader bindings, mirroring the old per-dimension behavior.
fn rebuild_ready(
    dimension: Res<Dimension>,
    ready: Local<bool>,
    shaders: Res<Assets<bevy::shader::Shader>>,
) -> bool {
    if dimension.0 == Mode::ThreeD {
        return true;
    }
    dim2::sprite_shaders_ready(ready, shaders)
}

/// Runs the world as its own process: the editor's child, or a built game.
pub fn run_process() {
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    if std::env::args()
        .nth(1)
        .is_some_and(|s| s.starts_with("--checkpoint-"))
    {
        blockloom_core::init();
        let args: Vec<String> = std::env::args().skip(1).collect();
        let result = match args[0].as_str() {
            "--checkpoint-bridge" => checkpoint_bridge::launch::sample(&args[1..], false),
            "--checkpoint-supply" => checkpoint_bridge::launch::sample(&args[1..], true),
            "--checkpoint-check" if args.len() == 2 => {
                blockloom_core::pack::checkpoint_receipt(std::path::Path::new(&args[1]))
                    .map(|r| println!("{r}"))
            }
            "--checkpoint-preview" => checkpoint_bridge::launch::preview(&args[1..]),
            _ => Err("Unknown room mode: check the checkpoint player arguments".into()),
        };
        if let Err(error) = result {
            if args[0] == "--checkpoint-preview" {
                let message = blockloom_protocol::RuntimeMessage::Error {
                    actor: String::new(),
                    message: error.clone(),
                };
                println!("{}", serde_json::to_string(&message).unwrap());
            }
            player::fatal(&error);
        }
        return;
    }
    if std::env::args()
        .nth(1)
        .is_some_and(|a| a.starts_with("--cohort-"))
    {
        #[cfg(all(feature = "multiplayer", target_os = "linux", target_arch = "x86_64"))]
        {
            blockloom_core::init();
            if let Err(reason) = cohort::run(&std::env::args().skip(1).collect::<Vec<_>>()) {
                player::fatal(&reason);
            }
            return;
        }
        #[cfg(not(all(feature = "multiplayer", target_os = "linux", target_arch = "x86_64")))]
        player::fatal("Unsupported match player: use the Linux x64 build with multiplayer");
    }
    // The binary never runs on a phone - the APK loads the library - but a
    // stray execution should still boot the game rather than wait on stdin.
    #[cfg(target_os = "android")]
    run_android();
    // Before the pack is read: a saved document names Blockloom's own
    // reporter blocks, which have to be registered to evaluate.
    #[cfg(not(target_os = "android"))]
    {
        #[cfg(not(target_arch = "wasm32"))]
        if std::env::args().skip(1).any(|arg| arg == "--dedicated") {
            #[cfg(feature = "multiplayer")]
            {
                blockloom_core::init();
                if let Err(error) =
                    lan::plugin_server::run(&std::env::args().skip(1).collect::<Vec<_>>())
                {
                    player::fatal(&error);
                }
                return;
            }
            #[cfg(not(feature = "multiplayer"))]
            player::fatal(
                "Dedicated hosting unavailable: rebuild the native player with multiplayer",
            );
        }
        #[cfg(all(
            feature = "multiplayer",
            not(target_arch = "wasm32"),
            not(target_os = "android")
        ))]
        {
            let args: Vec<_> = std::env::args().collect();
            if args
                .iter()
                .any(|arg| matches!(arg.as_str(), "--join" | "--join-file"))
            {
                blockloom_core::init();
                match lan::remote::launch(&args) {
                    Ok(Some(launch)) => run_launch(launch),
                    Ok(None) => (),
                    Err(error) => player::fatal(&error),
                }
                return;
            }
        }
        blockloom_core::init();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let args: Vec<String> = std::env::args().collect();
            #[cfg(feature = "plugins")]
            if args.get(1).is_some_and(|a| a == "--test")
                && args.get(2).is_some_and(|a| a == "--check-adapter")
            {
                adapter_check::run();
                return;
            }
            #[cfg(not(target_os = "android"))]
            if args.get(1).is_some_and(|a| a == "--try-machine") {
                std::process::exit(machines::trial::main(&args));
            }
            #[cfg(not(target_os = "android"))]
            if args.get(1).is_some_and(|a| a == "--try-walk") {
                std::process::exit(walkthrough::main(&args));
            }
            #[cfg(not(target_os = "android"))]
            if args.get(1).is_some_and(|a| a == "--try-creature") {
                std::process::exit(living::bodies::trial::main(&args));
            }
            #[cfg(not(target_os = "android"))]
            if args.get(1).is_some_and(|a| a == "--try-detail") {
                std::process::exit(dense::trial::main(&args));
            }
            if args.iter().any(|a| a == "--test") {
                std::process::exit(playtest::main(&args));
            }
        }
        #[cfg(target_os = "linux")]
        if let Some((fd, mode)) = player::view_child(std::env::args().skip(1)) {
            blockloom_core::crash::install("runtime");
            embed::run_child(fd, mode);
            return;
        }
        let launch = Launch::from_args(std::env::args().skip(1));
        // Only the editor's own runtime reports; a built game's players aren't ours.
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(launch, Launch::Editor { .. }) {
            blockloom_core::crash::install("runtime");
        }
        run_launch(launch);
    }
}

/// Boots the shipped game on Android: the pack comes from the APK's assets,
/// and the world presses its own green flag like every other player build.
/// Called from the `bevy_main` entry, never from the binary.
#[cfg(target_os = "android")]
pub fn run_android() {
    // Android can start the replacement before destroying the old activity.
    // Winit only allows one event loop per process.
    static ENTERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if ENTERED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        // SAFETY: exit the process without running native destructors while
        // the old game's threads are still calling into those libraries.
        unsafe { libc::_exit(0) }
    }
    crate::android::install_panic_hook();
    // Forwards `log` records (wgpu, driver notes) into Bevy's tracing so
    // they reach logcat. Without this they vanish on device, including
    // the descriptor-allocator diagnostics.
    let _ = tracing_log::LogTracer::init();
    blockloom_core::init();
    match crate::android::load_pack() {
        Ok(pack) => {
            run_launch(Launch::from_android(pack));
            // The activity is gone when the app returns (back button, quit).
            // Die with it so the next launch forks fresh rather than
            // hitting the guard above and flashing out.
            std::process::exit(0);
        }
        Err(message) => {
            eprintln!("blockloom: {message}");
            std::process::exit(1);
        }
    }
}

fn run_launch(launch: Launch) {
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    if let Launch::Player { pack, dir } = &launch
        && pack.project.checkpoint.is_some()
    {
        if let Err(error) = checkpoint_bridge::launch::exported(
            &pack.project,
            dir,
            &std::env::args().skip(1).collect::<Vec<_>>(),
        ) {
            player::fatal(&error);
        }
        return;
    }
    let mode = launch.mode();
    #[cfg(not(target_arch = "wasm32"))]
    if matches!(launch, Launch::Editor { .. })
        && std::env::args().any(|arg| arg == "--offscreen-preview")
    {
        preview::run_offscreen(mode, launch.into_engine());
        return;
    }
    let title = launch.title();
    let refused = launch.asks_for_headset().then(|| xr::refusal(mode));
    if let Some(Some(why)) = refused {
        eprintln!("blockloom: {why}");
    }
    let wants_xr = refused == Some(None);

    let mut app = App::new();
    // DLSS needs its project id before `DefaultPlugins` (which holds
    // `DlssInitPlugin` when the `dlss` feature is on). One id for all of
    // Blockloom; generate a fresh one per fork, never copy Bevy's example.
    #[cfg(all(feature = "dlss", not(target_arch = "wasm32")))]
    app.insert_resource(bevy::anti_alias::dlss::DlssProjectId(
        bevy::asset::uuid::uuid!("259f6fa9-7a86-42c3-a74a-91643c0b9c7b"),
    ));
    #[cfg(target_os = "linux")]
    {
        let mut vulkan = bevy::render::renderer::raw_vulkan_init::RawVulkanInitSettings::default();
        display::add_vulkan_extensions(&mut vulkan);
        app.insert_resource(vulkan);
    }
    worldgen::add_source(&mut app);
    let plugins = DefaultPlugins
        .set(WindowPlugin {
            primary_window: Some(Window {
                title: title.clone(),
                resolution: WindowResolution::new(GAME_SIZE.0, GAME_SIZE.1),
                ..default()
            }),
            ..default()
        })
        .set(asset_plugin());
    #[cfg(openxr)]
    if wants_xr && matches!(&launch, Launch::Android { pack } if pack.project.android.room_surfaces)
    {
        app.insert_resource(api::xr::RoomSurfacesEnabled(()));
    }
    let headset = xr::add_plugins(&mut app, plugins, &title, wants_xr);
    if let Some(refused) = refused {
        let problem = refused.or((!headset).then_some(xr::NO_ANSWER));
        app.insert_resource(xr::Answer(problem.map(str::to_owned)));
    }
    // A headset takes SDR, so its window doesn't switch to HDR either.
    let hdr = hdr::HdrPolicy {
        allow: launch.allows_hdr(),
        windowed: !headset,
    };
    // Before the world, so `hdr::register` keeps it; the display half takes
    // the window's surface over when it offers HDR.
    app.insert_resource(hdr);
    add_world(&mut app, mode, launch.into_engine());
    if hdr.allow && hdr.windowed {
        display::register(&mut app);
    }
    xr::register(&mut app);
    #[cfg(target_os = "android")]
    crate::android::register(&mut app);
    app.run();
}

/// Project assets live in the project's own folder, anywhere on disk, and
/// are handed to the asset server as absolute paths. Those are unapproved
/// by default in Bevy 0.19 (`Forbid`), which fails the load and leaves a
/// white sprite - so allow them here. The files are the user's own. On
/// Android the default reader is already the APK asset manager, which serves
/// the staged game folder without any override here.
pub(crate) fn asset_plugin() -> AssetPlugin {
    AssetPlugin {
        unapproved_path_mode: UnapprovedPathMode::Allow,
        // A browser reads game files by their path in the game folder (see
        // `web`), and a build ships no `.meta` files to ask for.
        #[cfg(target_arch = "wasm32")]
        file_path: String::new(),
        #[cfg(target_arch = "wasm32")]
        meta_check: bevy::asset::AssetMetaCheck::Never,
        ..default()
    }
}

/// Everything past the platform plugins: the world's resources, physics and
/// schedules, the same whether it has a window or an embedded view.
pub(crate) fn add_world(app: &mut App, mode: Mode, mut engine: engine::Engine) {
    engine.prewarm = true;
    // Before Bevy's own: a refused HDR surface configure degrades to SDR
    // in the surface code, so it must not quit the run like other errors.
    display::install_render_error_handler(app);
    // Timers and draw statistics around every pass cost a game that shows
    // them to no one.
    if profile::passes_wanted() {
        app.add_plugins((RenderDiagnosticsPlugin, MeshAllocatorDiagnosticPlugin));
    }
    if let Some(mut profiler) = profile::Profiler::from_env() {
        profile::uploads::install(app, &mut profiler);
        app.insert_resource(profiler)
            .init_resource::<visual_simulation::Trace>()
            .add_systems(
                Last,
                profile::sample.after(performance::publish_update_split),
            );
    }
    // The simulation first: its resources and the engine, which the
    // presentation systems below reach as a `NonSend` too.
    let rate = engine.project.world.fixed_rate;
    simulation::add_simulation(app, mode, engine);
    hearing::register_presentation(app);
    server::register_client(app);
    // This world's frames latch player 1's presses.
    app.insert_resource(motor::FrameLatch);
    #[cfg(all(
        feature = "multiplayer",
        not(target_arch = "wasm32"),
        not(target_os = "android")
    ))]
    let joined = match lan::remote::join_target() {
        Some(target) => match lan::remote::RemoteServer::connect(target) {
            Ok(remote) => {
                server::follow(app, remote);
                true
            }
            Err(error) => player::fatal(&format!("Couldn't join the LAN game: {error}")),
        },
        None => false,
    };
    #[cfg(not(all(
        feature = "multiplayer",
        not(target_arch = "wasm32"),
        not(target_os = "android")
    )))]
    #[cfg_attr(target_arch = "wasm32", allow(unused_variables))]
    let joined = false;
    #[cfg(target_arch = "wasm32")]
    if server::integrated() {
        server::follow(app, web_server::WorkerServer::start(mode, rate));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if !joined && server::integrated() {
        server::follow(app, server::IntegratedServer::spawn(mode, rate));
    }
    app.insert_resource(ClearColor(Color::srgb(0.11, 0.14, 0.19)))
        .init_resource::<ui::UiManager>()
        .init_resource::<ui_design::DesignSession>()
        .init_resource::<ui::DeviceInsets>()
        .init_resource::<sound::SoundState>()
        .init_resource::<fx::FxCache>()
        .init_resource::<performance::RenderCache>()
        .init_resource::<performance::GameViewTargetBytes>()
        .init_resource::<preview::PreviewState>()
        .init_resource::<preview::PreviewPointer>()
        .init_resource::<preview::PreviewButtons>()
        .init_resource::<preview::PreviewKeys>()
        .init_resource::<preview::PreviewTouches>();
    environment::register(app);
    volumes::register(app);
    volume_heat::register(app);
    streaming::register(app);
    gpu::register(app);
    indirect::register(app);
    quality::register(app);
    panels::register(app);
    grab::register(app);
    vr_seen::register(app);
    // Custom shader materials plus the tilemap material. Every dimension
    // registers all three, so systems can take their asset stores
    // unconditionally; an unused plugin costs nothing at runtime.
    materials::register(app);
    plugin_meshes::handoff::register(app);
    light2d::register(app);
    camera2d::register(app);
    post2d::register(app);
    sprites::register(app);
    app.init_resource::<anim2d::RigCache>()
        .init_resource::<plugin_meshes::PluginMeshes>()
        .add_systems(Update, plugin_meshes::sync.run_if(is_3d))
        .add_systems(
            FixedUpdate,
            plugin_meshes::apply_poses
                .run_if(is_3d)
                .after(simulation::SimStep::PluginFixed)
                .before(simulation::SimStep::Common),
        )
        .add_systems(
            PostUpdate,
            plugin_meshes::crossfade
                .after(bevy::transform::TransformSystems::Propagate)
                .before(bevy::camera::visibility::VisibilitySystems::CheckVisibility)
                .run_if(is_3d),
        );
    #[cfg(feature = "plugins")]
    app.add_systems(PostUpdate, plugin_meshes::publish_poses.run_if(is_3d));
    // Model IK goes over the animated pose, before it propagates.
    app.add_systems(
        PostUpdate,
        (ragdoll::pose_ragdolls, ik3d::solve_ik)
            .chain()
            .run_if(is_3d)
            .after(bevy::app::AnimationSystems)
            .before(bevy::transform::TransformSystems::Propagate),
    );
    #[cfg(feature = "plugins")]
    plugin_compute::register(app);
    visual_simulation::register(app);
    #[cfg(feature = "plugins")]
    plugin_lod::register(app);
    plugin_quads::register(app);
    plugin_arrays::register(app);
    passes::register(app);
    hdr::register(app);
    luminance::register(app);
    post::register(app);
    ssr::register(app);
    capture::register(app);
    // Ray tracing is 3D only, but registers always so a live switch into
    // 3D finds it; its systems no-op in 2D.
    ray_tracing::register(app, Mode::ThreeD);
    lightning::register(app);
    decals::register(app);
    destruction::register(app);
    director::register(app);
    cinematic::register(app);
    module::AddModule::add_module(app, wind::WindModule);
    vfx::register(app, mode);
    water::register(app, mode);
    corridors::register_presentation(app);
    moisture::register(app);
    edit::configure(app);
    workbench::register_presentation(app);
    api::build_engine_modules(app);
    app.add_systems(
        Startup,
        (announce_ready, xr::announce).run_if(bridge::editor_attached),
    );
    // Split each frame into fixed-step sim versus the rest, for the profiler.
    app.init_resource::<performance::SimSplit>()
        .add_systems(FixedFirst, performance::mark_step_start)
        .add_systems(FixedLast, performance::mark_step_end);
    // Plugin hooks that follow a frame rather than a fixed step.
    app.add_systems(
        PostUpdate,
        plugins::stage(Stage::RenderExtraction)
            .before(bevy::transform::TransformSystems::Propagate),
    );
    app.init_resource::<performance::LoopPace>()
        .init_resource::<performance::UpdateSplit>()
        .add_systems(First, performance::mark_main_start)
        .add_systems(
            PostUpdate,
            performance::mark_post_start.before(bevy::transform::TransformSystems::Propagate),
        )
        .add_systems(
            Last,
            (
                plugins::stage(Stage::Presentation),
                performance::publish_sim_split,
                performance::mark_main_end,
                performance::publish_update_split,
            )
                .chain(),
        );

    // Both dimensions' physics pipelines live side by side for live
    // cross-dimension scene switches. Each only simulates its own bodies, so
    // the idle one no-ops; `sync_pause`/`sync_timestep` keep both configs in
    // step. Simulation runs on Bevy's `FixedUpdate` - a constant-rate step
    // whatever the display does - while input, sensors and rendering stay on
    // the per-frame `Update`.
    //
    // Both dimensions' systems are registered below too. Shared systems appear
    // exactly once - Bevy cannot order against a system type with two
    // instances in one schedule, so a duplicated whole chain gated by `run_if`
    // still panics at schedule init. Only dimension-specific pairs run side
    // by side (each no-ops on the other side); the rest is gated per system
    // with `is_2d`/`is_3d` where it must not run out of dimension.
    app.insert_resource(bevy::audio::DefaultSpatialScale(if mode.is_3d() {
        bevy::audio::SpatialScale::default()
    } else {
        bevy::audio::SpatialScale::new_2d(1.0 / 500.0)
    }));
    app.init_resource::<model::ModelCache>();
    app.init_resource::<lights::LightMasks>()
        .init_resource::<lights::LightsRun>()
        .add_systems(
            Update,
            module::forget_on_rebuild::<lights::LightsRun>.after(world::rebuild_world),
        );
    // Physics Debug view: Rapier's gizmo renderer, off until the scene view asks.
    app.add_plugins(bevy_rapier2d::render::RapierDebugRenderPlugin::default().disabled());
    app.add_plugins(bevy_rapier3d::render::RapierDebugRenderPlugin::default().disabled());
    app.add_systems(Update, physics_debug::sync);
    physics_debug::register_counters(app);
    // The veil and the audio scale follow the live scene, not the launch
    // mode, so they run once outside the gated dimension blocks.
    app.add_systems(Update, transition::drive_veil);
    screenfx::register(app);
    floaters::register(app);
    weather2d::register(app);
    onion::register(app);
    app.add_systems(Update, world::sync_audio_scale.after(world::rebuild_world));
    app.add_systems(
        Update,
        sound::probe_occlusion
            .after(sound::drive_soundscape)
            .before(sound::maintain_voices),
    );
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    score::register(app);
    // Voices play through their own effect chain; without an audio device
    // plugin there is nothing to play them, but the asset still exists.
    if app.is_plugin_added::<bevy::audio::AudioPlugin>() {
        use bevy::audio::AddAudioSource;
        app.add_audio_source::<sound_fx::FxSource>();
        #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
        app.add_audio_source::<sound::propagation::Cue>();
    } else {
        app.init_asset::<sound_fx::FxSource>();
    }
    // Both dimensions register always for live cross-dimension switches;
    // each side's chains run only while its Dimension is live.
    {
        // Both dimensions register for live cross-dimension switches.
        // Shared systems appear exactly once: Bevy cannot order against a
        // system type with two instances in one schedule, so gating a whole
        // duplicated chain with `run_if` is not enough. Dimension-specific
        // pairs (dim2/dim3) run side by side; each no-ops on the other side.
        use bevy::camera::visibility::VisibilitySystems;
        // 3D-only rendering registrations (no-op with no 3D content).
        #[cfg(target_arch = "wasm32")]
        web_rays::register(app);
        batching::register(app);
        culling::register(app);
        dense::register(app);
        probes::register(app);
        doorways3::camera::register(app);
        light_probes::register(app);
        dynamic_bounce::register(app);
        pbr_patch::register(app);
        sky::register(app);
        space::register(app);
        fog::register(app);
        clouds::register(app);
        cloud_layers::register(app);
        beams::register(app);
        terrain::register(app);
        app.add_systems(
            PostUpdate,
            (doorways3::draw, cloth::render::draw)
                .after(culling::select_lod)
                .before(batching::batch_meshes),
        );
        app.add_systems(
            PostUpdate,
            (
                (culling::select_lod, batching::batch_meshes)
                    .chain()
                    .after(bevy::transform::TransformSystems::Propagate)
                    .after(VisibilitySystems::UpdateFrusta)
                    .after(VisibilitySystems::VisibilityPropagate)
                    .before(VisibilitySystems::CalculateBounds)
                    .before(VisibilitySystems::CheckVisibility),
                // A culled placeholder's loaded glTF scene hangs off
                // `ModelChild` with its own visibility: at mid range it draws
                // decimated meshes, and far out it hides with the group so
                // distant models shed draws like culled boxes.
                model::size_models.after(VisibilitySystems::CalculateBounds),
                model::sync_model_lod
                    .after(culling::select_lod)
                    .before(VisibilitySystems::CheckVisibility),
                batching::upload_instances,
                culling::configure_cameras,
                culling::cull_casters
                    .after(bevy::light::SimulationLightSystems::CheckLightVisibility),
                culling::cull_views
                    .after(VisibilitySystems::CheckVisibility)
                    .before(VisibilitySystems::MarkNewlyHiddenEntitiesInvisible),
                probes::hide_from_captures
                    .after(VisibilitySystems::CheckVisibility)
                    .before(VisibilitySystems::MarkNewlyHiddenEntitiesInvisible),
            )
                .run_if(is_3d),
        );
        #[cfg(feature = "ray_tracing")]
        app.add_systems(
            PostUpdate,
            (
                ray_tracing::sync_traced_scene,
                ray_tracing::drive_path_tracer,
            )
                .chain()
                .after(bevy::transform::TransformSystems::Propagate)
                .run_if(is_3d),
        );
        app.add_systems(
            Update,
            world::respawn_actors
                .after(world::rebuild_world)
                .before(volumes::gather_volumes),
        );
        app.add_systems(Update, ui_design::resize.after(world::pump_editor));
        app.add_systems(Update, ui_design::hide_world.after(world::pump_editor));
        app.add_systems(Last, preview::capture_preview_frame);
        app.add_systems(
            PostUpdate,
            ui_design::report
                .after(bevy::ui::UiSystems::PostLayout)
                .after(bevy::ui::UiSystems::Stack),
        );
        // Every widget node goes where the interface core lays it out
        // (study 091); `bevy_ui` then only rounds and draws.
        app.add_systems(
            PostUpdate,
            ui_core::place_from_core.before(bevy::ui::UiSystems::Prepare),
        );
        // Screen readers hear the core's description of every widget, and
        // what they ask for does what a click or the D-pad would.
        app.init_resource::<bevy::input_focus::InputFocus>()
            .add_message::<bevy::a11y::ActionRequest>()
            .add_systems(
                PostUpdate,
                ui_access::describe_widgets
                    .after(bevy::ui::AccessibilityUiSystems)
                    .before(bevy::a11y::AccessibilitySystems::Update),
            )
            .add_systems(Update, ui_access::act_on_requests.after(ui_systems::canvas));
        // Bigger text for people who need it, until players have a settings
        // screen of their own: 1 to 2, from the environment.
        if let Some(scale) = std::env::var("BLOCKLOOM_TEXT_SCALE")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
        {
            app.world_mut()
                .resource_mut::<ui::UiManager>()
                .set_text_scale(scale);
        }
        // The fixed step's simulation is `simulation::add_simulation`; these
        // are the presentation systems that ran inside it, each ordered
        // between the `SimStep`s it used to sit between.
        app.add_systems(
            FixedUpdate,
            (
                ui_systems::bindings
                    .run_if(ui_design::inactive)
                    .after(SimStep::PluginPreSimulation)
                    .before(SimStep::Vm),
                overlay::apply_ui_effects
                    .in_set(simulation::EffectReaders)
                    .after(SimStep::PluginFixed)
                    .before(SimStep::SavedData),
                (
                    environment::apply_exposure_effects,
                    environment::apply_surface_verbs,
                    hdr::apply_hdr_effects,
                )
                    .chain()
                    .after(SimStep::Common)
                    .before(SimStep::VolumeEffects),
                (
                    lights::apply_light_effects,
                    light2d::apply_look2d_effects.run_if(is_2d),
                    ray_tracing::apply_ray_tracing_effects.run_if(is_3d),
                )
                    .chain()
                    .after(SimStep::ComponentEffects)
                    .before(SimStep::PluginEffects),
                // The drawing half of every actor the tick made or cloned,
                // and again for every look the tick's effects attached.
                (dim2::realize_looks, dim3::realize_looks)
                    .chain()
                    .after(SimStep::Lifetimes)
                    .before(SimStep::Common),
                (dim2::realize_looks, dim3::realize_looks)
                    .chain()
                    .after(SimStep::ApplyEffects)
                    .before(SimStep::ComponentEffects),
                (fx::apply_fx_effects, sound::apply_sound_effects)
                    .chain()
                    .after(SimStep::Joints)
                    .before(SimStep::Animation),
                (
                    world::apply_input_effects,
                    world::apply_rumble,
                    world::apply_cursor_lock,
                )
                    .chain()
                    .after(SimStep::Animation)
                    .before(SimStep::ClearEffects),
            )
                .in_set(world::SimulationSet),
        )
        // The rebuild is the simulation's; presentation decides when it may
        // run and draws what it spawned straight after.
        .configure_sets(
            Update,
            world::RebuildSet
                .run_if(rebuild_ready)
                .after(fx::despawn_fx)
                .before(dim2::realize_looks),
        )
        .add_systems(
            Update,
            (
                world::pump_editor,
                (edit::interact, edit::report)
                    .chain()
                    .run_if(ui_design::inactive),
                preview::apply_preview_visibility,
                preview::drain_preview_inputs,
                fx::despawn_fx,
                (
                    // The drawing half of every spawn the rebuild made.
                    (dim2::realize_looks, dim3::realize_looks).chain(),
                    volumes::gather_volumes,
                    post::auto_expose,
                    environment::blend_environment,
                    hdr::resolve_frame,
                    environment::apply_environment,
                    (post::apply_post, post::focus_depth_of_field.run_if(is_3d)),
                    (
                        lights::sync_lights,
                        shadows::apply_shadows,
                        ray_tracing::apply_ray_tracing,
                        light_probes::load_baked,
                        dynamic_bounce::relight,
                        light_probes::sync_probes,
                    )
                        .chain()
                        .run_if(is_3d),
                )
                    .chain(),
                (
                    panels::sync,
                    ui_systems::canvas,
                    ui_systems::collections,
                    panels::aim_mouse,
                    ui_systems::hover,
                    ui_systems::navigation,
                    ui_systems::touch,
                    ui_systems::project_widgets.run_if(ui_design::inactive),
                    ui_systems::play_animations,
                    overlay::draw_ui,
                    overlay::apply_fx_rotation,
                    input_caret::draw_input_caret,
                    ui_systems::animate,
                    ui_systems::atlas,
                )
                    .chain(),
                world::type_into_focused_input,
                world::scroll_ui_lists,
                world::detect_clicks,
                world::drag_input_selection,
                world::publish_sensors,
                world::step_scripts_frame_ui,
                sound::drive_soundscape,
                sound::maintain_voices,
                world::interpolate_poses,
                (
                    world::drive_camera,
                    edit::apply_view,
                    edit::draw.run_if(ui_design::inactive),
                    volumes::draw_volumes,
                    volume_heat::collect_heat,
                )
                    .chain(),
                streaming::update_streaming_cells.run_if(is_3d),
                overlay::update_speech_bubbles,
                (
                    world::report_status.run_if(bridge::editor_attached),
                    overlay::update_status,
                    ray_tracing::report_ray_tracing
                        .run_if(bridge::editor_attached)
                        .run_if(is_3d),
                )
                    .chain(),
            )
                .chain(),
        )
        // Rigs and sprite dials draw after the camera settles, so Y-sort
        // measures from where it ended up.
        .add_systems(
            Update,
            (
                anim2d::ensure_rigs,
                anim2d::draw_rigs,
                sprites::sync_sprites,
                sprites::sync_part_effects,
            )
                .chain()
                .after(world::drive_camera)
                .before(overlay::update_speech_bubbles)
                .run_if(is_2d),
        )
        // The level: painted tiles, regions and rooms on the fixed tick;
        // parallax, room cameras, streaming and the Tiles tool per frame.
        // Shared level systems run once; per-dimension variants are gated.
        .add_systems(
            FixedUpdate,
            (
                tiles::redraw_maps.run_if(is_2d),
                tiles::redraw_maps_3d.run_if(is_3d),
                tiles::track_rooms,
            )
                .chain()
                .in_set(world::SimulationSet)
                .after(simulation::SimStep::ComponentEffects)
                .before(world::clear_effects),
        )
        .add_systems(
            Update,
            (
                tiles::paint_tiles
                    .after(edit::interact)
                    .before(edit::report),
                tiles::redraw_maps
                    .after(tiles::paint_tiles)
                    .after(dim3::realize_looks)
                    .run_if(is_2d),
                tiles::redraw_maps_3d
                    .after(tiles::paint_tiles)
                    .after(dim3::realize_looks)
                    .run_if(is_3d),
                tiles::publish_level.after(world::publish_sensors),
                motor::latch_player_input.after(world::publish_sensors),
                tiles::confine_camera
                    .after(world::drive_camera)
                    .before(edit::apply_view),
                (streaming::update_streaming_cells_2d, tiles::stream_rooms)
                    .chain()
                    .after(world::drive_camera)
                    .after(dim3::realize_looks)
                    .run_if(is_2d),
                tiles::stream_rooms_3d
                    .after(streaming::update_streaming_cells)
                    .after(dim3::realize_looks)
                    .run_if(is_3d),
                tiles::draw_overlays.after(edit::draw),
            ),
        )
        .add_systems(
            First,
            (
                sprites::clear_sort_depth.run_if(is_2d),
                sprites::clear_pop.run_if(is_2d),
                tiles::clear_parallax,
                tiles::clear_parallax_3d.run_if(is_3d),
            ),
        )
        .add_systems(
            PostUpdate,
            (tiles::apply_parallax, tiles::sync_parallax_copies)
                .chain()
                .after(sprites::apply_sort_depth)
                .before(bevy::transform::TransformSystems::Propagate)
                .run_if(is_2d),
        )
        .add_systems(
            PostUpdate,
            (sprites::apply_sort_depth, sprites::apply_pop)
                .before(bevy::transform::TransformSystems::Propagate)
                .run_if(is_2d),
        )
        .add_systems(
            PostUpdate,
            (tiles::apply_parallax_3d, tiles::sync_parallax_copies_3d)
                .chain()
                .before(batching::upload_instances)
                .before(bevy::transform::TransformSystems::Propagate)
                .run_if(is_3d),
        )
        .add_systems(
            FixedUpdate,
            water::float_bodies_2d
                .in_set(world::SimulationSet)
                .after(dim2::apply_effects)
                .before(fx::apply_fx_effects)
                .run_if(is_2d),
        )
        .add_systems(
            FixedUpdate,
            water::float_bodies_3d
                .in_set(world::SimulationSet)
                .after(dim3::apply_effects)
                .before(fx::apply_fx_effects)
                .run_if(is_3d),
        )
        // Profiler segment marks, as explicit edges: the chained tuple
        // above is already at Bevy's 20-system cap, and restructuring it
        // would move its ApplyDeferred points.
        .add_systems(
            Update,
            (
                performance::mark_update_segment.before(world::pump_editor),
                performance::mark_update_segment
                    .after(fx::despawn_fx)
                    .before(volumes::gather_volumes),
                performance::mark_update_segment
                    .after(environment::apply_environment)
                    .before(ui_systems::canvas)
                    .run_if(is_2d),
                performance::mark_update_segment
                    .after(light_probes::sync_probes)
                    .before(ui_systems::canvas)
                    .run_if(is_3d),
                performance::mark_update_segment
                    .after(world::detect_clicks)
                    .before(world::publish_sensors),
                performance::mark_update_segment
                    .after(world::interpolate_poses)
                    .before(world::drive_camera),
                performance::mark_update_segment
                    .after(volume_heat::collect_heat)
                    .before(overlay::update_speech_bubbles),
                performance::mark_update_segment.after(overlay::update_status),
            ),
        )
        .add_systems(
            Update,
            (
                fx::step_particles,
                fx::snapshot_trails,
                fx::step_ghosts,
                materials::tick_graph_time,
                materials::animate_tiles,
            )
                .chain(),
        )
        // Its own call, not part of the chained tuple above (which sits at
        // Bevy's tuple cap): the back button fires before text inputs see
        // it, so a focused field releases rather than double-firing.
        .add_systems(
            Update,
            world::back_button.before(world::type_into_focused_input),
        )
        .add_systems(
            Update,
            (
                (model::watch_models, model::dress),
                (model::remask, model::pause_rigs, model::drive_animations).chain(),
                (
                    light_probes::start_bakes,
                    probes::run_captures,
                    light_probes::collect_bakes,
                )
                    .chain(),
            )
                .chain()
                .run_if(is_3d),
        );
    }
    touch_controls::register(app);
    #[cfg(all(test, target_os = "linux", feature = "multiplayer"))]
    lan::remote::observe_editor(app);
    performance::run_in_order(app);
}

fn announce_ready() {
    bridge::send(&RuntimeMessage::Ready {
        protocol: PROTOCOL_VERSION,
    });
}

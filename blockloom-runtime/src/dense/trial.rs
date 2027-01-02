//! Plays a game along a written camera track with no window, drawing its
//! dense models one of three ways, and writes down what was seen and what it
//! took. Time goes by frames, so every way sees the same pictures.
//!
//! `blockloom-runtime --try-detail <project or game folder> <track file>
//! <out folder> [streamed|stock|lods|meshlets]`, `--try-detail card` for what
//! the graphics card can do, and `--try-detail compare <folder>
//! <folder> <out folder>` for how far two sets of pictures are apart.

use super::load::Faults;
use super::{DenseModel, DensePiece, Detail, Force, force};
use crate::engine::Engine;
use crate::world::WorldCamera;
use bevy::app::ScheduleRunnerPlugin;
use bevy::camera::RenderTarget;
use bevy::diagnostic::DiagnosticsStore;
use bevy::platform::time::Instant;
use bevy::prelude::*;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::render::renderer::{RenderAdapter, RenderAdapterInfo};
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use bevy::time::TimeUpdateStrategy;
use blockloom_geometry::budget::{Ledger, Limits, PackKey, Standing, Totals};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Track {
    pub size: [u32; 2],
    pub fps: f64,
    /// Keep every so many frames, for a film.
    pub film: usize,
    /// In place of the project's own, in MiB.
    pub gpu_mb: Option<f64>,
    pub cpu_mb: Option<f64>,
    pub upload_mb: Option<f64>,
    pub pixels: Option<f32>,
    /// Milliseconds added to every read.
    pub slow_reads: u64,
    /// One page in this many comes back damaged.
    pub broken_pages: u32,
    /// Models alone, all white on black, to look for holes.
    pub cover: bool,
    /// Models alone with nothing moving, so that every way sees the same.
    pub still: bool,
    /// Every picture waits for this many frames and not for detail to settle,
    /// and the game's clock starts with the track: what moves is then in the
    /// same place whichever way it is drawn.
    pub wait: Option<u32>,
    pub steps: Vec<Step>,
}

impl Default for Track {
    fn default() -> Self {
        Self {
            size: [1280, 720],
            fps: 30.0,
            film: 0,
            gpu_mb: None,
            cpu_mb: None,
            upload_mb: None,
            pixels: None,
            slow_reads: 0,
            broken_pages: 0,
            cover: false,
            still: false,
            wait: None,
            steps: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Step {
    pub name: String,
    /// How long the camera takes from where it was. Nought jumps.
    pub seconds: f64,
    pub at: [f32; 3],
    pub look: [f32; 3],
    /// Waits at the end until nothing more is on its way, and keeps a picture.
    pub picture: bool,
    /// Keeps a picture of the first frame after a jump, ready or not.
    pub sudden: bool,
    /// Copies this folder over `.blockloom/geometry`, as a bake would, and an
    /// `assets.index` in it over the project's.
    pub bake: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Frame<'a> {
    frame: usize,
    step: &'a str,
    /// From one frame to the next, and the card's share when it can tell.
    milliseconds: f64,
    gpu: Option<f64>,
    /// What choosing and swapping detail took.
    choosing: f64,
    triangles: u64,
    draws: usize,
    /// Every mesh buffer on the card, and the ones of the pool.
    mesh_bytes: u64,
    pool_bytes: u64,
    process_bytes: u64,
    settled: bool,
    /// Where every actor is, as one number. However the models are drawn, a
    /// track with `wait` has the same one at the same frame.
    places: String,
    ledger: Ledger,
    standing: Vec<Standing>,
}

/// Everything at the end of a run.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    way: &'static str,
    frames: usize,
    seconds: f64,
    median: f64,
    p95: f64,
    worst: f64,
    gpu_median: Option<f64>,
    gpu_p95: Option<f64>,
    choosing_median: f64,
    choosing_worst: f64,
    most_triangles: u64,
    mean_triangles: u64,
    most_draws: usize,
    most_mesh_bytes: u64,
    most_pool_bytes: u64,
    most_process_bytes: u64,
    /// Frames over twice the median.
    stalls: usize,
    limits: Limits,
    totals: Totals,
    adapter: String,
    /// What went wrong with the books, if anything.
    audit: Option<String>,
}

#[derive(Resource)]
struct Run {
    track: Track,
    out: PathBuf,
    dir: PathBuf,
    way: Force,
    at: usize,
    gone: f64,
    began: bool,
    /// This step is done with once this frame is drawn.
    over: bool,
    from: Option<Transform>,
    eye: Option<Transform>,
    target: Handle<Image>,
    log: std::fs::File,
    last: Instant,
    start: Instant,
    frame: usize,
    waited: u32,
    /// Frames in a row with nothing on its way.
    calm: u32,
    after: u32,
    times: Vec<f64>,
    gpu: Vec<f64>,
    choosing: Vec<f64>,
    triangles: Vec<u64>,
    most: [u64; 3],
    draws: usize,
    audit: Option<String>,
    shots: Vec<String>,
    /// What was on show when a step put a new bake there, until that changes.
    before: Option<Vec<PackKey>>,
}

pub fn main(args: &[String]) -> i32 {
    let text = |n: usize| args.get(n).map(String::as_str);
    let result = match (text(2), text(3), text(4), text(5)) {
        (Some("compare"), Some(a), Some(b), Some(out)) => {
            super::compare::folders(Path::new(a), Path::new(b), Path::new(out))
        }
        (Some("card"), ..) => card(),
        (Some(game), Some(track), Some(out), way) => match way.unwrap_or("streamed") {
            "streamed" => play(game, track, out, Force::Streamed),
            "stock" => play(game, track, out, Force::Stock),
            "lods" => play(game, track, out, Force::Lods),
            #[cfg(feature = "meshlet-trial")]
            "meshlets" => play(game, track, out, Force::Meshlets),
            #[cfg(not(feature = "meshlet-trial"))]
            "meshlets" => {
                Err("This player was built without meshlets: add --features meshlet-trial".into())
            }
            other => Err(format!(
                "There is no way called {other}: use streamed, stock, lods or meshlets"
            )),
        },
        _ => {
            Err("--try-detail needs a folder, a track file and a folder for what comes out".into())
        }
    };
    match result {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("{why}");
            2
        }
    }
}

/// The card a game would get, asked by an engine that plays nothing.
fn adapter() -> Result<(RenderAdapterInfo, RenderAdapter), String> {
    let mut app = App::new();
    app.add_plugins(headless());
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let world = app.world();
    let (Some(info), Some(adapter)) = (
        world.get_resource::<RenderAdapterInfo>(),
        world.get_resource::<RenderAdapter>(),
    ) else {
        return Err("There is no graphics card to ask: check its driver".into());
    };
    Ok((info.clone(), adapter.clone()))
}

/// Says what the graphics card is and whether it could run each way.
fn card() -> Result<(), String> {
    use bevy::render::settings::WgpuFeatures as Has;
    let (info, adapter) = adapter()?;
    let features = adapter.features();
    let needs = Has::TEXTURE_INT64_ATOMIC
        | Has::TEXTURE_ATOMIC
        | Has::SHADER_INT64
        | Has::SUBGROUP
        | Has::DEPTH_CLIP_CONTROL
        | Has::IMMEDIATES;
    let told = serde_json::json!({
        "card": info.name,
        "driver": format!("{} {}", info.driver, info.driver_info),
        "backend": format!("{:?}", info.backend),
        "kind": format!("{:?}", info.device_type),
        "frameTimes": features.contains(Has::TIMESTAMP_QUERY),
        "manyDrawsAtOnce": features.contains(Has::MULTI_DRAW_INDIRECT_COUNT),
        "meshletsLack": (!features.contains(needs))
            .then(|| format!("{:?}", needs.difference(features))),
        "meshlets": features.contains(needs),
        "meshletsBuiltIn": cfg!(feature = "meshlet-trial"),
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&told).unwrap_or_default()
    );
    Ok(())
}

/// The engine's plugins with no window.
fn headless() -> bevy::app::PluginGroupBuilder {
    DefaultPlugins
        .set(WindowPlugin {
            primary_window: None,
            exit_condition: bevy::window::ExitCondition::DontExit,
            ..default()
        })
        .set(crate::asset_plugin())
        .set(bevy::render::RenderPlugin {
            synchronous_pipeline_compilation: true,
            ..default()
        })
        .disable::<bevy::winit::WinitPlugin>()
}

fn launch(game: &Path) -> Result<(crate::player::Launch, PathBuf), String> {
    use blockloom_core::pack::{GamePack, pack_path};
    for dir in [game.to_path_buf(), game.join("game")] {
        if pack_path(&dir).is_file() {
            return Ok((crate::player::Launch::player(&dir), dir));
        }
    }
    let project = blockloom_core::project::read_project_dir(game)?;
    let pack = Box::new(GamePack::new(project));
    let dir = game.to_path_buf();
    Ok((
        crate::player::Launch::Player {
            pack,
            dir: dir.clone(),
        },
        dir,
    ))
}

fn play(game: &str, track: &str, out: &str, way: Force) -> Result<(), String> {
    let text = std::fs::read_to_string(track).map_err(|e| format!("{track}: {e}"))?;
    let track: Track = serde_json::from_str(&text).map_err(|e| format!("{track}: {e}"))?;
    std::fs::create_dir_all(out).map_err(|e| format!("{out}: {e}"))?;
    for old in std::fs::read_dir(out).into_iter().flatten().flatten() {
        if old.path().extension().is_some_and(|e| e == "png") {
            let _ = std::fs::remove_file(old.path());
        }
    }
    let (mut launch, dir) = launch(Path::new(game))?;
    force(way);
    // One world, so a frame of the film is a frame of the game.
    // SAFETY: nothing else runs yet.
    unsafe { std::env::set_var("BLOCKLOOM_SERVER", "direct") };
    let mode = launch.mode();
    let mut app = App::new();
    crate::worldgen::add_source(&mut app);
    app.add_plugins(headless())
        .add_plugins(ScheduleRunnerPlugin::run_loop(Duration::ZERO))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1.0 / track.fps,
        )));
    if let crate::player::Launch::Player { pack, .. } = &mut launch
        && (track.cover || track.still)
    {
        // Before it is sent off, since the engine plays what it is sent.
        for scene in &mut pack.project.scenes {
            scene.actors.retain(is_model);
            for actor in &mut scene.actors {
                actor.graph = Default::default();
            }
            if track.cover {
                scene.world.sky.kind = blockloom_core::sky::SkyKind::Flat;
                scene.world.background = "#000000".into();
            }
        }
    }
    #[cfg(feature = "meshlet-trial")]
    if way == Force::Meshlets {
        if let Some(lacks) = super::meshlets::missing(&adapter()?.1) {
            return Err(format!(
                "This graphics card can't draw meshlets, it lacks {lacks}: use another way"
            ));
        }
        super::meshlets::register(&mut app);
    }
    let mut engine = launch.into_engine();
    engine.cooks = !blockloom_core::pack::pack_path(&dir).is_file();
    crate::add_world(&mut app, mode, engine);
    let [width, height] = track.size;
    let mut image = Image::new_target_texture(width, height, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let log =
        std::fs::File::create(Path::new(out).join("frames.jsonl")).map_err(|e| e.to_string())?;
    {
        let mut detail = app.world_mut().resource_mut::<Detail>();
        let mib = |v: f64| (v * f64::from(1 << 20)) as u64;
        let usual = Limits::default();
        if track.gpu_mb.is_some() || track.cpu_mb.is_some() || track.pixels.is_some() {
            detail.trial = Some(Limits {
                gpu: track.gpu_mb.map_or(usual.gpu, mib),
                cpu: track.cpu_mb.map_or(usual.cpu, mib),
                upload: track.upload_mb.map_or(usual.upload, mib),
                pixels: track.pixels.unwrap_or(usual.pixels),
                ..usual
            });
        }
        detail.set_faults(Faults {
            slow: Duration::from_millis(track.slow_reads),
            broken: track.broken_pages,
        });
    }
    let now = Instant::now();
    app.insert_resource(crate::gpu::TimeFrames);
    app.insert_resource(Run {
        track,
        out: out.into(),
        dir,
        way,
        at: 0,
        gone: 0.0,
        began: false,
        over: false,
        from: None,
        eye: None,
        target,
        log,
        last: now,
        start: now,
        frame: 0,
        waited: 0,
        calm: 0,
        after: 0,
        times: Vec::new(),
        gpu: Vec::new(),
        choosing: Vec::new(),
        triangles: Vec::new(),
        most: [0; 3],
        draws: 0,
        audit: None,
        shots: Vec::new(),
        before: None,
    })
    .add_systems(First, step)
    .add_systems(
        Update,
        (aim, look)
            .chain()
            .after(crate::world::drive_camera)
            .after(crate::edit::apply_view),
    )
    .add_systems(Last, note);
    if app.world().resource::<Run>().track.cover {
        app.add_systems(Update, whiten);
    }
    app.run();
    Ok(())
}

fn is_model(actor: &blockloom_core::project::Actor) -> bool {
    use blockloom_core::scene::Visual;
    matches!(actor.visual(), Some(Visual::Model { .. }))
}

fn whiten(
    mut white: Local<Option<Handle<StandardMaterial>>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut all: Query<&mut MeshMaterial3d<StandardMaterial>>,
) {
    let white = white.get_or_insert_with(|| {
        materials.add(StandardMaterial {
            base_color: Color::WHITE,
            unlit: true,
            ..default()
        })
    });
    for mut material in &mut all {
        if material.0 != *white {
            material.0 = white.clone();
        }
    }
}

fn aim(run: Res<Run>, mut cameras: Query<(&mut RenderTarget, &mut Projection), With<WorldCamera>>) {
    for (mut target, mut projection) in &mut cameras {
        if !matches!(&*target, RenderTarget::Image(i) if i.handle == run.target) {
            *target = RenderTarget::from(run.target.clone());
        }
        if let Projection::Perspective(p) = &mut *projection {
            let [w, h] = run.track.size;
            p.aspect_ratio = w as f32 / h as f32;
        }
    }
}

fn pose(step: &Step) -> Transform {
    Transform::from_translation(step.at.into()).looking_at(step.look.into(), Vec3::Y)
}

fn look(mut run: ResMut<Run>, mut cameras: Query<&mut Transform, With<WorldCamera>>) {
    if let Some(step) = run.track.steps.get(run.at) {
        let goal = pose(step);
        let from = run.from.unwrap_or(goal);
        let t = match step.seconds > 0.0 {
            true => (run.gone / step.seconds).clamp(0.0, 1.0) as f32,
            false => 1.0,
        };
        let t = t * t * (3.0 - 2.0 * t);
        let eye = Transform {
            translation: from.translation.lerp(goal.translation, t),
            rotation: from.rotation.slerp(goal.rotation, t),
            ..goal
        };
        run.eye = Some(eye);
    }
    if let (Some(eye), Ok(mut at)) = (run.eye, cameras.single_mut()) {
        *at = eye;
    }
}

/// The packs the models show.
fn on_show(detail: &Detail, models: &Query<&DenseModel>) -> Vec<PackKey> {
    let mut packs: Vec<PackKey> = (models.iter())
        .filter_map(|model| Some(detail.keeper.shown(model.key?)?.0))
        .collect();
    packs.sort_unstable();
    packs
}

/// Whether every model is on show with all it wants.
fn settled(
    detail: &Detail,
    models: &Query<&DenseModel>,
    way: Force,
    lods: &super::lods::Whole,
) -> bool {
    match way {
        Force::Streamed => {
            !models.is_empty()
                && models.iter().all(|model| {
                    model.key.is_some_and(|key| {
                        let standing = detail.keeper.standing(key);
                        detail.keeper.shown(key).is_some()
                            && !detail.keeper.changing(key)
                            && standing.open >= standing.wanted
                    })
                })
        }
        Force::Lods => lods.ready,
        Force::Stock | Force::Meshlets => true,
    }
}

#[allow(clippy::too_many_arguments)]
fn step(
    mut run: ResMut<Run>,
    engine: NonSend<Engine>,
    detail: Res<Detail>,
    lods: Res<super::lods::Whole>,
    server: Res<AssetServer>,
    models: Query<&DenseModel>,
    scenes: Query<(&crate::model::ModelScene, Has<crate::model::RestPose>)>,
    materials: Res<Assets<StandardMaterial>>,
    mut clock: ResMut<TimeUpdateStrategy>,
    mut exit: MessageWriter<AppExit>,
) {
    let run = &mut *run;
    let going = run.track.wait.is_none() || run.began || run.at > 0;
    let step = if going { 1.0 / run.track.fps } else { 0.0 };
    *clock = TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(step));
    let standing = (engine.project.active_scene().actors.iter())
        .filter(|actor| is_model(actor))
        .count();
    let come = models.iter().count() + scenes.iter().count();
    let loading = (run.way != Force::Lods && come < standing)
        || scenes.iter().any(|(_, ready)| !ready)
        || (materials.iter())
            .flat_map(|(_, material)| {
                [
                    &material.base_color_texture,
                    &material.normal_map_texture,
                    &material.metallic_roughness_texture,
                ]
            })
            .flatten()
            .any(|image| {
                !server.is_loaded_with_dependencies(image) && server.get_load_state(image).is_some()
            });
    if run.before.as_ref() == Some(&on_show(&detail, &models)) {
        // The bake that was put there hasn't been noticed yet.
        run.calm = 0;
    } else {
        run.before = None;
    }
    let calm = !loading && run.before.is_none() && settled(&detail, &models, run.way, &lods);
    run.calm = if calm { run.calm + 1 } else { 0 };
    let mut quiet = run.calm > 8;
    if std::mem::take(&mut run.over) {
        run.at += 1;
        run.began = false;
    }
    if !engine.running || (run.at == 0 && !run.began && !quiet) {
        run.waited += 1;
        if run.waited > 3000 {
            let ready = scenes.iter().filter(|(_, ready)| *ready).count();
            eprintln!(
                "The scene never came to rest: {standing} models, {come} of them here, {ready} whole ones loaded"
            );
            for (scene, _) in scenes.iter().filter(|(_, ready)| !ready) {
                let state = server.load_state(scene.gltf());
                eprintln!("{}: {state:?}", scene.source());
            }
            exit.write(AppExit::error());
        }
        run.eye = run.track.steps.first().map(pose);
        return;
    }
    let Some(step) = run.track.steps.get(run.at).cloned() else {
        run.after += 1;
        if run.after > 30 {
            finish(run, &detail);
            exit.write(AppExit::Success);
        }
        return;
    };
    if !run.began {
        run.began = true;
        run.gone = 0.0;
        run.waited = 0;
        run.calm = 0;
        quiet = false;
        run.from = run.eye;
        if let Some(folder) = &step.bake {
            run.before = (run.way == Force::Streamed).then(|| on_show(&detail, &models));
            let to = run.dir.join(blockloom_core::dense::DIR);
            // The packs before the shelf that names them, as a bake does it.
            let mut files: Vec<PathBuf> = (std::fs::read_dir(run.dir.join(folder))
                .into_iter()
                .flatten())
            .flatten()
            .map(|file| file.path())
            .collect();
            files.sort_by_key(|path| path.ends_with(blockloom_core::dense::SHELF));
            for file in files {
                let name = file.file_name().unwrap_or_default();
                let to = match name == blockloom_core::resources::INDEX_FILE {
                    true => &run.dir,
                    false => &to,
                };
                let _ = std::fs::copy(&file, to.join(name));
            }
        }
        if step.sudden {
            run.shots.push(format!("{}-sudden", step.name));
        }
    } else {
        run.gone += 1.0 / run.track.fps;
    }
    if run.gone < step.seconds {
        return;
    }
    run.waited += 1;
    if let Some(frames) = run.track.wait {
        quiet = run.waited > frames;
    }
    if step.picture && !quiet && run.waited < 900 {
        return;
    }
    if step.picture {
        if run.waited >= 900 {
            eprintln!("{} never came to rest", step.name);
        }
        run.shots.push(step.name.clone());
    }
    // The camera has to stay for as long as the picture takes.
    run.over = true;
}

#[allow(clippy::too_many_arguments)]
fn note(
    mut run: ResMut<Run>,
    mut commands: Commands,
    detail: Res<Detail>,
    told: Res<super::gpu::Told>,
    store: Res<DiagnosticsStore>,
    models: Query<&DenseModel>,
    meshes: Query<(&Mesh3d, &ViewVisibility, Option<&DensePiece>)>,
    lods: Res<super::lods::Whole>,
    assets: Res<Assets<Mesh>>,
    actors: Actors,
) {
    let run = &mut *run;
    let took = run.last.elapsed().as_secs_f64() * 1e3;
    run.last = Instant::now();
    if !run.began && run.at == 0 {
        return;
    }
    let (mut triangles, mut draws) = (0, 0);
    for (mesh, seen, piece) in &meshes {
        if !seen.get() {
            continue;
        }
        draws += 1;
        triangles += match piece {
            Some(piece) => (models.get(piece.model).ok())
                .and_then(|model| detail.triangles(model, piece))
                .unwrap_or(0),
            None => (lods.triangles.get(&mesh.id()).copied())
                .or_else(|| Some(assets.get(&mesh.0)?.try_indices().ok()?.len() as u64 / 3))
                .unwrap_or(0),
        };
    }
    let gpu = (store.get(&crate::gpu::FRAME_GPU)).and_then(|d| d.value());
    let process = process_bytes();
    let mesh_bytes = told.said.all.load(std::sync::atomic::Ordering::Acquire);
    let choosing = detail.took.as_secs_f64() * 1e3;
    if let Err(why) = detail.keeper.audit() {
        run.audit
            .get_or_insert(format!("frame {}: {why}", run.frame));
    }
    let ledger = detail.keeper.ledger();
    let limits = *detail.keeper.limits();
    if run.way == Force::Streamed
        && (ledger.gpu() > limits.gpu || detail.held > limits.gpu || ledger.cpu() > limits.cpu)
    {
        run.audit.get_or_insert(format!(
            "frame {}: {} on the card by the books, {} held, {} loading",
            run.frame,
            ledger.gpu(),
            detail.held,
            ledger.cpu()
        ));
    }
    let record = Frame {
        frame: run.frame,
        step: run.track.steps.get(run.at).map_or("end", |s| &s.name),
        milliseconds: took,
        gpu,
        choosing,
        triangles,
        draws,
        mesh_bytes,
        pool_bytes: detail.held,
        process_bytes: process,
        settled: run.calm > 0,
        places: places(&actors),
        ledger,
        standing: (models.iter())
            .filter_map(|model| Some(detail.keeper.standing(model.key?)))
            .collect(),
    };
    let _ = writeln!(
        run.log,
        "{}",
        serde_json::to_string(&record).unwrap_or_default()
    );
    run.times.push(took);
    run.gpu.extend(gpu);
    run.choosing.push(choosing);
    run.triangles.push(triangles);
    run.draws = run.draws.max(draws);
    for (most, now) in run.most.iter_mut().zip([mesh_bytes, detail.held, process]) {
        *most = (*most).max(now);
    }
    if run.track.film > 0 && run.frame.is_multiple_of(run.track.film) {
        run.shots
            .push(format!("film-{:05}", run.frame / run.track.film));
    }
    if !run.shots.is_empty() {
        // A frame is only ever caught once, whatever it is for.
        let mut shot = commands.spawn(Screenshot::image(run.target.clone()));
        for name in run.shots.drain(..) {
            shot.observe(save_to_disk(run.out.join(format!("{name}.png"))));
        }
    }
    run.frame += 1;
}

type Actors<'w, 's> = Query<
    'w,
    's,
    (
        &'static crate::engine::ActorId,
        &'static crate::engine::PhysicsPose,
    ),
>;

fn places(actors: &Actors) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut all: Vec<_> = actors.iter().collect();
    all.sort_by(|a, b| a.0.0.cmp(&b.0.0));
    let mut hash = DefaultHasher::new();
    for (id, pose) in all {
        id.0.hash(&mut hash);
        for v in (pose.0.translation.to_array().into_iter()).chain(pose.0.rotation.to_array()) {
            v.to_bits().hash(&mut hash);
        }
    }
    format!("{:016x}", hash.finish())
}

fn finish(run: &mut Run, detail: &Detail) {
    let share = |list: &[f64], at: f64| {
        let mut sorted = list.to_vec();
        sorted.sort_by(f64::total_cmp);
        sorted
            .get(((sorted.len().max(1) - 1) as f64 * at) as usize)
            .copied()
    };
    let of = |list: &[f64], at| share(list, at).unwrap_or(0.0);
    let median = of(&run.times, 0.5);
    let summary = Summary {
        way: run.way.name(),
        frames: run.frame,
        seconds: run.start.elapsed().as_secs_f64(),
        median,
        p95: of(&run.times, 0.95),
        worst: of(&run.times, 1.0),
        gpu_median: share(&run.gpu, 0.5),
        gpu_p95: share(&run.gpu, 0.95),
        choosing_median: of(&run.choosing, 0.5),
        choosing_worst: of(&run.choosing, 1.0),
        most_triangles: run.triangles.iter().copied().max().unwrap_or(0),
        mean_triangles: run.triangles.iter().sum::<u64>() / run.triangles.len().max(1) as u64,
        most_draws: run.draws,
        most_mesh_bytes: run.most[0],
        most_pool_bytes: run.most[1],
        most_process_bytes: run.most[2],
        stalls: run.times.iter().filter(|t| **t > median * 2.0).count(),
        limits: *detail.keeper.limits(),
        totals: detail.keeper.totals(),
        adapter: detail.adapter.clone(),
        audit: run.audit.take(),
    };
    let text = serde_json::to_string_pretty(&summary).unwrap_or_default();
    println!("{text}");
    let _ = std::fs::write(run.out.join("summary.json"), text);
}

/// Bytes this process holds. A graphics card that is software is in there too.
fn process_bytes() -> u64 {
    let text = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    let pages = text
        .split_whitespace()
        .nth(1)
        .and_then(|v| v.parse::<u64>().ok());
    pages.unwrap_or(0) * 4096
}

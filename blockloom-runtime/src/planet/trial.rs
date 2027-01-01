//! Plays a game's planets by a written list of steps, with no window, and
//! keeps what is seen and what it took. Time goes by frames and not by the
//! clock, so a slow computer makes the same film as a fast one; only the
//! milliseconds written down beside it are its own.
//!
//! `blockloom-runtime --try-planet <game folder | sample:NAME> <steps file>
//! <out folder>`

use super::draw::{Drawn, Overlay};
use super::outlook::Outlook;
use super::solid::Solid;
use super::{Live, Planets};
use crate::engine::{CameraRig, Engine, PendingEffects, PhysicsPose};
use crate::world::WorldCamera;
use bevy::app::ScheduleRunnerPlugin;
use bevy::camera::RenderTarget;
use bevy::prelude::*;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use bevy::time::TimeUpdateStrategy;
use blockloom_core::physics::motor;
use blockloom_core::planet::kernel::sphere::from_lat_lon;
use blockloom_core::vm::Effect;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct Script {
    size: [u32; 2],
    fps: f64,
    /// Every frame is kept, for a film, or one in so many.
    film: bool,
    every: usize,
    /// The actor that walks.
    player: String,
    steps: Vec<Step>,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            size: [1280, 720],
            fps: 30.0,
            film: false,
            every: 1,
            player: "Player".into(),
            steps: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct Step {
    name: String,
    seconds: f32,
    /// Waits first until all that the cameras ask for is on screen.
    settle: bool,
    /// Walks along the ground to a latitude and longitude.
    walk: Option<[f64; 2]>,
    /// Or to metres north and east of where the scene stands.
    walk_to: Option<[f64; 2]>,
    speed: Option<f32>,
    jump: bool,
    /// 1 pulls the view out to the whole planet, 0 brings it back.
    view: Option<f32>,
    over: Option<f32>,
    /// Keys held down all the while, as blocks name them.
    keys: Vec<String>,
    /// Ends the step early: in this scene, or with the player under so many
    /// metres over the ground and slower than a walk.
    until_scene: String,
    until_low: Option<f64>,
    /// Blocks to run: a name and its slots.
    blocks: Vec<(String, Vec<serde_json::Value>)>,
    /// Turns the player's camera, degrees.
    look: Option<[f32; 2]>,
    /// A camera of its own, which glides here from where the last step left
    /// it.
    eye: Option<Eye>,
    /// A second one, whose pictures end in `-b`.
    other: Option<Eye>,
    overlay: Option<Shown>,
    picture: bool,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Shown {
    levels: bool,
    seams: bool,
    support: bool,
    gravity: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct Eye {
    /// Looks at a body of the star system, by name.
    look_body: String,
    /// Latitude and longitude, and metres over the ground there.
    at: [f64; 2],
    up: f64,
    /// What it looks at, the same way. The planet's middle without one.
    look: Option<[f64; 2]>,
    look_up: f64,
}

impl Default for Eye {
    fn default() -> Self {
        Self {
            look_body: String::new(),
            at: [0.0; 2],
            up: 2.0,
            look: None,
            look_up: 0.0,
        }
    }
}

impl Eye {
    fn pose(&self, planets: &Planets, live: &Live) -> Transform {
        let radius = live.ground.radius();
        let spot = |at: [f64; 2], up: f64| {
            let way = from_lat_lon(at);
            live.scene(way * (radius + live.ground.height(way).max(sea(live)) + up))
        };
        let from = spot(self.at, self.up);
        let to = (self.look).map_or(live.frame.at.as_vec3(), |at| spot(at, self.look_up));
        let body = (planets.system.as_ref())
            .and_then(|now| now.named(&self.look_body))
            .and_then(|b| planets.seen_body(&b.about.id));
        let aimed = body.is_some() || self.look.is_some();
        let to = body.map_or(to, |b| b.at.as_vec3());
        let out = (from - live.frame.at.as_vec3()).normalize();
        let up = if aimed && out.dot((to - from).normalize()).abs() < 0.995 {
            out
        } else {
            (live.frame.turn * bevy::math::DVec3::Y).as_vec3()
        };
        Transform::from_translation(from).looking_at(to, up)
    }
}

fn sea(live: &Live) -> f64 {
    live.authored.sea.as_ref().map_or(f64::MIN, |s| s.height)
}

/// What one frame was and took.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Frame<'a> {
    frame: usize,
    step: &'a str,
    milliseconds: f64,
    /// Metres the camera is over the ground.
    eye: f64,
    /// And the player's middle, and where that is.
    player: f64,
    at: [f64; 2],
    grounded: bool,
    scene: &'a str,
    /// The player's speed along the ground's own axes.
    speed: f32,
    /// What the star system says here: its seconds, its revision, the light
    /// and the light without anything before the star.
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<(f64, u64, [f64; 2])>,
    picture: super::draw::Stats,
    settled: bool,
    support: super::solid::Stats,
    megabytes: f64,
}

#[derive(Resource)]
struct Run {
    script: Script,
    out: PathBuf,
    at: usize,
    /// Seconds of this step that went by, and whether it began.
    gone: f32,
    began: bool,
    frame: usize,
    pictures: usize,
    /// Frames a step has waited for its picture.
    held: u32,
    log: std::fs::File,
    last: Instant,
    eye: Option<Transform>,
    from: Option<Transform>,
    walking: Option<bevy::math::DVec3>,
    targets: [Handle<Image>; 2],
    /// Frames it goes on after the last step, for pictures on their way.
    after: u32,
    waited: u32,
}

pub fn main(args: &[String]) -> i32 {
    let (Some(game), Some(steps), Some(out)) = (args.get(2), args.get(3), args.get(4)) else {
        eprintln!("--try-planet needs a game folder or sample:NAME, a steps file and a folder");
        return 2;
    };
    match play(game, Path::new(steps), Path::new(out)) {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("{why}");
            2
        }
    }
}

fn play(game: &str, steps: &Path, out: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(steps).map_err(|e| format!("{}: {e}", steps.display()))?;
    let script: Script = serde_json::from_str(&text).map_err(|e| format!("The steps: {e}"))?;
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let launch = match game.strip_prefix("sample:") {
        None => crate::player::Launch::player(Path::new(game)),
        Some(name) => {
            let mode = blockloom_core::scene::Mode::ThreeD;
            let project = blockloom_core::physics::sample::build(name, name, mode)?;
            for (path, bytes) in blockloom_core::physics::sample::files(name) {
                let path = out.join(path);
                if let Some(folder) = path.parent() {
                    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
                }
                std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
            }
            let pack = blockloom_core::pack::GamePack::new(project);
            crate::player::Launch::Player {
                pack: Box::new(pack),
                dir: out.to_path_buf(),
            }
        }
    };
    // One world, so a frame of the film is a frame of the game.
    // SAFETY: nothing else runs yet.
    unsafe { std::env::set_var("BLOCKLOOM_SERVER", "direct") };
    let mode = launch.mode();
    let mut app = App::new();
    crate::worldgen::add_source(&mut app);
    app.add_plugins(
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
            .disable::<bevy::winit::WinitPlugin>(),
    )
    .add_plugins(ScheduleRunnerPlugin::run_loop(Duration::ZERO))
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / script.fps,
    )));
    crate::add_world(&mut app, mode, launch.into_engine());
    own_shaders(&mut app)?;
    let [width, height] = script.size;
    let mut images = app.world_mut().resource_mut::<Assets<Image>>();
    let targets = [(); 2].map(|()| {
        let mut image =
            Image::new_target_texture(width, height, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        images.add(image)
    });
    let log = std::fs::File::create(out.join("frames.jsonl")).map_err(|e| e.to_string())?;
    app.insert_resource(Run {
        script,
        out: out.into(),
        at: 0,
        gone: 0.0,
        began: false,
        frame: 0,
        pictures: 0,
        held: 0,
        log,
        last: Instant::now(),
        eye: None,
        from: None,
        walking: None,
        targets,
        after: 0,
        waited: 0,
    })
    .add_systems(First, step)
    .add_systems(PreUpdate, hold.after(bevy::input::InputSystems))
    .add_systems(FixedUpdate, walk.before(crate::simulation::SimStep::Common))
    .add_systems(
        Update,
        (aim, eyes)
            .chain()
            .after(crate::world::drive_camera)
            .after(crate::edit::apply_view)
            .before(super::draw::draw),
    )
    .add_systems(Last, shoot);
    app.run();
    Ok(())
}

/// Draws with the shaders in a checkout, named by `BLOCKLOOM_TRY_SHADERS`,
/// in place of the ones that were built in.
fn own_shaders(app: &mut App) -> Result<(), String> {
    let Some(dir) = std::env::var_os("BLOCKLOOM_TRY_SHADERS").map(PathBuf::from) else {
        return Ok(());
    };
    let read = |path: PathBuf| {
        std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
    };
    for name in ["planet_ground.wesl", "planet_sea.wesl", "planet_air.wesl"] {
        let path = dir.join("blockloom-runtime/src/shaders").join(name);
        let text = read(path.clone())?;
        let bevy::shader::ShaderRef::Path(at) = crate::materials::planet_shader(name) else {
            continue;
        };
        let assets = app
            .world()
            .resource::<bevy::asset::io::embedded::EmbeddedAssetRegistry>();
        assets.insert_asset(path, at.path(), text.into_bytes());
    }
    let text = read(dir.join("blockloom-core/src/shaders/planet.wesl"))?;
    crate::passes::replace_module(app, "planet", text);
    Ok(())
}

/// The second camera.
#[derive(Component)]
struct Other;

fn aim(
    run: Res<Run>,
    mut commands: Commands,
    mut cameras: Query<(Entity, &mut RenderTarget, &mut Projection), With<WorldCamera>>,
    others: Query<(), With<Other>>,
) {
    for (entity, mut target, mut projection) in &mut cameras {
        let wanted = RenderTarget::from(run.targets[0].clone());
        if !matches!(&*target, RenderTarget::Image(i) if i.handle == run.targets[0]) {
            *target = wanted;
        }
        if let Projection::Perspective(p) = &mut *projection {
            let [w, h] = run.script.size;
            p.aspect_ratio = w as f32 / h as f32;
        }
        let two = run.script.steps.iter().any(|s| s.other.is_some());
        if two && others.is_empty() {
            commands
                .entity(entity)
                .clone_and_spawn_with_opt_out(|builder| {
                    builder.deny::<(WorldCamera, bevy::audio::SpatialListener)>();
                })
                .insert((Other, RenderTarget::from(run.targets[1].clone())));
        }
    }
}

fn hold(run: Res<Run>, mut keys: ResMut<ButtonInput<KeyCode>>) {
    let step = run.script.steps.get(run.at).filter(|_| run.began);
    let wanted: Vec<KeyCode> = (step.iter())
        .flat_map(|s| &s.keys)
        .filter_map(|k| crate::world::key_code(k))
        .collect();
    for key in keys.get_pressed().copied().collect::<Vec<_>>() {
        if !wanted.contains(&key) {
            keys.release(key);
        }
    }
    for key in wanted {
        keys.press(key);
    }
}

/// Goes on to the next step when this one is over.
#[allow(clippy::too_many_arguments)]
fn step(
    mut run: ResMut<Run>,
    planets: Res<Planets>,
    drawn: Res<Drawn>,
    engine: NonSend<Engine>,
    mut effects: ResMut<PendingEffects>,
    mut outlook: ResMut<Outlook>,
    mut overlay: ResMut<Overlay>,
    mut rigs: Query<&mut CameraRig>,
    bodies: Query<(&PhysicsPose, Option<&bevy_rapier3d::prelude::Velocity>)>,
    mut exit: MessageWriter<AppExit>,
) {
    let run = &mut *run;
    if planets.all.is_empty() || !engine.running || drawn.sheets.is_empty() {
        run.waited += 1;
        if run.waited > 4000 {
            eprintln!("No planet came into the scene");
            exit.write(AppExit::error());
        }
        return;
    }
    let dt = 1.0 / run.script.fps as f32;
    let Some(step) = run.script.steps.get(run.at).cloned() else {
        run.after += 1;
        if run.after > 30 {
            exit.write(AppExit::Success);
        }
        return;
    };
    if !run.began {
        if step.settle && !drawn.sheets.values().all(|s| s.settled()) && run.waited < 3000 {
            run.waited += 1;
            if run.waited.is_multiple_of(50) {
                println!(
                    "{} waits: {:?}",
                    step.name,
                    drawn.sheets.values().map(|s| s.stats).collect::<Vec<_>>()
                );
            }
            return;
        }
        run.waited = 0;
        run.began = true;
        run.gone = 0.0;
        if let Some(way) = step.view {
            outlook.to = way;
            outlook.seconds = step.over.unwrap_or(step.seconds).max(0.1);
        }
        for (verb, args) in &step.blocks {
            effects.0.push(Effect::Verb {
                actor: run.script.player.clone(),
                verb: verb.clone(),
                args: args.clone(),
            });
        }
        if let Some([yaw, pitch]) = step.look {
            outlook.yaw = Some(yaw);
            for mut rig in &mut rigs {
                rig.0.pitch = pitch;
            }
        }
        if let Some(shown) = step.overlay {
            *overlay = Overlay {
                levels: shown.levels,
                seams: shown.seams,
                support: shown.support,
                gravity: shown.gravity,
            };
        }
        run.from = run.eye;
        if step.eye.is_none() && step.view.is_some() {
            run.from = None;
            run.eye = None;
        }
        if step.jump {
            motor::submit_input(
                &player(&engine, &run.script.player),
                [0.0; 3],
                true,
                true,
                false,
                false,
            );
        }
        let home = planets.home();
        run.walking = step.walk.map(from_lat_lon).or_else(|| {
            let [north, east] = step.walk_to?;
            let live = home?;
            let p = Vec3::new(east as f32, 0.0, -north as f32);
            live.local(p).try_normalize()
        });
        println!("{} at frame {}", step.name, run.frame);
        return;
    }
    run.gone += dt;
    let scene = &engine.project.active_scene().name;
    let low = step.until_low.is_some_and(|low| {
        let id = player(&engine, &run.script.player);
        let found = engine.entities.get(&id).and_then(|e| bodies.get(*e).ok());
        found.is_some_and(|(pose, speed)| {
            let over = planets
                .nearest(pose.0.translation)
                .map_or(f64::MAX, |n| n.1);
            over < low && speed.is_none_or(|v| v.linear.length() < 1.0)
        })
    });
    if run.gone >= step.seconds || low || step.until_scene == *scene {
        // The picture comes a frame or two after it is asked for, so the
        // eye stays where it is until then. It has to rest first too, or
        // its glide smears what is far off.
        if step.picture && run.held == 3 {
            run.pictures += 1;
        }
        run.held += 1;
        if step.picture && run.held < 8 {
            return;
        }
        run.held = 0;
        run.at += 1;
        run.began = false;
        run.walking = None;
    }
}

fn player(engine: &Engine, name: &str) -> String {
    (engine
        .project
        .actors
        .iter()
        // Whoever came along from another scene, too.
        .chain(engine.spawned.values())
        .find(|a| a.name == name || a.id == name))
    .map_or_else(|| name.to_string(), |a| a.id.clone())
}

fn walk(run: Res<Run>, planets: Res<Planets>, engine: NonSend<Engine>, poses: Query<&PhysicsPose>) {
    let Some(goal) = run.walking else {
        return;
    };
    let id = player(&engine, &run.script.player);
    let step = run.script.steps.get(run.at);
    let Some((live, here)) = planets
        .home()
        .zip((engine.entities.get(&id)).and_then(|e| poses.get(*e).ok().map(|p| p.0.translation)))
    else {
        return;
    };
    let up = live.local(here).normalize_or(bevy::math::DVec3::Y);
    let way = goal - up * goal.dot(up);
    let left = way.length() * live.ground.radius();
    let speed = f64::from(step.and_then(|s| s.speed).unwrap_or(4.0)).min(left * 3.0);
    let velocity = live.frame.turn * (way.normalize_or_zero() * speed);
    motor::walk(&id, velocity.as_vec3().to_array());
}

/// Puts the cameras that aren't the player's where they belong now.
fn eyes(
    mut run: ResMut<Run>,
    planets: Res<Planets>,
    mut main: Query<&mut Transform, (With<WorldCamera>, Without<Other>)>,
    mut other: Query<&mut Transform, With<Other>>,
) {
    let run = &mut *run;
    let (Some(live), Some(step)) = (planets.home(), run.script.steps.get(run.at)) else {
        if let (Some(eye), Ok(mut at)) = (run.eye, main.single_mut()) {
            *at = eye;
        }
        return;
    };
    if let Some(eye) = &step.eye {
        let goal = eye.pose(&planets, live);
        // A body is followed, not glided to.
        let glides = eye.look_body.is_empty() && step.seconds > 0.0;
        let t = if glides && run.from.is_some() {
            (run.gone / step.seconds).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let t = t * t * (3.0 - 2.0 * t);
        let from = run.from.unwrap_or(goal);
        run.eye = Some(super::outlook::glide(live, &from, &goal, t));
    }
    if let (Some(eye), Ok(mut at)) = (run.eye, main.single_mut()) {
        *at = eye;
    }
    if let (Some(eye), Ok(mut at)) = (&step.other, other.single_mut()) {
        *at = eye.pose(&planets, live);
    }
}

#[allow(clippy::too_many_arguments)]
fn shoot(
    mut run: ResMut<Run>,
    mut commands: Commands,
    planets: Res<Planets>,
    drawn: Res<Drawn>,
    solid: Res<Solid>,
    engine: NonSend<Engine>,
    poses: Query<&PhysicsPose>,
    speeds: Query<&bevy_rapier3d::prelude::Velocity>,
    cameras: Query<&Transform, With<WorldCamera>>,
    mut shot: Local<usize>,
) {
    let run = &mut *run;
    let took = run.last.elapsed();
    run.last = Instant::now();
    let Some(live) = planets.home().filter(|_| run.frame > 0 || run.began) else {
        return;
    };
    let over = |p: Vec3| live.over(live.local(p));
    let id = player(&engine, &run.script.player);
    let here = (engine.entities.get(&id))
        .and_then(|e| poses.get(*e).ok())
        .map(|p| p.0.translation);
    let sheet = drawn.sheets.get(&live.body);
    let name = run.script.steps.get(run.at).map_or("end", |s| &s.name);
    let record = Frame {
        frame: run.frame,
        step: name,
        milliseconds: took.as_secs_f64() * 1e3,
        eye: cameras.iter().next().map_or(0.0, |c| over(c.translation)),
        player: here.map_or(0.0, over),
        at: here.map_or([0.0; 2], |p| {
            blockloom_core::planet::kernel::sphere::lat_lon(live.local(p).normalize())
        }),
        grounded: motor::state_of(&id).is_some_and(|s| s.grounded),
        scene: &engine.project.active_scene().name,
        speed: (engine.entities.get(&id))
            .and_then(|e| speeds.get(*e).ok())
            .map_or(0.0, |v| v.linear.length()),
        system: planets.system.as_ref().zip(here).map(|(now, here)| {
            let light = blockloom_core::sense::read(|s| s.system.light(here.to_array()));
            let seconds = now.epoch.map_or(0.0, |e| e.seconds());
            (seconds, now.generation, light)
        }),
        picture: sheet.map(|s| s.stats).unwrap_or_default(),
        settled: drawn.sheets.values().all(|s| s.settled()),
        support: solid.stats,
        megabytes: memory(),
    };
    let _ = writeln!(
        run.log,
        "{}",
        serde_json::to_string(&record).unwrap_or_default()
    );
    let keep = |commands: &mut Commands, name: String| {
        for (target, end) in run.targets.iter().zip(["", "-b"]) {
            if end == "-b" && !run.script.steps.iter().any(|s| s.other.is_some()) {
                continue;
            }
            let path = run.out.join(format!("{name}{end}.png"));
            commands
                .spawn(Screenshot::image(target.clone()))
                .observe(save_to_disk(path));
        }
    };
    if run.script.film && run.frame.is_multiple_of(run.script.every.max(1)) {
        keep(&mut commands, format!("film-{:05}", run.frame));
    }
    if run.pictures > *shot {
        *shot = run.pictures;
        let name = &run.script.steps[run.at].name;
        keep(&mut commands, name.clone());
    }
    run.frame += 1;
}

/// Megabytes this process holds now. 0 where that can't be read.
fn memory() -> f64 {
    let text = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    let pages = text
        .split_whitespace()
        .nth(1)
        .and_then(|v| v.parse::<f64>().ok());
    pages.unwrap_or(0.0) * 4096.0 / 1e6
}

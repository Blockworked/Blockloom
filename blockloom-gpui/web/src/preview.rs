//! A local host for the block VM. It hosts only the plugins the player links
//! (see `hosted`); no scripts or network. The page keeps saves.
use std::collections::{HashMap, HashSet};

use blockloom_core::{
    animation::TweenEasing,
    components::{ActorComponent, CameraView},
    input::{ActionSense, InputAction, InputBinding, LiveInput, normalize_action, parse_binding},
    project::{Actor, Project, Scene},
    scene::{BodyKind, Visual},
    sense::{self, ActorSense, Sensors, TouchSense},
    vm::{Effect, Event, Vm},
};
use blockloom_plugin_api::schema::Stage;
use serde::Serialize;
use wasm_bindgen::prelude::*;

#[path = "cloud.rs"]
mod cloud;
#[path = "flipbook.rs"]
mod flipbook;
use flipbook::Player;
#[path = "director.rs"]
mod director;
#[path = "flat.rs"]
mod flat;
#[path = "hearing.rs"]
mod hearing;
#[path = "hosted.rs"]
mod hosted;
#[path = "lifetimes.rs"]
mod lifetimes;
#[path = "lightning.rs"]
mod lightning;
#[path = "native.rs"]
mod native;
#[path = "navigate.rs"]
mod navigate;
#[path = "parents.rs"]
mod parents;
#[path = "particles.rs"]
mod particles;
#[path = "physics.rs"]
mod physics;
#[path = "ragdoll.rs"]
mod ragdoll;
#[path = "saves.rs"]
mod saves;
#[path = "screen.rs"]
mod screen;
#[path = "scripts.rs"]
mod scripts;
#[path = "skeleton.rs"]
mod skeleton;
#[path = "smoke.rs"]
mod smoke;
#[path = "sprite_fx.rs"]
mod sprite_fx;
#[path = "surface.rs"]
mod surface;
#[path = "tilemap.rs"]
mod tilemap;
#[path = "touch.rs"]
mod touch;
#[path = "trails.rs"]
mod trails;
#[path = "tweens.rs"]
mod tweens;
#[path = "view.rs"]
mod view;
#[path = "view2d.rs"]
mod view2d;
#[path = "weather2d.rs"]
mod weather2d;

/// The steps a second Loom plays a world's `fixed_rate` at, with the most a
/// browser frame keeps up with.
const RATES: std::ops::RangeInclusive<f32> = 10. ..=240.;
const TOO_BUSY: &str = "Preview limit reached: reduce simultaneous scripts and messages";

struct Pad {
    axes: HashMap<String, f32>,
    buttons: HashSet<String>,
}

#[derive(Default)]
struct Motion {
    player: Player,
    limp: bool,
    doll: Option<ragdoll::Doll>,
    previous_position: Option<[f32; 3]>,
    travel: [f32; 3],
    look_target: Option<String>,
    orbit_yaw: Option<f32>,
    start: [f32; 3],
    checkpoint: Option<[f32; 3]>,
    velocity: [f32; 3],
    driven: [bool; 3],
    walk: [Option<f32>; 3],
    forces: Vec<(blockloom_core::physics::ForceMode, bool, [f32; 3])>,
    angular_velocity: [f32; 3],
    mass: f32,
    rebuild: bool,
    grounded: bool,
    touching: HashSet<String>,
    glide: Option<ActiveGlide>,
    tweens: tweens::Tweens,
    say: String,
}

impl Motion {
    fn for_scene(project: &Project, rigs: &skeleton::Rigs) -> HashMap<String, Self> {
        project
            .actors
            .iter()
            .map(|a| {
                let state = Self {
                    player: Player::boot(a, rigs),
                    start: a.placement().position,
                    ..Default::default()
                };
                (a.id.clone(), state)
            })
            .collect()
    }
}

struct ActiveGlide {
    from: [f32; 3],
    to: [f32; 3],
    duration: f32,
    elapsed: f32,
    easing: TweenEasing,
}

#[derive(Serialize)]
struct FrameActor<'a> {
    id: &'a str,
    /// A clone's authored actor, whose terrain and animation it shares.
    #[serde(skip_serializing_if = "Option::is_none")]
    of: Option<&'a str>,
    name: &'a str,
    components: Vec<&'a ActorComponent>,
    say: &'a str,
    #[serde(rename = "orbitYaw", skip_serializing_if = "Option::is_none")]
    orbit_yaw: Option<f32>,
    #[serde(rename = "lookTarget", skip_serializing_if = "Option::is_none")]
    look_target: Option<&'a str>,
    /// How far a crouch has pulled a first-person eye down, in metres, for
    /// a camera that follows the stance.
    #[serde(skip_serializing_if = "Option::is_none")]
    crouch: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sprite: Option<usize>,
    #[serde(rename = "spriteClip", skip_serializing_if = "Option::is_none")]
    sprite_clip: Option<usize>,
    #[serde(rename = "spriteFade", skip_serializing_if = "Option::is_none")]
    sprite_fade: Option<(usize, usize, f32)>,
    #[serde(rename = "rigPose", skip_serializing_if = "Option::is_none")]
    rig_pose: Option<skeleton::Pose>,
    #[serde(rename = "modelPose", skip_serializing_if = "Option::is_none")]
    model_pose: Option<Vec<(&'a str, f32, f32)>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    doll: Option<&'a ragdoll::Doll>,
    #[serde(rename = "tileTime", skip_serializing_if = "Option::is_none")]
    tile_time: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    particles: Option<particles::Draw>,
    /// A running `pop`: the x and y scale it multiplies into the drawn size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pop: Option<[f32; 2]>,
}

#[wasm_bindgen]
pub struct Preview {
    project: Project,
    original: Option<Scene>,
    pending: Option<usize>,
    scene_index: usize,
    environment_changed: bool,
    director: director::Clock,
    cloud_layers: blockloom_core::cloud_layers::CloudLayerOverrides,
    tracing_available: bool,
    vm: Vm,
    physics: Option<physics::Simulation>,
    flat: Option<flat::Simulation>,
    maps: tilemap::Maps,
    audio: crate::audio::Mixer,
    hearing: hearing::Hearing,
    controllers: blockloom_core::physics::controller::ControllerState,
    rigs: skeleton::Rigs,
    motion: HashMap<String, Motion>,
    parents: parents::Links,
    emitters: particles::Emitters,
    input: LiveInput,
    /// The actions held last tick, lowercased.
    held_actions: HashSet<String>,
    touches: Vec<TouchSense>,
    touch_started: bool,
    pointer: PointerLock,
    saves: saves::Saves,
    /// Pointer motion since the last tick, in pixels, y down.
    mouse_delta: [f32; 2],
    /// Mouse buttons held, or pressed since the last frame, by name.
    mouse_buttons: HashSet<String>,
    /// The first standard gamepad, as the page last sampled it.
    pad: Option<Pad>,
    /// What `set render setting` and `set shadow distance` chose this run.
    quality: blockloom_core::quality::Settings,
    shadow_distance: Option<f32>,
    connected: [bool; 7],
    /// The linked plugins the project uses, and what they made since the page last looked.
    hosted: hosted::Hosted,
    scripts: scripts::Scripts,
    /// The game's packed files by served path, for plugins and scripts.
    files: std::collections::BTreeMap<String, Vec<u8>>,
    /// Empty slots deleted actors left, which the page never sees.
    gone: HashSet<String>,
    /// Each clone's authored actor, for the parts the page keeps.
    clone_of: HashMap<String, String>,
    /// The actor each actor last cloned or made, for `new actor`.
    last_created: HashMap<String, String>,
    removed: usize,
    /// The 2D camera, framed as desktop Play frames it.
    view2d: view2d::View2d,
    nav: navigate::Nav,
    /// The last drawn frame's 2D view: centre and pixels per world unit.
    view: Option<[f32; 3]>,
    /// The fixed colliders of solid plugin meshes, by plugin and mesh name.
    solids: std::collections::BTreeMap<(String, String), rapier3d::prelude::ColliderHandle>,
    time: f64,
    wall: f64,
    remainder: f64,
    speed: f64,
    /// Drawn frames left to hold the world still after `hitstop`.
    hitstop: u32,
    screen: screen::Screen,
    /// The scene's interface at play: the core lays it out and draws it,
    /// the page paints the list.
    ui: blockloom_ui::Player,
    /// The last interface paint the page hasn't taken, as JSON.
    ui_paint: Option<String>,
    /// The automatic touch controls as last painted.
    controls_paint: Vec<serde_json::Value>,
    /// An online room brings its own pad, so none are drawn there.
    online: bool,
    /// Raw key codes held last frame, for the interface's D-pad.
    ui_keys: HashSet<String>,
    sprite_fx: sprite_fx::SpriteFx,
    trails: trails::Trails,
    smoke: smoke::Smoke,
    smoke_alpha: Vec<u8>,
    lightning: lightning::Storm,
    motes: weather2d::Motes,
    /// `bind` and `clear bindings` remaps for the run, by lowercased action.
    bindings: HashMap<String, Vec<InputBinding>>,
    /// The last `rumble gamepad` this frame: 0..1 strength and seconds.
    rumble: Option<[f32; 2]>,
    /// One fixed step: the world's fixed rate when play began, as desktop
    /// sets its clock once.
    dt: f64,
}

#[wasm_bindgen]
impl Preview {
    #[wasm_bindgen(constructor)]
    pub fn new(project: &str) -> Result<Preview, JsValue> {
        if project.len() > crate::backend::DOCUMENT_BYTES {
            return Err(TOO_BUSY.into());
        }
        let mut project: Project = serde_json::from_str(project)
            .map_err(|_| JsValue::from_str("Invalid preview project: reopen the draft"))?;
        if !(1..=16).contains(&project.scenes.len())
            || project.scenes.iter().any(|s| {
                !(1..=128).contains(&s.actors.len())
                    || s.actors
                        .iter()
                        .map(|a| a.components.colliders().count())
                        .sum::<usize>()
                        > 128
                    || !tilemap::valid(s)
                    || s.actors.iter().any(|a| {
                        a.components
                            .animation()
                            .is_some_and(|spec| !flipbook::within_limits(spec))
                    })
                    || s.actors.iter().map(|a| a.strands.len()).sum::<usize>() > 256
            })
        {
            return Err(TOO_BUSY.into());
        }
        for scene in &project.scenes {
            let rules = &scene.world.soundscape.hearing;
            if !rules.is_empty() {
                if !scene.world.mode.is_3d() {
                    return Err(
                        "Hearing in web Preview needs a 3D scene: use desktop Play for 2D".into(),
                    );
                }
                blockloom_core::hearing::validate(rules, true)
                    .map_err(|reason| JsValue::from_str(&reason))?;
            }
        }
        let scene_index = project
            .scenes
            .iter()
            .position(|scene| scene.id == project.active_scene)
            .ok_or("Missing scene: choose an existing scene")?;
        let mut vm = Vm::new();
        vm.load(&project);
        vm.fire(Event::Started);
        vm.fire(Event::SceneStarted);
        let rigs = skeleton::load(&project)?;
        let parents = parents::Links::new(&mut project);
        let motion = Motion::for_scene(&project, &rigs);
        let emitters = particles::Emitters::new(&project);
        let mut preview = Self {
            physics: project.world.mode.is_3d().then(Default::default),
            flat: (!project.world.mode.is_3d()).then(Default::default),
            maps: tilemap::Maps::new(&project),
            audio: crate::audio::Mixer::new(&project),
            hearing: hearing::Hearing::new(&project),
            controllers: Default::default(),
            original: (project.scenes.len() > 1).then(|| project.active_scene().clone()),
            pending: None,
            scene_index,
            environment_changed: false,
            director: director::Clock::new(&project.world),
            cloud_layers: Default::default(),
            tracing_available: false,
            pointer: PointerLock::default(),
            saves: Default::default(),
            mouse_delta: [0.; 2],
            mouse_buttons: HashSet::new(),
            pad: None,
            quality: {
                let mut quality = project.settings.quality.clone();
                quality.normalize();
                quality
            },
            shadow_distance: None,
            project,
            vm,
            motion,
            parents,
            emitters,
            rigs,
            input: LiveInput::default(),
            held_actions: HashSet::new(),
            touches: Vec::new(),
            touch_started: false,
            connected: [false; 7],
            hosted: Default::default(),
            scripts: Default::default(),
            files: Default::default(),
            gone: Default::default(),
            clone_of: Default::default(),
            last_created: Default::default(),
            removed: 0,
            view2d: Default::default(),
            nav: Default::default(),
            view: None,
            solids: Default::default(),
            time: 0.,
            wall: 0.,
            remainder: 0.,
            speed: 1.,
            hitstop: 0,
            screen: Default::default(),
            ui: Default::default(),
            ui_paint: None,
            controls_paint: Vec::new(),
            online: false,
            ui_keys: HashSet::new(),
            sprite_fx: Default::default(),
            trails: Default::default(),
            smoke: Default::default(),
            smoke_alpha: Vec::new(),
            lightning: Default::default(),
            motes: Default::default(),
            bindings: HashMap::new(),
            rumble: None,
            dt: 0.,
        };
        let rate = preview.project.world.fixed_rate;
        preview.dt = 1. / f64::from(if RATES.contains(&rate) { rate } else { 60. });
        preview.files = hosted::files(&preview.project);
        preview.scripts = scripts::Scripts::open(&preview.project, &preview.files);
        hosted::set_files(preview.files.clone());
        preview.hosted = hosted::Hosted::open(&preview.project, &mut preview.vm);
        preview.load_interface();
        Ok(preview)
    }

    /// The canvas size in CSS pixels, which the 2D view's zoom and bounds read.
    #[wasm_bindgen(js_name = setViewport)]
    pub fn set_viewport(&mut self, width: f32, height: f32) {
        self.view2d.set_viewport(width, height);
    }

    /// The interface overlay's size in CSS pixels and the device's pixel
    /// ratio, which the core lays the screens out for.
    #[wasm_bindgen(js_name = setUiViewport)]
    pub fn set_ui_viewport(&mut self, width: f32, height: f32, scale: f32) {
        let finite = |n: f32, low: f32| if n.is_finite() { n.max(low) } else { low };
        let scale = finite(scale, 0.25).min(8.);
        let physical = [width, height].map(|n| (finite(n, 1.) * scale).round().min(16384.) as u32);
        self.ui.set_viewport(
            blockloom_ui::Viewport {
                physical,
                scale_factor: scale,
            },
            [0.; 4],
        );
    }

    /// The mouse over the overlay in CSS pixels, before `click` and `step`:
    /// off the page when `inside` is false. A press the interface takes is
    /// kept from the world.
    #[wasm_bindgen(js_name = uiPointer)]
    pub fn ui_pointer(&mut self, x: f32, y: f32, down: bool, inside: bool) {
        let point = (inside && x.is_finite() && y.is_finite()).then_some([x, y]);
        self.ui.mouse(point, down);
    }

    /// A wheel over the overlay at a point in CSS pixels, `dy` CSS pixels
    /// down, for the list under it.
    #[wasm_bindgen(js_name = uiWheel)]
    pub fn ui_wheel(&mut self, x: f32, y: f32, dy: f32) {
        if x.is_finite() && y.is_finite() && dy.is_finite() {
            self.ui.wheel([x, y], dy.clamp(-10000., 10000.));
        }
    }

    /// How much bigger the person wants text, 1 to 2, from their browser's
    /// font size.
    #[wasm_bindgen(js_name = setUiTextScale)]
    pub fn set_ui_text_scale(&mut self, scale: f32) {
        self.ui.set_text_scale(scale);
    }

    /// Whether the person plays by touch, before a finger or a key says so:
    /// it shows the touch controls and touch-only widgets.
    #[wasm_bindgen(js_name = setUiTouch)]
    pub fn set_ui_touch(&mut self, in_use: bool) {
        self.ui.set_touch(in_use);
    }

    /// Keys and an input method's text for the focused input, as
    /// `blockloom_ui::play::edit_json` reads them.
    #[wasm_bindgen(js_name = uiEdit)]
    pub fn ui_edit(&mut self, edits: &str) -> Result<(), JsValue> {
        let edits = blockloom_ui::play::edit_json(edits)
            .ok_or_else(|| JsValue::from_str("Invalid interface typing: restart the preview"))?;
        self.ui.edit(&edits);
        Ok(())
    }

    /// What the screen reader mirror asked for: an AccessKit action request
    /// as JSON, its `targetNode` a string as [`Self::interface`] gave it.
    #[wasm_bindgen(js_name = uiAct)]
    pub fn ui_act(&mut self, request: &str) -> Result<(), JsValue> {
        if request.len() > 4096 {
            return Err("Invalid interface action: restart the preview".into());
        }
        let request = blockloom_ui::play::action_json(request)
            .ok_or_else(|| JsValue::from_str("Invalid interface action: restart the preview"))?;
        self.ui.act(&request);
        Ok(())
    }

    /// The interface's paint since the page last asked, or nothing when it
    /// is the same: `{scale, items, access, typing}`, as
    /// `blockloom_ui::play::paint_json` lays the items out, with the
    /// AccessKit tree for the mirror and the focused input's box in CSS
    /// pixels, `[x, y, width, height]`, while one holds the keyboard.
    pub fn interface(&mut self) -> Option<String> {
        self.ui_paint.take()
    }

    /// The last frame's 2D view as JSON `[x, y, zoom]`, zoom in pixels per
    /// world unit, or nothing when the page frames the scene itself.
    #[wasm_bindgen(js_name = view2d)]
    pub fn view_2d(&self) -> Option<String> {
        self.view.and_then(|v| serde_json::to_string(&v).ok())
    }

    /// Plugin mesh changes since the last call, as JSON: `put` adds or
    /// replaces a mesh by plugin and id, `remove` drops one, `visibility`
    /// shows or hides one and `clear` drops them all.
    #[wasm_bindgen(js_name = takePluginMeshes)]
    pub fn take_plugin_meshes(&mut self) -> Option<String> {
        if self.hosted.meshes.is_empty() {
            return None;
        }
        serde_json::to_string(&std::mem::take(&mut self.hosted.meshes)).ok()
    }

    /// Run log lines since the last call, as a JSON list of strings.
    #[wasm_bindgen(js_name = takeLog)]
    pub fn take_log(&mut self) -> Option<String> {
        self.hosted.log.append(&mut self.scripts.log);
        if self.hosted.log.is_empty() {
            return None;
        }
        serde_json::to_string(&std::mem::take(&mut self.hosted.log)).ok()
    }

    // Keep presses until a fixed tick runs, including taps between rendered frames.
    #[wasm_bindgen(js_name = setTouches)]
    pub fn set_touches(&mut self, sample: &str) -> Result<(), JsValue> {
        const INVALID: &str = "Invalid touch input: restart the preview";
        if sample.len() > 2048 {
            return Err(INVALID.into());
        }
        let (points, started): (Vec<TouchSense>, Option<bool>) =
            serde_json::from_str(sample).map_err(|_| JsValue::from_str(INVALID))?;
        if points.len() > 16
            || points
                .iter()
                .any(|p| !p.position.iter().all(|v| v.is_finite()))
        {
            return Err(INVALID.into());
        }
        // A finger on a touch control is never the game's.
        self.touches = points;
        self.touches.retain(|p| !self.ui.thumbs().claims(p.id));
        let landed = self.ui.landed().unwrap_or(true);
        // Loss of focus cancels pending presses as well as held contacts.
        self.touch_started =
            started.is_some_and(|pressed| (pressed && landed) || self.touch_started);
        Ok(())
    }

    // The canvas raycasts locally. Only IDs from this project can trigger a hat.
    /// `finger` is the one that clicked, or nothing for the mouse.
    pub fn click(&mut self, actor: &str, finger: Option<u32>) {
        // A press the interface took never reaches the world, as on desktop.
        let taken = match finger {
            Some(finger) => self.ui.took(finger.into()),
            None => self.ui.took_press,
        };
        if taken {
            return;
        }
        if self.vm.pending_events().len() < 128 && self.motion.contains_key(actor) {
            self.vm.fire(Event::Click {
                actor: actor.to_owned(),
            });
        }
    }

    #[wasm_bindgen(js_name = sceneIndex)]
    pub fn scene_index(&self) -> usize {
        self.scene_index
    }

    #[wasm_bindgen(js_name = setTracingAvailable)]
    pub fn set_tracing_available(&mut self, supported: bool) {
        // A later scene can be 3D even when the host starts with a 2D menu.
        self.tracing_available = supported;
    }

    // The host retains the last environment until another block or scene changes it.
    pub fn environment(&mut self) -> Option<String> {
        if !std::mem::take(&mut self.environment_changed) {
            return None;
        }
        let world = &self.project.world;
        let layers: Vec<_> = world
            .cloud_layers
            .iter()
            .map(|l| [l.coverage, l.opacity, l.contrast, l.altitude, l.spin])
            .collect();
        serde_json::to_string(&(
            &world.post,
            &world.fog,
            &world.lighting.ray_tracing,
            director::snapshot(world),
            layers,
            (
                self.quality.preset,
                self.quality.resolution_scale,
                self.shadow_distance,
            ),
        ))
        .ok()
    }

    /// Whether the page should hold the pointer. A browser grants the lock
    /// only inside a click, so the page asks on the next one.
    #[wasm_bindgen(js_name = wantsPointerLock)]
    pub fn wants_pointer_lock(&self) -> bool {
        self.pointer.wanted
    }

    /// The page reports whether it holds the pointer, which Escape can end.
    #[wasm_bindgen(js_name = setPointerLocked)]
    pub fn set_pointer_locked(&mut self, held: bool) {
        self.pointer.held = held;
    }

    /// The page's copy of this game's saves, every slot. Given once,
    /// before the first step, so the default slot is loaded before any
    /// strand reads a variable.
    #[wasm_bindgen(js_name = loadSaves)]
    pub fn load_saves(&mut self, saves: &str) -> Result<(), JsValue> {
        self.saves
            .load(saves, &self.project, &self.vm)
            .map_err(JsValue::from_str)
    }

    /// Every slot again after a block saved, cleared or deleted one, for
    /// the page to store. None when nothing changed since the last ask.
    #[wasm_bindgen(js_name = takeSaves)]
    pub fn take_saves(&mut self) -> Option<String> {
        self.saves.take()
    }

    /// Letterbox bars, the fade wash and the 3D camera shake, as
    /// `screen::Screen::snapshot` lays them out. None while nothing shows.
    pub fn screen(&mut self) -> Option<String> {
        let three_d = self.project.world.mode.is_3d();
        self.screen
            .snapshot(three_d)
            .and_then(|s| serde_json::to_string(&s).ok())
    }

    /// The last `rumble gamepad` since the page asked: `[strength 0..1,
    /// seconds]`, `[0, 0]` to stop. None when no block rumbled.
    #[wasm_bindgen(js_name = takeRumble)]
    pub fn take_rumble(&mut self) -> Option<String> {
        self.rumble
            .take()
            .and_then(|r| serde_json::to_string(&r).ok())
    }

    /// Floating numbers in the world, as `sprite_fx::SpriteFx::floaters`
    /// lays them out.
    pub fn floaters(&mut self) -> Option<String> {
        self.sprite_fx.floaters()
    }

    /// The Trail component's fading ghosts, as `trails::Trails::snapshot`
    /// lays them out.
    pub fn ghosts(&mut self) -> Option<String> {
        self.trails.snapshot()
    }

    /// `puff smoke`'s puffs, as `smoke::Smoke::snapshot` lays them out:
    /// the list, then each puff's alpha, read with `smoke_alpha`.
    pub fn smoke(&mut self) -> Option<String> {
        let (list, alpha) = self.smoke.snapshot()?;
        self.smoke_alpha = alpha;
        Some(list)
    }

    #[wasm_bindgen(js_name = smokeAlpha)]
    pub fn smoke_alpha(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.smoke_alpha)
    }

    /// The lightning flash as JSON `[level, pulse, color]`: the 2D
    /// background washes towards the color, as desktop's does.
    pub fn lightning(&mut self) -> Option<String> {
        self.lightning.snapshot(&self.project.world.lightning)
    }

    /// The 2D weather's motes, seven floats each as `weather2d::Motes`
    /// lays them out, then once an empty list when they stop.
    pub fn motes(&mut self) -> Option<Vec<f32>> {
        self.motes.snapshot()
    }

    /// The built-in thunder's samples, mono 16-bit at 22050 a second, once
    /// before the first audio frame that plays it. Thunder voices have an
    /// empty name.
    #[wasm_bindgen(js_name = thunderSound)]
    pub fn thunder_sound(&mut self) -> Option<Vec<i16>> {
        self.lightning.take_sound()
    }

    pub fn audio(&mut self) -> Option<String> {
        self.audio.snapshot(&self.project, false)
    }

    /// Changed local announcements only. Empty JSON array when the last one expires.
    pub fn captions(&mut self) -> Option<String> {
        self.hearing.snapshot()
    }

    /// Optional parametric room and sends. Voice snapshots keep their existing shapes.
    #[wasm_bindgen(js_name = audioRoom)]
    pub fn audio_room(&mut self) -> Option<String> {
        self.audio.room_snapshot(&self.project)
    }

    /// The versioned frame includes source time for interrupted Web Audio contexts.
    #[wasm_bindgen(js_name = audioV2)]
    pub fn audio_v2(&mut self) -> Option<String> {
        self.audio.snapshot(&self.project, true)
    }

    /// Relative drag and scroll input. Movement uses the same yaw as the renderer.
    pub fn orbit(&mut self, dx: f32, dy: f32, scroll: f32) {
        if ![dx, dy, scroll].iter().all(|x| x.is_finite()) {
            return;
        }
        let (dx, dy) = (dx.clamp(-4096., 4096.), dy.clamp(-4096., 4096.));
        // `mouse delta` reads motion even while paused, for menus.
        self.mouse_delta = [
            (self.mouse_delta[0] + dx).clamp(-4096., 4096.),
            (self.mouse_delta[1] + dy).clamp(-4096., 4096.),
        ];
        if !self.vm.is_paused() {
            self.look([dx, dy], [0.; 2], 0., scroll);
        }
    }

    /// Mouse buttons held over the game, by name (`left`, `right`,
    /// `middle`). The page keeps a press until a frame has seen it.
    #[wasm_bindgen(js_name = setMouseButtons)]
    pub fn set_mouse_buttons(&mut self, buttons: &str) -> Result<(), JsValue> {
        const INVALID: &str = "Invalid mouse input: restart the preview";
        if buttons.len() > 256 {
            return Err(INVALID.into());
        }
        let buttons: Vec<String> =
            serde_json::from_str(buttons).map_err(|_| JsValue::from_str(INVALID))?;
        self.mouse_buttons = buttons
            .into_iter()
            .filter(|b| blockloom_core::input::MOUSE_BUTTONS.contains(&b.as_str()))
            .collect();
        Ok(())
    }

    /// The first standard gamepad: `{"axes": {"leftstickx": 0.5, ...},
    /// "buttons": ["south", ...]}` in the desktop's names with stick Y up,
    /// or `null` with none connected.
    #[wasm_bindgen(js_name = setGamepad)]
    pub fn set_gamepad(&mut self, sample: &str) -> Result<(), JsValue> {
        const INVALID: &str = "Invalid gamepad input: restart the preview";
        if sample.len() > 2048 {
            return Err(INVALID.into());
        }
        #[derive(serde::Deserialize)]
        struct Sample {
            axes: HashMap<String, f32>,
            buttons: Vec<String>,
        }
        let sample: Option<Sample> =
            serde_json::from_str(sample).map_err(|_| JsValue::from_str(INVALID))?;
        let pad = match sample {
            None => None,
            Some(sample) => {
                use blockloom_core::input::{GAMEPAD_AXES, GAMEPAD_BUTTONS};
                let axes = sample
                    .axes
                    .into_iter()
                    .filter(|(name, v)| GAMEPAD_AXES.contains(&name.as_str()) && v.is_finite())
                    .map(|(name, v)| (name, v.clamp(-1., 1.)))
                    .collect();
                let buttons = sample
                    .buttons
                    .into_iter()
                    .filter(|name| GAMEPAD_BUTTONS.contains(&name.as_str()))
                    .collect();
                Some(Pad { axes, buttons })
            }
        };
        if pad.as_ref().is_some_and(|pad| pad.used_since(&self.pad)) {
            self.ui.set_touch(false);
        }
        self.pad = pad;
        Ok(())
    }

    pub fn step(&mut self, seconds: f64, keys: &str) -> Result<String, JsValue> {
        self.step_frame(seconds, keys, &[])
    }

    // The trusted host passes an empty array for an idle guest and null for an empty seat.
    #[wasm_bindgen(js_name = stepOnline)]
    pub fn step_online(
        &mut self,
        seconds: f64,
        keys: &str,
        guest_keys: &str,
    ) -> Result<String, JsValue> {
        if !self.project.multiplayer.enabled {
            return Err("Multiplayer is off: enable it before starting an online game".into());
        }
        if guest_keys.len() > 128 {
            return Err(INVALID_KEYS.into());
        }
        self.online = true;
        let codes =
            serde_json::from_str(guest_keys).map_err(|_| JsValue::from_str(INVALID_KEYS))?;
        let guest = parse_guest(codes).ok_or_else(|| JsValue::from_str(INVALID_KEYS))?;
        self.step_frame(seconds, keys, &[guest])
    }

    // Position in the list assigns the player number. Keep holes on disconnect.
    #[wasm_bindgen(js_name = stepRoom)]
    pub fn step_room(&mut self, seconds: f64, keys: &str, seats: &str) -> Result<String, JsValue> {
        let settings = &self.project.multiplayer;
        if !settings.enabled {
            return Err("Multiplayer is off: enable it before starting an online game".into());
        }
        if seats.len() > 1024 {
            return Err(INVALID_KEYS.into());
        }
        self.online = true;
        let inputs: Vec<Option<Vec<String>>> =
            serde_json::from_str(seats).map_err(|_| JsValue::from_str(INVALID_KEYS))?;
        // Older two-player web projects saved the native default of eight guests.
        let capacity = match settings.max_guests {
            1..=7 => settings.max_guests,
            _ => 1,
        };
        if inputs.len() != capacity {
            return Err("Room size mismatch: reopen the game".into());
        }
        let guests = inputs
            .into_iter()
            .map(parse_guest)
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| JsValue::from_str(INVALID_KEYS))?;
        self.step_frame(seconds, keys, &guests)
    }
}

#[derive(Default)]
struct PointerLock {
    wanted: bool,
    offered: bool,
    held: bool,
}

/// Mirrors the desktop runtime: an enabled look player camera on a camera.
fn wants_lock(project: &Project) -> bool {
    project.actors.iter().any(|a| {
        a.components.camera().is_some()
            && a.components
                .player_camera()
                .is_some_and(|spec| spec.enabled && spec.look)
    })
}

const INVALID_KEYS: &str = "Invalid guest controls: reconnect the player";

fn parse_guest(codes: Option<Vec<String>>) -> Option<Option<HashSet<String>>> {
    let Some(codes) = codes else {
        return Some(None);
    };
    let mut keys = HashSet::new();
    for code in codes {
        if !matches!(
            code.as_str(),
            "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" | "Space"
        ) || !keys.insert(key_name(&code))
        {
            return None;
        }
    }
    Some(Some(keys))
}

impl Preview {
    /// Turns and zooms the first player's camera rig: mouse in pixels with
    /// y down, the stick with y up over `dt` seconds.
    fn look(&mut self, mouse: [f32; 2], stick: [f32; 2], dt: f32, scroll: f32) {
        let Some(a) = self.project.actors.iter_mut().find(|a| {
            a.components
                .player_camera()
                .is_some_and(|p| p.enabled && p.player == 0)
        }) else {
            return;
        };
        let (Some(rig), Some(mut camera)) =
            (a.components.player_camera(), a.components.camera().copied())
        else {
            return;
        };
        if !rig.validate().is_empty() {
            return;
        }
        let motion = self.motion.get_mut(&a.id).unwrap();
        camera.distance = rig.zoomed(camera.distance, scroll.clamp(-10., 10.));
        if !rig.look {
            // The view stays behind the body, as on desktop.
            a.components.insert(ActorComponent::Camera { camera });
            return;
        }
        let turn = rig.look_turn(mouse, stick, dt);
        let start = motion
            .orbit_yaw
            .unwrap_or_else(|| a.components.placement().rotation[1]);
        let (yaw, pitch) = rig.turned(camera.view, start, camera.pitch, turn);
        camera.pitch = pitch;
        motion.orbit_yaw = Some(yaw);
        if rig.turn_body && camera.view == CameraView::FirstPerson {
            a.components.placement_mut().rotation = [0., yaw, 0.];
        }
        a.components.insert(ActorComponent::Camera { camera });
        let (sin, cos) = yaw.to_radians().sin_cos();
        let world = &mut self.project.world.camera;
        world.position = [
            world.look_at[0] + sin * camera.distance,
            world.look_at[1],
            world.look_at[2] + cos * camera.distance,
        ];
    }

    /// A look rig's view yaw in degrees, apart from the body's own turn.
    fn look_yaw(&self, id: &str) -> Option<f32> {
        let a = self.project.actor(id)?;
        a.components
            .player_camera()
            .filter(|rig| rig.enabled && rig.look)?;
        Some(
            self.motion
                .get(id)
                .and_then(|m| m.orbit_yaw)
                .unwrap_or(a.placement().rotation[1]),
        )
    }

    fn step_frame(
        &mut self,
        seconds: f64,
        keys: &str,
        guests: &[Option<HashSet<String>>],
    ) -> Result<String, JsValue> {
        if !seconds.is_finite() || keys.len() > 4096 {
            return Err("Invalid preview input: restart the preview".into());
        }
        let codes: Vec<String> = serde_json::from_str(keys)
            .map_err(|_| JsValue::from_str("Invalid keys: restart the preview"))?;
        let mut keys: HashSet<_> = codes.iter().take(64).map(|s| key_name(s)).collect();
        self.ui_input(&codes);
        keys.extend(self.ui.thumbs().keys.iter().cloned());
        // Never simulate a hidden tab's entire backlog on the next frame.
        self.remainder = (self.remainder + seconds.max(0.)).min((4. * self.dt).max(4. / 60.));
        // A hitstop holds every world step for its frames, as desktop stops
        // its virtual clock, and drops the time it held.
        if self.hitstop > 0 {
            self.hitstop -= 1;
            self.remainder = 0.;
        }
        let mut ticked = false;
        while self.remainder >= self.dt {
            ticked = true;
            self.remainder -= self.dt;
            let mut controllers = std::mem::take(&mut self.controllers);
            let result = controllers.scope(|| self.tick(&keys, guests));
            self.controllers = controllers;
            result?;
            if self.hitstop > 0 {
                self.remainder = 0.;
            }
        }
        if ticked {
            self.ui.ticked();
        }
        // Plugins see each drawn frame, paused or not, as on desktop.
        let paused = self.vm.is_paused();
        for stage in [Stage::RenderExtraction, Stage::Presentation] {
            self.hosted
                .stage(stage, seconds, paused, &self.project, &mut self.vm);
        }
        match self.view2d.hitstop(seconds, self.vm.is_paused()) {
            Some(true) => self.vm.set_paused(true),
            Some(false) => self.vm.set_paused(false),
            None => {}
        }
        let drawn = seconds.clamp(0., 0.1) as f32;
        self.ui_frame(drawn);
        self.view = self.view2d.frame(&self.project, drawn);
        // Desktop shakes a 2D camera on its plane only.
        self.screen.step(drawn);
        self.sprite_fx.step(drawn);
        if let Some(view) = &mut self.view
            && !self.project.world.mode.is_3d()
        {
            let (offset, _) = self.screen.shake();
            view[0] += offset[0];
            view[1] += offset[1];
        }
        // Strikes play out on the drawn frames in virtual time, as desktop's do.
        let lit = if self.vm.is_paused() {
            0.
        } else {
            drawn * self.speed as f32
        };
        // A scene the page frames itself keeps desktop's camera at the origin.
        let camera = self.view.map_or([0.; 2], |v| [v[0], v[1]]);
        for gain in self
            .lightning
            .step(&self.project.world.lightning, lit, camera)
        {
            self.audio.thunder(gain);
        }
        // Desktop's 2D rain, snow and leaves follow the weather blend, not
        // `set precipitation`, on the real clock.
        if !self.project.world.mode.is_3d() {
            let world = &self.project.world;
            let dials = world.wind.dials(&Default::default());
            let wind = world
                .wind
                .sample(&dials, self.time as f32, [0.; 3], true, &[]);
            self.motes
                .step(drawn, &self.director.weather_now(), wind[0]);
        }
        let frame: Vec<_> = self
            .project
            .actors
            .iter()
            .enumerate()
            .filter(|(_, a)| !self.gone.contains(&a.id))
            .map(|(i, a)| {
                let motion = &self.motion[&a.id];
                FrameActor {
                    id: &a.id,
                    of: self.clone_of.get(&a.id).map(String::as_str),
                    name: &a.name,
                    // Keep solver configuration out of the frame. The host restores static terrain.
                    components: a
                        .components
                        .iter()
                        .filter(|c| {
                            !matches!(
                                c.name(),
                                "Animation"
                                    | "Terrain"
                                    | "Rigidbody"
                                    | "Collider"
                                    | "Joint"
                                    | "Constraint"
                                    | "CharacterController"
                                    | "CharacterMotor"
                            )
                        })
                        .collect(),
                    say: &motion.say,
                    // The web renderer expects clockwise degrees for orbitYaw.
                    orbit_yaw: a
                        .components
                        .player_camera()
                        .filter(|c| c.enabled && c.look)
                        .map(|_| -motion.orbit_yaw.unwrap_or(a.placement().rotation[1])),
                    look_target: motion.look_target.as_deref().filter(|_| !motion.limp),
                    crouch: a
                        .components
                        .player_camera()
                        .filter(|c| c.enabled && c.eye_follows_stance)
                        .and(a.components.character_controller())
                        .zip(self.physics.as_ref().and_then(|p| p.controller_height(i)))
                        .map(|(standing, live)| (standing.height - live).max(0.))
                        .filter(|drop| *drop > 1e-4),
                    sprite: motion.player.index.map(|_| motion.player.frame),
                    sprite_clip: motion.player.index,
                    sprite_fade: motion.player.fading(a),
                    rig_pose: motion.player.rig_pose(a),
                    model_pose: motion.player.model_pose(a),
                    doll: motion.doll.as_ref(),
                    tile_time: match a.visual() {
                        Some(Visual::Tilemap { tilemap }) if !tilemap.animations.is_empty() => {
                            Some(self.time)
                        }
                        _ => None,
                    },
                    particles: self.emitters.draw(&self.project, &a.id),
                    pop: self.sprite_fx.pop_of(&a.id),
                }
            })
            .collect();
        // Desktop stamps and fades ghosts on its scaled game clock.
        self.trails.step(
            drawn * self.speed as f32,
            self.vm.is_paused(),
            frame.iter().map(|f| trails::Drawn {
                id: f.id,
                components: &f.components,
                sprite: f.sprite,
                clip: f.sprite_clip,
            }),
        );
        serde_json::to_string(&frame)
            .map_err(|_| "Unable to draw the scene: restart the preview".into())
    }
}

fn key_name(code: &str) -> String {
    match code {
        "ArrowUp" => "up arrow",
        "ArrowDown" => "down arrow",
        "ArrowLeft" => "left arrow",
        "ArrowRight" => "right arrow",
        "ControlLeft" | "ControlRight" => "control",
        "ShiftLeft" | "ShiftRight" => "shift",
        "AltLeft" | "AltRight" => "alt",
        other => other
            .strip_prefix("Key")
            .or_else(|| other.strip_prefix("Digit"))
            .unwrap_or(other),
    }
    .to_lowercase()
}

impl Preview {
    fn tick(
        &mut self,
        keys: &HashSet<String>,
        guests: &[Option<HashSet<String>>],
    ) -> Result<(), JsValue> {
        self.wall += self.dt;
        let dt = if self.vm.is_paused() {
            0.
        } else {
            self.dt * self.speed
        };
        self.time += dt;
        // A look camera takes the pointer once per run; a block can free it.
        if !self.pointer.offered && wants_lock(&self.project) {
            self.pointer.offered = true;
            self.pointer.wanted = true;
        }
        let mut sensors = Sensors {
            time: self.time,
            wall_time: self.wall,
            paused: self.vm.is_paused(),
            mouse_locked: self.pointer.wanted && self.pointer.held,
            mouse_delta: std::mem::take(&mut self.mouse_delta),
            mouse_down: self.mouse_buttons.contains("left"),
            mouse_buttons: self.mouse_buttons.clone(),
            gamepad_connected: self.pad.is_some(),
            gamepad_axes: self
                .pad
                .as_ref()
                .map(|p| p.axes.clone())
                .unwrap_or_default(),
            gamepad_buttons: self
                .pad
                .as_ref()
                .map(|p| p.buttons.clone())
                .unwrap_or_default(),
            performance: blockloom_core::quality::Sample {
                quality: self.quality.preset,
                ..Default::default()
            },
            keys: keys.clone(),
            touches: self.touches.clone(),
            current_scene: self.project.active_scene().name.clone(),
            current_save_slot: self.saves.slot().to_owned(),
            save_slots: self.saves.slots().to_vec(),
            scene_names: self.project.scenes.iter().map(|s| s.name.clone()).collect(),
            ..Default::default()
        };
        // The day clock and weather run in 2D as well, as on desktop.
        self.director
            .sense(&self.project.world, &mut sensors.atmosphere);
        if self.physics.is_some() {
            sensors.atmosphere.ray_tracing_available = self.tracing_available;
            sensors.atmosphere.ray_tracing =
                self.tracing_available && self.project.world.lighting.ray_tracing.enabled;
            let (position, forward) = view::sense(&self.project, |id| self.look_yaw(id));
            sensors.camera.position = position;
            sensors.camera.forward = forward;
        }
        let input = LiveInput {
            keys: keys.clone(),
            mouse: sensors.mouse_buttons.clone(),
            pad_buttons: sensors.gamepad_buttons.clone(),
            axes: sensors.gamepad_axes.clone(),
            mouse_delta: [sensors.mouse_delta[0], -sensors.mouse_delta[1]],
        };
        // The right stick turns a look camera, as on desktop.
        if dt > 0. {
            let axis = |name: &str| {
                let v = sensors.gamepad_axes.get(name).copied().unwrap_or(0.);
                if v.abs() < 0.1 { 0. } else { v }
            };
            let stick = [axis("rightstickx"), axis("rightsticky")];
            if stick != [0.; 2] {
                self.look([0.; 2], stick, dt as f32, 0.);
            }
        }
        for (index, connected) in self.connected.iter_mut().enumerate() {
            let player = index as u8 + 2;
            let guest = guests.get(index).and_then(Option::as_ref);
            if let Some(keys) = guest {
                sensors.guest_players.push(player);
                sensors.guest_keys.insert(player, keys.clone());
            }
            if *connected != guest.is_some() {
                *connected = guest.is_some();
                self.vm.fire(if *connected {
                    Event::PlayerJoined(player)
                } else {
                    Event::PlayerLeft(player)
                });
            }
        }
        if std::mem::take(&mut self.touch_started) && !sensors.paused {
            self.vm.fire(Event::Touched);
        }
        for key in keys.difference(&self.input.keys) {
            self.vm.fire(Event::Key(key.clone()));
        }
        for action in &self.project.settings.input.actions {
            // A run's remaps win over the document, as on desktop.
            let scoped;
            let action = match self.bindings.get(&action.name.to_lowercase()) {
                Some(bindings) => {
                    scoped = InputAction {
                        bindings: bindings.clone(),
                        ..action.clone()
                    };
                    &scoped
                }
                None => action,
            };
            let name = normalize_action(&action.name);
            let read = (
                input.action_held(action),
                input.action_value(action),
                input.action_vector(action),
            );
            // Later players only read their own gamepad.
            let (held, value, vector) = match self.ui.thumbs().action(action) {
                Some(thumb) if action.player == 0 => thumb.over(read),
                _ => read,
            };
            let lower = name.to_lowercase();
            let was = self.held_actions.contains(&lower);
            // Hats match the lowercased name, and a paused world hears none, as on desktop.
            if held && !was && !sensors.paused {
                self.vm.fire(Event::Action(lower.clone()));
            }
            if held {
                self.held_actions.insert(lower);
            } else {
                self.held_actions.remove(&lower);
            }
            sensors.actions.insert(
                name,
                ActionSense {
                    held,
                    pressed: held && !was,
                    released: !held && was,
                    value,
                    vector,
                },
            );
        }
        self.input = input;
        self.maps
            .publish(&self.project.actors, &mut sensors.level, &mut self.vm);
        for a in &self.project.actors {
            if self.gone.contains(&a.id) {
                continue;
            }
            let p = a.placement();
            let state = self.motion.get_mut(&a.id).unwrap();
            let props = native::properties(a);
            sensors.actors.insert(
                a.id.clone(),
                ActorSense {
                    name: a.name.clone(),
                    position: p.position,
                    local_position: self.parents.local(&a.id).unwrap_or(p.position),
                    parent: a.parent().unwrap_or_default().to_owned(),
                    rotation: p.rotation,
                    scale: p.scale,
                    velocity: state.velocity,
                    angular_velocity: state.angular_velocity,
                    mass: state.mass,
                    trigger: props.trigger,
                    layer: props.collision_layer,
                    mask: props.collision_mask,
                    visible: a.visible(),
                    grounded: state.grounded,
                    touching: state.touching.clone().into(),
                    tweening: state.glide.is_some() || state.tweens.active(),
                    anim_clip: state
                        .player
                        .index
                        .and_then(|i| a.components.animation()?.clips.get(i))
                        .map(|c| c.name.clone())
                        .unwrap_or_default(),
                    anim_frame: state.player.index.map_or(0, |_| state.player.frame + 1),
                    anim_playing: state.player.playing,
                    has_body: props.body != BodyKind::None,
                    is_clone: self.clone_of.contains_key(&a.id),
                    last_created: self.last_created.get(&a.id).cloned().unwrap_or_default(),
                    particles: self.emitters.sense(&a.id),
                    ..Default::default()
                },
            );
        }
        self.audio.tick(self.dt, &mut sensors);
        sensors.camera2d = self.view2d.sense();
        sensors.ui = self.ui.senses();
        sensors.ui_focus = self.ui.screen.focus().unwrap_or_default().to_owned();
        sensors.screens = self.ui.screen_states();
        sense::publish(sensors);
        let paused = self.vm.is_paused();
        for stage in [Stage::Input, Stage::PreSimulation] {
            self.hosted
                .stage(stage, dt, paused, &self.project, &mut self.vm);
        }
        self.place_solids();
        if let Some(physics) = &mut self.physics {
            physics.joints.publish(&self.project.actors);
        } else if let Some(world) = &mut self.flat {
            world.joints.publish(&self.project.actors);
        }
        let mut effects = Vec::new();
        // Scripts hear what the blocks are about to: the events queued for
        // this tick.
        let heard = self.vm.pending_events().to_vec();
        let names: HashMap<String, String> = if self.scripts.is_empty() {
            HashMap::new()
        } else {
            self.project
                .actors
                .iter()
                .map(|a| (a.id.clone(), a.name.clone()))
                .collect()
        };
        let mut asks = self.audio.asks(&self.project);
        let (vm, scripts) = (&mut self.vm, &mut self.scripts);
        // The VM also enforces its own STEP_BUDGET per strand. Scripts run
        // in the same physics scope, so their ray and shape queries work.
        // Sounds ask after the blocks and scripts so their own queries come first.
        let run = || {
            vm.tick_at(self.time, self.wall, &mut effects);
            scripts.step(&names, vm, &heard, dt as f32, &mut effects);
            self.hearing.listen(&effects, vm, dt as f32);
            if let Some(asks) = &mut asks {
                asks.include_starts(&self.audio, &effects, |i| self.hearing.rejected(i));
                asks.answer();
            }
        };
        if let Some(world) = self.physics.as_mut() {
            world.with_services(&mut self.project, &mut self.motion, dt as f32, run);
        } else if let Some(world) = &mut self.flat {
            world.with_services(&mut self.project, &mut self.motion, dt as f32, run);
        }
        if let Some(asks) = &asks {
            self.audio.heard(asks);
        }
        if effects.len() > 4096 || self.vm.pending_events().len() > 128 {
            self.vm.stop_all();
            return Err(TOO_BUSY.into());
        }
        // Let the outgoing scene run its SceneEnded hats for one tick before the swap.
        let switch = self.pending;
        let deleting = if self.project.world.soundscape.strict_emitters {
            effects
                .iter()
                .filter_map(|effect| match effect {
                    Effect::DeleteActor { actor } => Some(actor.clone()),
                    _ => None,
                })
                .collect()
        } else {
            HashSet::new()
        };
        for (index, effect) in effects.into_iter().enumerate() {
            if self.hearing.rejected(index) {
                continue;
            }
            if let Some(message) =
                self.audio
                    .apply(&effect, &self.project, &deleting, asks.as_ref())
            {
                self.hosted.log.push(message.into());
            }
            self.apply(effect);
        }
        for stage in [Stage::FixedSimulation, Stage::EffectApplication] {
            self.hosted
                .stage(stage, dt, paused, &self.project, &mut self.vm);
        }
        for index in self.maps.refresh(&mut self.project.actors) {
            if let Some(world) = &mut self.physics {
                world.invalidate(index);
            }
            if let Some(world) = &mut self.flat {
                world.invalidate(index);
            }
        }
        if let Some(index) = switch {
            self.enter_scene(index);
            return Ok(());
        }
        self.place_solids();
        if dt > 0. && !self.vm.is_paused() {
            self.advance(dt as f32);
            if self.physics.is_some() {
                self.emit(dt as f32);
            }
            let world = &self.project.world;
            let flat = !world.mode.is_3d();
            let dials = world.wind.dials(&Default::default());
            let time = self.time as f32;
            self.smoke.step(dt as f32, |at| {
                world.wind.sample(&dials, time, at, flat, &[])
            });
            self.lightning.direct(&world.lightning, dt as f32);
        }
        self.hosted
            .stage(Stage::PostPhysics, dt, paused, &self.project, &mut self.vm);
        self.parents.follow(&mut self.project);
        Ok(())
    }

    /// Gives physics the plugin meshes that turned solid or stopped being.
    fn place_solids(&mut self) {
        let solids = std::mem::take(&mut self.hosted.solids);
        if let Some(physics) = &mut self.physics {
            hosted::place(&mut physics.world, &mut self.solids, solids);
        }
    }

    fn enter_scene(&mut self, index: usize) {
        self.pending = None;
        let previous_mode = self.project.world.mode;
        if let Some(authored) = self.original.take() {
            self.project.scenes[self.scene_index] = authored;
        }
        self.scene_index = index;
        self.environment_changed = true;
        self.project.active_scene = self.project.scenes[index].id.clone();
        if previous_mode != self.project.world.mode {
            // Touch coordinates belong to the previous camera and world units.
            self.touches.clear();
            self.touch_started = false;
        }
        self.original = Some(self.project.active_scene().clone());
        self.gone.clear();
        self.clone_of.clear();
        self.last_created.clear();
        self.view2d.reset();
        self.nav.reset();
        self.cloud_layers
            .apply(&mut self.project.world.cloud_layers);
        self.director = director::Clock::new(&self.project.world);
        self.vm.load_scene(&self.project);
        self.audio.reset(&self.project);
        self.hearing.enter(&self.project);
        self.parents = parents::Links::new(&mut self.project);
        self.motion = Motion::for_scene(&self.project, &self.rigs);
        self.emitters = particles::Emitters::new(&self.project);
        self.trails.clear();
        self.smoke.clear();
        self.lightning.enter_scene();
        self.maps = tilemap::Maps::new(&self.project);
        self.physics = self.project.world.mode.is_3d().then(Default::default);
        self.flat = (!self.project.world.mode.is_3d()).then(Default::default);
        self.solids.clear();
        blockloom_core::physics::controller::reset();
        blockloom_core::physics::motor::reset();
        self.hosted.scene_changed(&self.project, &mut self.vm);
        self.scripts = scripts::Scripts::open(&self.project, &self.files);
        self.load_interface();
        self.vm.fire(Event::SceneStarted);
    }

    /// The scene's interface and its screen layers, composed from the files
    /// the game was packed with, as desktop composes them from its folder.
    fn load_interface(&mut self) {
        let files = &self.files;
        let read = |path: &str| -> Result<String, String> {
            let packed = format!("assets/{}", blockloom_core::ui_layers::packed_id(path));
            let bytes = files
                .get(&packed)
                .ok_or_else(|| format!("{path} wasn't packed with the game: export it again"))?;
            String::from_utf8(bytes.clone()).map_err(|_| format!("{path} isn't text"))
        };
        let composed = blockloom_core::ui_layers::scene_interface_from(
            Some(&read),
            &self.project.world,
            &self.project.settings,
        );
        self.ui.load(composed);
        let input = &self.project.settings.input;
        self.ui.enter(&self.project.actors, input);
        self.ui_keys.clear();
        self.ui_acts();
    }

    /// The interface's D-pad from newly held keys, then whatever the
    /// pointer and the keys made it fire.
    fn ui_input(&mut self, codes: &[String]) {
        let held: HashSet<String> = codes.iter().take(64).cloned().collect();
        // Whichever device was used last decides whether the controls show.
        if !held.is_subset(&self.ui_keys) && self.ui.typing().is_none() {
            self.ui.set_touch(false);
        }
        for code in held.difference(&self.ui_keys) {
            match code.as_str() {
                "ArrowDown" | "Tab" => self.ui.navigate([0., 1.]),
                "ArrowUp" => self.ui.navigate([0., -1.]),
                "ArrowLeft" => self.ui.navigate([-1., 0.]),
                "ArrowRight" => self.ui.navigate([1., 0.]),
                "Enter" | "NumpadEnter" | "Space" => self.ui.confirm(),
                _ => {}
            }
        }
        self.ui_keys = held;
        self.ui_acts();
    }

    /// Hands the VM what the interface fired and wrote.
    fn ui_acts(&mut self) {
        for act in self.ui.take_acts() {
            match act {
                blockloom_ui::Act::Fire(event) => {
                    if self.vm.pending_events().len() < 128 {
                        self.vm.fire(event);
                    }
                }
                blockloom_ui::Act::Write { actor, name, value } => {
                    self.vm.variable_store().write(&actor, &name, value)
                }
                // Loom keeps no custom components, so there is nothing to write.
                blockloom_ui::Act::Component { .. } => {}
                blockloom_ui::Act::Error(message) => {
                    if self.hosted.log.len() < 256 {
                        self.hosted.log.push(message);
                    }
                }
            }
        }
    }

    /// Bindings, animations and the layout for one drawn frame, on the wall
    /// clock so a paused world still animates its menus.
    fn ui_frame(&mut self, drawn: f32) {
        let variables = self.vm.variable_store();
        self.ui
            .bind(variables.take_touched(), &[], |source| match source {
                blockloom_core::ui::UiSource::Variable { actor, name } => {
                    Some(variables.read(actor, name))
                }
                blockloom_core::ui::UiSource::Component { .. } => None,
            });
        self.ui_acts();
        let fresh = self.ui.frame(drawn).is_some();
        self.ui.arrange(&blockloom_ui::Around {
            input: &self.project.settings.input,
            paused: self.vm.is_paused(),
            automatic: !self.online,
        });
        let project = &self.project;
        let controls = self
            .ui
            .controls_paint(|image| touch::has_picture(project, image));
        if fresh || controls != self.controls_paint {
            let mut paint = self
                .ui
                .draws()
                .map(blockloom_ui::play::paint_json)
                .unwrap_or_default();
            if let Some(items) = paint["items"].as_array_mut() {
                items.extend(controls.iter().cloned());
            }
            if let Some(access) = self.ui.access() {
                paint["access"] = blockloom_ui::play::access_json(&access);
            }
            paint["typing"] = serde_json::json!(self.ui.typing());
            self.ui_paint = serde_json::to_string(&paint).ok();
            self.controls_paint = controls;
        }
    }

    /// `bind`, `clear bindings` and `rumble gamepad`, as desktop's
    /// `apply_input_effects` and `apply_rumble`.
    fn apply_input(&mut self, effect: &Effect) -> bool {
        let input = &self.project.settings.input;
        match effect {
            Effect::BindAction {
                action, binding, ..
            } => {
                let Some(found) = input.find(action) else {
                    self.hosted
                        .log
                        .push(format!("there's no input action named \"{action}\""));
                    return true;
                };
                let Some(parsed) = parse_binding(binding) else {
                    self.hosted
                        .log
                        .push(format!("\"{binding}\" isn't a binding"));
                    return true;
                };
                let entry = self
                    .bindings
                    .entry(found.name.to_lowercase())
                    .or_insert_with(|| found.bindings.clone());
                let text = parsed.text();
                if !entry.iter().any(|held| held.text() == text) {
                    entry.push(parsed);
                }
            }
            Effect::ClearActionBindings { action, .. } => match input.find(action) {
                Some(found) => {
                    self.bindings.insert(found.name.to_lowercase(), Vec::new());
                }
                None => self
                    .hosted
                    .log
                    .push(format!("there's no input action named \"{action}\"")),
            },
            Effect::SetSpriteDial { actor, dial, value } => {
                use blockloom_core::blocks::SpriteDial as D;
                let Some(a) = self.project.actors.iter_mut().find(|a| &a.id == actor) else {
                    return true;
                };
                // A pop and a floating number are timed effects, not dials.
                if *dial == D::Pop {
                    self.sprite_fx.pop(actor, *value);
                    return true;
                }
                if *dial == D::FloatNumber {
                    self.sprite_fx.float(a, *value);
                    return true;
                }
                // An actor with no Sprite takes the default one, as desktop.
                if a.components.get_mut("Sprite").is_none() {
                    a.components.insert(ActorComponent::Sprite {
                        sprite: Default::default(),
                    });
                }
                let Some(ActorComponent::Sprite { sprite }) = a.components.get_mut("Sprite") else {
                    return true;
                };
                let on = *value != 0. && value.is_finite();
                match dial {
                    D::FlipX => sprite.flip_x = on,
                    D::FlipY => sprite.flip_y = on,
                    D::YSort => sprite.y_sort = on,
                    D::Order => {
                        sprite.order = if value.is_finite() {
                            value.round() as i32
                        } else {
                            0
                        };
                        sprite.normalize();
                    }
                    // The exporter refuses the effect shader's dials.
                    D::Palette | D::OutlineWidth | D::Pop | D::FloatNumber => {}
                }
            }
            Effect::SetParallax {
                actor,
                layer,
                axis,
                value,
            } => {
                // The layer's live spec is its component: the player scrolls
                // it against the view each frame, as desktop does the camera.
                let wanted = layer.trim();
                let gone = &self.gone;
                let found = self.project.actors.iter_mut().find(|a| {
                    !gone.contains(&a.id)
                        && if wanted.eq_ignore_ascii_case("myself")
                            || wanted.eq_ignore_ascii_case("me")
                        {
                            &a.id == actor
                        } else {
                            !wanted.is_empty()
                                && (a.id == wanted || a.name.eq_ignore_ascii_case(wanted))
                        }
                });
                let Some(a) = found else {
                    self.hosted
                        .log
                        .push(format!("there's no actor named \"{layer}\""));
                    return true;
                };
                match a.components.get_mut("Parallax") {
                    Some(ActorComponent::Parallax { parallax }) => {
                        axis.apply(&mut parallax.scroll, *value)
                    }
                    _ => self
                        .hosted
                        .log
                        .push(format!("\"{layer}\" has no Parallax component")),
                }
            }
            Effect::SetTrailEnabled { actor, enabled } => {
                self.trails.set_enabled(actor, *enabled);
            }
            Effect::PuffSmoke {
                at,
                radius,
                strength,
            } => {
                // Desktop drops a puff the paused world can't step.
                if !self.vm.is_paused() {
                    self.smoke.puff(*at, *radius, *strength);
                }
            }
            Effect::StrikeLightning { at } => self.lightning.strike(*at),
            Effect::SetLightningRate { rate } => self.lightning.set_rate(*rate),
            Effect::RumbleGamepad { strength, duration } => {
                if !self.vm.is_paused() && strength.is_finite() && duration.is_finite() {
                    self.rumble = Some(if *strength <= 0. || *duration <= 0. {
                        [0., 0.]
                    } else {
                        [(strength / 100.).clamp(0., 1.), duration.min(3600.)]
                    });
                }
            }
            _ => return false,
        }
        true
    }

    fn apply(&mut self, effect: Effect) {
        if self.apply_lifetime(&effect) {
            return;
        }
        if self.ui.apply(&effect) {
            return;
        }
        // Strands a UI event started still tick while paused, so a pause
        // menu answers, as on desktop.
        if let Effect::SetPaused { paused } = effect {
            self.vm.set_paused(paused);
            return;
        }
        if self.director.apply(&self.project.world, &effect) {
            return;
        }
        if self.screen.apply(&effect) {
            return;
        }
        if self.apply_input(&effect) {
            return;
        }
        if surface::apply(&mut self.project, &effect) {
            if !matches!(
                effect,
                Effect::SetCameraView { .. }
                    | Effect::SetCameraFov { .. }
                    | Effect::SetCameraPitch { .. }
                    | Effect::SetEmissiveStrength { .. }
                    | Effect::SetLightIntensity { .. }
                    | Effect::SetLightShadows { .. }
            ) {
                self.environment_changed = true;
            }
            return;
        }
        if self.saves.apply(&effect, &self.project, &self.vm) {
            return;
        }
        if let Effect::PluginCall {
            actor,
            plugin,
            block,
            args,
        } = &effect
        {
            self.hosted
                .run_block(actor, plugin, block, args, &self.project, &mut self.vm);
            return;
        }
        use Effect::*;
        let id = match &effect {
            SetMouseLocked { locked } => {
                self.pointer.wanted = *locked;
                return;
            }
            // The page applies these: the preset sizes the sun's shadow map
            // and caps the pixel ratio, the scale multiplies it. Upscalers
            // are the desktop's own and change nothing here.
            SetRenderSetting { setting, value } => {
                if self.quality.set(*setting, value).is_ok() {
                    self.environment_changed = true;
                }
                return;
            }
            // The 2D camera dials; desktop takes them only while running.
            SetLook2d { dial, value } => {
                if !self.vm.is_paused() {
                    self.view2d.set(*dial, value);
                }
                return;
            }
            SetShadowDistance { distance } => {
                if distance.is_finite() {
                    self.shadow_distance = Some(distance.clamp(1., 10_000.));
                    self.environment_changed = true;
                }
                return;
            }
            Verb { actor, verb, args } => {
                let Some(state) = self.motion.get_mut(actor) else {
                    return;
                };
                match verb.as_str() {
                    "look_at" => {
                        state.look_target = args.first().and_then(|a| a.as_str()).map(str::to_owned)
                    }
                    "stop_looking" => state.look_target = None,
                    "go_limp" | "get_up" => {
                        self.toggle_doll(actor, verb == "go_limp");
                    }
                    _ => {}
                }
                return;
            }
            SetCloudLayer {
                layer,
                property,
                value,
            } => {
                if self.cloud_layers.set(*layer, *property, *value) {
                    self.cloud_layers
                        .apply(&mut self.project.world.cloud_layers);
                    self.environment_changed = true;
                }
                return;
            }
            PaintTile { .. } => {
                self.maps.paint(&self.project.actors, &self.vm, &effect);
                return;
            }
            Move { actor, .. }
            | GoTo { actor, .. }
            | ChangePosition { actor, .. }
            | Turn { actor, .. }
            | SetRotation { actor, .. }
            | SetScale { actor, .. }
            | SetColor { actor, .. }
            | SetVisible { actor, .. }
            | Say { actor, .. }
            | AddForce { actor, .. }
            | SetTrigger { actor, .. }
            | SetDensity { actor, .. }
            | SetMass { actor, .. }
            | SetCollisionLayer { actor, .. }
            | SetCollisionMask { actor, .. }
            | PointTowards { actor, .. }
            | SetBody { actor, .. }
            | SetVelocity { actor, .. }
            | ApplyImpulse { actor, .. }
            | Glide { actor, .. }
            | TweenScale { actor, .. }
            | TweenRotation { actor, .. }
            | TweenColor { actor, .. }
            | StopTweens { actor } => actor,
            SwitchScene { scene, .. } => {
                if self.pending.is_none()
                    && let Some(index) = self
                        .project
                        .scenes
                        .iter()
                        .position(|s| s.name.eq_ignore_ascii_case(scene.trim()))
                    && index != self.scene_index
                {
                    self.pending = Some(index);
                    self.vm.fire(Event::SceneEnded);
                }
                return;
            }
            StopAnimation { actor } => {
                if let Some(state) = self.motion.get_mut(actor) {
                    state.player.playing = false;
                }
                return;
            }
            SetAnimationSpeed { actor, speed } => {
                if let Some(state) = self.motion.get_mut(actor) {
                    state.player.set_speed(*speed);
                }
                return;
            }
            FireAnimationTrigger { actor, name } => {
                if self.speed > 0.
                    && !self.vm.is_paused()
                    && let Some(state) = self.motion.get_mut(actor)
                {
                    state.player.trigger(name);
                }
                return;
            }
            PlayAnimation { actor, clip, speed } => {
                if let Some(spec) = self
                    .project
                    .actor(actor)
                    .and_then(|a| a.components.animation())
                    && let Some(state) = self.motion.get_mut(actor)
                {
                    state.player.play(spec, clip, *speed);
                    return;
                }
                if let Some(a) = self.project.actor_mut(actor)
                    && let Some(mut visual @ Visual::Model { .. }) = a.visual().cloned()
                {
                    if let Visual::Model { animation, .. } = &mut visual {
                        *animation = clip.clone();
                    }
                    a.components.set_visual(visual);
                }
                return;
            }
            NavigateTo {
                actor,
                target,
                speed,
            } => {
                let Some(from) = self.project.actor(actor).map(|a| a.placement().position) else {
                    return;
                };
                let (at, linked) =
                    self.nav
                        .step(&self.project, from, *target, *speed, self.dt as f32);
                let three = self.project.world.mode == blockloom_core::scene::Mode::ThreeD;
                let (Some(a), Some(state)) =
                    (self.project.actor_mut(actor), self.motion.get_mut(actor))
                else {
                    return;
                };
                // A dynamic body walks there under physics, keeping its fall;
                // anything else, and a link crossing, moves there outright.
                if !linked && a.physics().body == BodyKind::Dynamic {
                    for i in if three { [0, 2] } else { [0, 1] } {
                        *state.walk[i].get_or_insert(0.) += at[i] - from[i];
                    }
                } else {
                    a.components.placement_mut().position = at;
                    state.glide = None;
                }
                return;
            }
            SetGravity { gravity } => {
                self.project.world.gravity = *gravity;
                return;
            }
            SetTimeScale { scale } => {
                if scale.is_finite() {
                    self.speed = f64::from(scale.clamp(0., 2.));
                }
                return;
            }
            Hitstop { frames } => {
                if frames.is_finite() {
                    self.hitstop = frames.clamp(0., 600.).floor() as u32;
                }
                return;
            }
            SetParent { actor, parent } => {
                self.parents.set(&mut self.project, actor, parent);
                return;
            }
            BurstParticles { actor, count } => {
                self.emitters.burst(actor, *count);
                return;
            }
            SetEmitterDial { actor, dial, value } => {
                self.emitters.dial(&self.project, actor, *dial, *value);
                return;
            }
            SetEmitterPlaying { actor, playing } => {
                self.emitters.set_playing(actor, *playing);
                return;
            }
            _ => return,
        };
        let target = if let PointTowards { target, .. } = &effect {
            self.vm
                .actor_for(id, target)
                .and_then(|id| self.project.actor(&id))
                .map(|other| other.placement().position)
        } else {
            None
        };
        let Some(a) = self.project.actor_mut(id) else {
            return;
        };
        let Some(state) = self.motion.get_mut(id) else {
            return;
        };
        if native::apply(a, &effect) {
            state.rebuild = true;
            return;
        }
        let mut props = native::properties(a);
        let dynamic = props.body == BodyKind::Dynamic;
        let p = a.components.placement_mut();
        match effect {
            PointTowards { .. } if self.physics.is_some() => {
                if let Some([x, y, z]) = target {
                    let [a, b, c] = p.position;
                    if p.position == [x, y, z] {
                        return;
                    }
                    let pitch = (y - b).atan2((x - a).hypot(z - c));
                    let yaw = (a - x).atan2(c - z);
                    let q = rapier3d::math::Rotation::from_euler(
                        rapier3d::glamx::EulerRot::YXZ,
                        yaw,
                        pitch,
                        0.,
                    );
                    let (x, y, z) = q.to_euler(rapier3d::glamx::EulerRot::XYZ);
                    p.rotation = [x, y, z].map(f32::to_degrees);
                }
            }
            AddForce {
                mode,
                vector,
                torque,
                ..
            } if dynamic => state.forces.push((mode, torque, vector)),
            SetTrigger { trigger, .. } => {
                props.trigger = trigger;
                a.components.set_physics(props);
            }
            SetDensity { density, .. } => {
                props.mass = None;
                props.density = density.clamp(0.001, 1e6);
                a.components.set_physics(props);
            }
            SetMass { mass, .. } => {
                props.mass = Some(mass.clamp(0.001, 1e6));
                a.components.set_physics(props);
            }
            SetCollisionLayer { layer, .. } => {
                props.collision_layer = layer.clamp(1, 8);
                a.components.set_physics(props);
            }
            SetCollisionMask { mask, .. } => {
                props.collision_mask = mask;
                a.components.set_physics(props);
            }
            ChangePosition { axis, by, .. } if dynamic => state.walk[axis.index()] = Some(by),
            Move { steps, .. } => {
                let direction = if self.physics.is_some() {
                    physics::rotation(p.rotation) * rapier3d::math::Vector::NEG_Z
                } else {
                    let (sin, cos) = p.rotation[2].to_radians().sin_cos();
                    rapier3d::math::Vector::new(cos, sin, 0.)
                };
                for (i, delta) in direction.to_array().into_iter().enumerate() {
                    if dynamic {
                        if delta.abs() > 1e-5 {
                            *state.walk[i].get_or_insert(0.) += steps * delta;
                        }
                    } else {
                        p.position[i] += steps * delta;
                    }
                }
            }
            GoTo { position, .. } => {
                p.position = position;
                state.glide = None;
            }
            ChangePosition { axis, by, .. } => p.position[axis.index()] += by,
            Turn { axis, degrees, .. } => p.rotation[axis.index()] += degrees,
            SetRotation { axis, degrees, .. } => p.rotation[axis.index()] = degrees,
            SetScale { factor, .. } => p.scale = factor,
            SetVisible { visible, .. } => a.components.set_visible(visible),
            SetColor { color, .. } => {
                if let Some(mut v) = a.visual().cloned() {
                    v.set_color(color);
                    a.components.set_visual(v);
                }
            }
            Say { text, .. } => state.say = text.chars().take(512).collect(),
            SetBody { body, .. } => {
                let mut physics = a.physics();
                physics.body = body;
                a.components.set_physics(physics);
            }
            SetVelocity { velocity, .. } => {
                state.velocity = velocity;
                state.driven = [false; 3];
                state.walk = [None; 3];
            }
            ApplyImpulse { impulse, .. } => {
                state.driven = [false; 3];
                for (speed, delta) in state.velocity.iter_mut().zip(impulse) {
                    *speed += delta;
                }
            }
            Glide {
                seconds,
                target,
                easing,
                ..
            } => {
                state.glide = Some(ActiveGlide {
                    from: p.position,
                    to: target,
                    duration: seconds.max(0.001),
                    elapsed: 0.,
                    easing,
                })
            }
            StopTweens { .. } => {
                state.glide = None;
                state.tweens.stop();
            }
            TweenScale {
                factor,
                seconds,
                easing,
                ..
            } => state.tweens.scale(a, factor, seconds, easing),
            TweenRotation {
                axis,
                degrees,
                seconds,
                easing,
                ..
            } => state.tweens.rotation(a, axis, degrees, seconds, easing),
            TweenColor {
                color,
                seconds,
                easing,
                ..
            } => state.tweens.color(&color, seconds, easing),
            _ => {}
        }
    }

    /// Steps every emitter after the bodies move, as the native frame does.
    fn emit(&mut self, dt: f32) {
        use blockloom_core::vfx::{Hit, Vec3};
        let world = &self.project.world;
        let dials = world.wind.dials(&Default::default());
        let time = self.time as f32;
        let wind =
            |at: Vec3| Vec3::from_array(world.wind.sample(&dials, time, at.to_array(), false, &[]));
        let physics = self.physics.as_ref();
        let project = &self.project;
        let collide = |skip: &str, from: Vec3, to: Vec3| {
            let (point, normal) =
                physics?.segment(project, skip, from.to_array(), to.to_array())?;
            Some(Hit {
                point: Vec3::from_array(point),
                normal: Vec3::from_array(normal),
            })
        };
        let step = particles::World {
            dt,
            time,
            gravity: world.gravity,
            wind: &wind,
            collide: &collide,
        };
        self.emitters.step(&self.project, &step, &mut self.vm);
    }

    fn advance(&mut self, dt: f32) {
        self.environment_changed |= self
            .director
            .step(&mut self.project.world, &mut self.vm, dt);
        for actor in &mut self.project.actors {
            let state = self.motion.get_mut(&actor.id).unwrap();
            if !state.limp {
                state.player.advance(actor, &mut self.vm, dt, state.limp);
            }
        }
        if let Some(world) = self.physics.as_mut() {
            world.step(
                &mut self.project,
                &mut self.motion,
                &mut self.vm,
                dt,
                &self.maps,
            );
            self.step_dolls(dt);
        } else if let Some(world) = self.flat.as_mut() {
            world.step(
                &mut self.project,
                &mut self.motion,
                &mut self.vm,
                dt,
                &self.maps,
            );
        }
    }
}

fn half_size(actor: &Actor) -> [f32; 3] {
    let [x, y, z] = actor.placement().scale3().map(f32::abs);
    match actor.visual() {
        Some(Visual::Rect { size, .. } | Visual::Image { size, .. }) => {
            [size[0] * x / 2., size[1] * y / 2., 0.]
        }
        Some(Visual::Circle { radius, .. }) => [radius * x, radius * y, 0.],
        Some(Visual::Sphere { radius, .. }) => [radius * x.max(y).max(z); 3],
        Some(Visual::Cuboid { size, .. } | Visual::Model { scale: size, .. }) => [
            size[0].abs() * x / 2.,
            size[1].abs() * y / 2.,
            size[2].abs() * z / 2.,
        ],
        Some(Visual::Capsule { radius, height, .. }) => {
            [radius * x, (radius + height / 2.) * y, radius * z]
        }
        _ => [0.; 3],
    }
}

// Match animate-from-model in the desktop editor without passing vertex data.
#[wasm_bindgen]
pub fn model_states(clips: &str, walk: f32, sprint: f32) -> Result<String, JsValue> {
    use blockloom_core::{animation::AnimationSpec, pipeline::ModelClip};
    let invalid = "Invalid model clips: choose up to eight unique animations of at most 60 seconds";
    if clips.len() > 4096 {
        return Err(invalid.into());
    }
    let clips: Vec<ModelClip> = serde_json::from_str(clips).map_err(|_| invalid)?;
    if clips.is_empty()
        || clips.len() > 8
        || clips.iter().any(|clip| {
            clip.name.is_empty()
                || clip.name.trim() != clip.name
                || clip.name.len() > 48
                || !(0.001..=60.).contains(&clip.seconds)
        })
    {
        return Err(invalid.into());
    }
    let mut spec: AnimationSpec = serde_json::from_str("{}").map_err(|_| invalid)?;
    if spec.add_model_clips(&clips) != clips.len() {
        return Err(invalid.into());
    }
    spec.add_locomotion(walk, sprint);
    serde_json::to_string(&spec).map_err(|_| invalid.into())
}

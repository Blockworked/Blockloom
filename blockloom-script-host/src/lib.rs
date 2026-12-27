//! The script host every Blockloom player shares: what a script reads from
//! the world (the same frame snapshot block reporters read, through
//! `blockloom_core::sense`), what it asks for (the VM's own [`Effect`]s plus
//! broadcasts, clones, new actors and deletes, gathered in [`Asked`]), the
//! per-actor script storage, and the WebAssembly sandbox in [`sandbox`].
//!
//! Nothing here knows about Bevy or a window, so the desktop and web runtime
//! and Loom's browser player can all host scripts and game systems with it.
//! A player loads a script its own way (a native library, the page's
//! compiled module, or [`sandbox::WasmScript`]), calls in through
//! [`call_native`], [`act_for`] or the sandbox, and applies what comes back.
//! It tells the host where run-log messages go with [`set_messenger`].

use blockloom_core::components::CameraView;
use blockloom_core::physics::query;
use blockloom_core::scene::Axis;
use blockloom_core::script::abi;
#[cfg(not(target_arch = "wasm32"))]
use blockloom_core::script::abi::{HostApi, Str};
use blockloom_core::script::data::ScriptData;
use blockloom_core::sense;
use blockloom_core::sound::{SoundBus, clamp_pitch, user_to_gain};
use blockloom_core::ui::{UiAnchor, UiElement, UiKind, UiProp, UiTheme};
use blockloom_core::value::Evaluated;
use blockloom_core::vm::Effect;
use blockloom_core::vm::{Dicts, Lists, Variables};
use blockloom_protocol::RuntimeMessage;
#[cfg(not(target_arch = "wasm32"))]
use std::ffi::c_void;

use std::sync::OnceLock;

pub mod sandbox;

static MESSENGER: OnceLock<fn(&RuntimeMessage)> = OnceLock::new();

/// Where the host's run-log messages (a script's `log`, a reporter that
/// failed) go: the player's own bridge to the editor or console. Set once;
/// later calls are ignored. Until it is set, messages are dropped.
pub fn set_messenger(send: fn(&RuntimeMessage)) {
    let _ = MESSENGER.set(send);
}

fn send(message: &RuntimeMessage) {
    if let Some(send) = MESSENGER.get() {
        send(message);
    }
}

/// The body kind a script or block names, by its saved spelling.
pub fn body_of(value: &str) -> blockloom_core::scene::BodyKind {
    use blockloom_core::scene::BodyKind;
    match value {
        "Static" => BodyKind::Static,
        "Dynamic" => BodyKind::Dynamic,
        "Kinematic" => BodyKind::Kinematic,
        _ => BodyKind::None,
    }
}

/// Runs one native script call: builds the context the script calls back
/// through, hands `f` the host table and that context, and runs it as
/// `actor` so anything it reads through the snapshot means its own actor,
/// as a reporter block's would. What it asks for lands in `asked`.
#[cfg(not(target_arch = "wasm32"))]
pub fn call_native(actor: &str, asked: &mut Asked, f: impl FnOnce(*const HostApi, *mut c_void)) {
    let mut ctx = Ctx { actor, asked };
    let pointer = (&raw mut ctx).cast::<c_void>();
    sense::with_actor(actor, || f(&raw const HOST_API, pointer));
}

/// One event on its way to a script's `event` entry point.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptEvent {
    /// One of `abi::EVENT_*`.
    pub kind: u32,
    /// What `TEXT_EVENT` answers.
    pub subject: String,
    pub detail: String,
    pub numbers: [f64; 4],
}

impl ScriptEvent {
    pub fn new(kind: u32, subject: impl Into<String>) -> ScriptEvent {
        ScriptEvent {
            kind,
            subject: subject.into(),
            detail: String::new(),
            numbers: [0.0; 4],
        }
    }

    fn detail(mut self, detail: impl Into<String>) -> ScriptEvent {
        self.detail = detail.into();
        self
    }

    /// The touch as `Event::Contact`, for every phase. A script that listens to
    /// `Event::Collision` still hears Enter on its own.
    pub fn contact_of(
        event: &blockloom_core::vm::Event,
        name_of: impl Fn(&str) -> String,
    ) -> Option<(String, ScriptEvent)> {
        use blockloom_core::physics::{ContactKind, ContactPhase};
        let blockloom_core::vm::Event::Collision {
            actor,
            with,
            phase,
            kind,
            impulse,
            speed,
        } = event
        else {
            return None;
        };
        let mut heard = ScriptEvent::new(abi::EVENT_CONTACT, name_of(with)).detail(with.clone());
        heard.numbers = [
            match phase {
                ContactPhase::Enter => 0.0,
                ContactPhase::Stay => 1.0,
                ContactPhase::Exit => 2.0,
            },
            f64::from(*kind == ContactKind::Trigger),
            f64::from(*impulse),
            f64::from(*speed),
        ];
        Some((actor.clone(), heard))
    }

    /// What a script hears of a VM event, and whose script: `None` for every
    /// script, `Some(actor)` for that actor's alone. `name_of` turns an
    /// actor id into its name. Starts and clones are what `start` is for.
    pub fn of(
        event: &blockloom_core::vm::Event,
        name_of: impl Fn(&str) -> String,
    ) -> Option<(Option<String>, ScriptEvent)> {
        use blockloom_core::vm::Event;
        Some(match event {
            // A test start is for test strands, which scripts have none of.
            Event::Started
            | Event::Cloned { .. }
            | Event::Test(_)
            // Moisture is for blocks for now; scripts read nothing of it.
            | Event::Sprouted { .. } => return None,
            Event::Plugin {
                plugin,
                event,
                args,
                actor,
            } => {
                let mut detail = plugin.clone();
                for arg in args {
                    detail.push(abi::PLUGIN_SEP);
                    detail.push_str(arg);
                }
                (
                    actor.clone(),
                    ScriptEvent::new(abi::EVENT_PLUGIN, event).detail(detail),
                )
            }
            Event::PlayerJoined(player) => (None, ScriptEvent::new(abi::EVENT_PLAYER_JOINED, player.to_string())),
            Event::PlayerLeft(player) => (None, ScriptEvent::new(abi::EVENT_PLAYER_LEFT, player.to_string())),
            Event::QualityDropped => (None, ScriptEvent::new(abi::EVENT_QUALITY_DROPPED, "")),
            Event::SceneStarted => (None, ScriptEvent::new(abi::EVENT_SCENE_STARTED, "")),
            Event::SceneEnded => (None, ScriptEvent::new(abi::EVENT_SCENE_ENDED, "")),
            Event::Message(message) => (None, ScriptEvent::new(abi::EVENT_MESSAGE, message)),
            Event::Heard { actor, message } => (
                Some(actor.clone()),
                ScriptEvent::new(abi::EVENT_MESSAGE, message),
            ),
            Event::Key(key) => (None, ScriptEvent::new(abi::EVENT_KEY, key)),
            Event::Action(action) => (None, ScriptEvent::new(abi::EVENT_ACTION, action)),
            Event::Touched => (None, ScriptEvent::new(abi::EVENT_TOUCHED, "")),
            Event::Click { actor } => (
                Some(actor.clone()),
                ScriptEvent::new(abi::EVENT_CLICKED, ""),
            ),
            // The old event is Enter only; `contact_of` carries every phase.
            Event::Collision {
                actor,
                with,
                phase: blockloom_core::physics::ContactPhase::Enter,
                ..
            } => (
                Some(actor.clone()),
                ScriptEvent::new(abi::EVENT_COLLISION, name_of(with)).detail(with.clone()),
            ),
            Event::Collision { .. } => return None,
            Event::Motor { actor, event } => (
                Some(actor.clone()),
                ScriptEvent::new(abi::EVENT_MOTOR, event.name()),
            ),
            Event::Grab {
                actor,
                hand,
                phase,
            } => (
                Some(actor.clone()),
                ScriptEvent::new(abi::EVENT_GRAB, phase.name()).detail(hand.name()),
            ),
            Event::Particles { actor, event } => {
                let particles = me(actor).map(|me| (me.particles, me.position));
                let (count, at) = particles.map_or((0, [0.0; 3]), |(particles, position)| {
                    (
                        particles.count(*event),
                        particles.at(*event).unwrap_or(position),
                    )
                });
                let mut out = ScriptEvent::new(abi::EVENT_PARTICLES, event.name().to_lowercase());
                out.numbers = [count as f64, at[0] as f64, at[1] as f64, at[2] as f64];
                (Some(actor.clone()), out)
            }
            Event::AnimationEnded { actor, clip } => (
                Some(actor.clone()),
                ScriptEvent::new(abi::EVENT_ANIMATION_ENDED, clip),
            ),
            Event::AnimationMarker { actor, marker } => (
                Some(actor.clone()),
                ScriptEvent::new(abi::EVENT_ANIMATION_MARKER, marker),
            ),
            Event::UiClicked { id } => (None, ScriptEvent::new(abi::EVENT_UI_CLICKED, id)),
            Event::UiChanged { id, value } => (
                None,
                ScriptEvent::new(abi::EVENT_UI_CHANGED, id).detail(value.as_text()),
            ),
            Event::UiEvent { id, event } => (
                None,
                ScriptEvent::new(abi::EVENT_UI, id).detail(event.clone()),
            ),
            Event::EnteredRoom { actor, room } => (
                Some(actor.clone()),
                ScriptEvent::new(abi::EVENT_ENTERED_ROOM, room),
            ),
            Event::Weather { weather } => (None, ScriptEvent::new(abi::EVENT_WEATHER, weather)),
            Event::CutsceneSignal { signal } => {
                (None, ScriptEvent::new(abi::EVENT_CUTSCENE_SIGNAL, signal))
            }
            Event::CutsceneEnded { cutscene } => {
                (None, ScriptEvent::new(abi::EVENT_CUTSCENE_ENDED, cutscene))
            }
        })
    }
}

thread_local! {
    /// The words of the event a script is being called with, for `TEXT_EVENT`.
    static EVENT_WORDS: std::cell::RefCell<Option<(String, String)>> =
        const { std::cell::RefCell::new(None) };
    /// Every running actor's script storage, keyed by actor id. One file's
    /// scripts share their library, so per-actor state lives here instead -
    /// which is also what gives each clone its own copy. Cleared when a run
    /// starts; nothing here is saved.
    static SCRIPT_DATA: std::cell::RefCell<ScriptData> =
        std::cell::RefCell::new(ScriptData::new());
    /// The run's block variables and lists, shared with the VM and compiled
    /// logic. Set for the duration of each script step so a canvas counter
    /// and a script counter are the same counter. `None` outside a run, where
    /// reads answer empty and writes do nothing.
    static SCRIPT_VARS: std::cell::RefCell<Option<Variables>> =
        const { std::cell::RefCell::new(None) };
    static SCRIPT_LISTS: std::cell::RefCell<Option<Lists>> =
        const { std::cell::RefCell::new(None) };
    static SCRIPT_DICTS: std::cell::RefCell<Option<Dicts>> =
        const { std::cell::RefCell::new(None) };
}

/// Forgets every script's per-actor storage. A run starts empty.
pub fn clear_script_data() {
    SCRIPT_DATA.with(|data| data.borrow_mut().clear());
}

/// Runs `f` with the run's variable and list stores visible to scripts.
/// Writes through these handles land at once, the way the VM's own writes
/// do, so a read straight after sees them.
pub fn with_script_stores(variables: &Variables, lists: &Lists, dicts: &Dicts, f: impl FnOnce()) {
    SCRIPT_VARS.with(|vars| vars.replace(Some(variables.clone())));
    SCRIPT_LISTS.with(|stored| stored.replace(Some(lists.clone())));
    SCRIPT_DICTS.with(|stored| stored.replace(Some(dicts.clone())));
    f();
    SCRIPT_VARS.with(|vars| vars.replace(None));
    SCRIPT_LISTS.with(|stored| stored.replace(None));
    SCRIPT_DICTS.with(|stored| stored.replace(None));
}

pub fn with_event_words(event: &ScriptEvent, f: impl FnOnce()) {
    EVENT_WORDS.with(|words| words.replace(Some((event.subject.clone(), event.detail.clone()))));
    f();
    EVENT_WORDS.with(|words| words.replace(None));
}

/// What one run of a script asked the world for. Effects are applied by the
/// same systems that apply a block's; a broadcast isn't an effect at all, so
/// it is carried out separately and fired at the VM by the caller.
#[derive(Default)]
pub struct Asked {
    pub effects: Vec<Effect>,
    pub messages: Vec<String>,
    /// `(who asked, what to copy)`. Making a clone means registering a
    /// scheduler slot for its strands, which is the VM's to do, so these are
    /// handed to it rather than turned into effects here.
    pub clones: Vec<(String, String)>,
    /// `(who asked, name, position)` for a brand-new actor, for the same
    /// reason: the VM mints its id.
    pub created: Vec<(String, String, [f32; 3])>,
    /// `(who asked, what to delete)`, so the VM stops its scripts too.
    pub deleted: Vec<(String, String)>,
}

pub fn missing_export(relative: &str) -> String {
    format!(
        "{relative} doesn't name its entry points - end the file with \
         `blockloom::export!(start = start, tick = tick);`"
    )
}

/// What a callback is handed: who is running, and somewhere to put what it
/// asks for.
#[doc(hidden)]
pub struct Ctx<'a> {
    pub actor: &'a str,
    pub asked: &'a mut Asked,
}

/// The wasm host's way in: the same acts a native script reaches through its
/// function pointers, without exposing the context type behind them.
pub fn act_for_asked(
    actor: &str,
    asked: &mut Asked,
    what: u32,
    a: &str,
    b: &str,
    c: &str,
    numbers: &[f64],
) {
    let mut ctx = Ctx { actor, asked };
    act_for(&mut ctx, what, a, b, c, numbers);
}

/// # Safety
/// Only ever called from a script, with the pointer `LoadedScript::call`
/// handed it for the duration of that one call.
#[cfg(not(target_arch = "wasm32"))]
unsafe fn ctx<'a>(pointer: *mut c_void) -> &'a mut Ctx<'a> {
    unsafe { &mut *pointer.cast::<Ctx>() }
}

/// The three entry points every script is given. A `static` rather than a
/// value built per call so its address is stable for as long as the process.
#[cfg(not(target_arch = "wasm32"))]
static HOST_API: HostApi = HostApi {
    abi: abi::ABI_VERSION,
    read_number,
    read_text,
    act,
};

fn axis_of(value: f64) -> Axis {
    match value as i32 {
        1 => Axis::Y,
        2 => Axis::Z,
        _ => Axis::X,
    }
}

/// A scene transition by the name a script spells it. Unknown spellings read
/// as `none`, the same rule the blocks keep.
fn normalize_scene_transition(name: &str) -> String {
    let key: String = name
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
        .flat_map(char::to_lowercase)
        .collect();
    match key.as_str() {
        "fade" => "fade".to_string(),
        "wipe" => "wipe".to_string(),
        "circle" => "circle".to_string(),
        _ => "none".to_string(),
    }
}

fn view_of(value: f64) -> CameraView {
    match value as i32 {
        1 => CameraView::FirstPerson,
        2 => CameraView::ThirdPerson,
        _ => CameraView::Follow,
    }
}

/// What a fresh element a script asked for starts at. A slider reads its
/// own number off the call; everything else takes the blank its kind means.
fn ui_start(kind: UiKind, flag: bool, value: f64) -> Evaluated {
    match kind {
        UiKind::Slider | UiKind::Progress | UiKind::RadialProgress | UiKind::Scrollbar => {
            Evaluated::Number(value)
        }
        other => UiElement::blank(other, flag),
    }
}

/// This actor as the frame's snapshot sees it.
fn me(actor: &str) -> Option<sense::ActorSense> {
    sense::read(|sensors| sensors.actors.get(actor).cloned())
}

#[cfg(not(target_arch = "wasm32"))]
extern "C" fn read_number(
    pointer: *mut c_void,
    what: u32,
    a: Str,
    b: Str,
    arg: f64,
    out: *mut f64,
) -> u32 {
    let ctx = unsafe { ctx(pointer) };
    let a = unsafe { a.as_str() };
    let b = unsafe { b.as_str() };
    let Some(value) = number_for(ctx.actor, what, a, b, arg) else {
        return abi::MISSING;
    };
    unsafe { *out = value };
    abi::OK
}

/// Asks a plugin reporter for a script: `a` is the plugin, `b` the block, a
/// separator and the slots as a JSON array. A failure is reported to the run
/// log and answers nothing.
/// A declared verb's reporter, as the block would answer it for `actor`.
/// A failure goes to the run log and reads as nothing.
fn verb_answer(actor: &str, verb: &str, args: &str) -> Option<Evaluated> {
    let answer = serde_json::from_str::<Vec<serde_json::Value>>(args)
        .map_err(|error| format!("{verb} got values it couldn't read: {error}"))
        .and_then(|args| {
            let args = blockloom_core::verbs::args_of(&args);
            sense::with_actor(actor, || blockloom_core::verbs::read(verb, &args))
        });
    match answer {
        Ok(answer) => Some(answer),
        Err(message) => {
            crate::send(&RuntimeMessage::Error {
                actor: actor.to_string(),
                message,
            });
            None
        }
    }
}

fn plugin_answer(actor: &str, plugin: &str, asked: &str) -> Option<Evaluated> {
    let (block, slots) = asked.split_once(abi::PLUGIN_SEP)?;
    let fail = |message: String| {
        crate::send(&RuntimeMessage::Error {
            actor: actor.to_string(),
            message,
        });
        None
    };
    let slots: Vec<serde_json::Value> = match serde_json::from_str(slots) {
        Ok(slots) => slots,
        Err(error) => {
            return fail(format!(
                "{plugin}/{block} got slot values it couldn't read: {error}"
            ));
        }
    };
    let slots: Vec<Evaluated> = slots
        .iter()
        .map(|slot| match slot {
            serde_json::Value::Number(n) => Evaluated::Number(n.as_f64().unwrap_or(0.0)),
            serde_json::Value::String(text) => Evaluated::Text(text.clone()),
            serde_json::Value::Bool(value) => Evaluated::Bool(*value),
            other => Evaluated::Text(other.to_string()),
        })
        .collect();
    match sense::plugin_read(plugin, block, &slots) {
        Ok(answer) => Some(answer),
        Err(message) => fail(message),
    }
}

pub fn number_for(actor: &str, what: u32, a: &str, b: &str, arg: f64) -> Option<f64> {
    let bool_as = |value: bool| Some(if value { 1.0 } else { 0.0 });
    match what {
        abi::READ_POSITION => sense::read(|s| {
            s.actors
                .get(actor)
                .map(|me| me.position[axis_of(arg).index()] as f64)
        }),
        abi::READ_ROTATION => sense::read(|s| {
            s.actors
                .get(actor)
                .map(|me| me.rotation[axis_of(arg).index()] as f64)
        }),
        abi::READ_SCALE => sense::read(|s| s.actors.get(actor).map(|me| me.scale as f64)),
        abi::READ_VISIBLE => bool_as(me(actor)?.visible),
        abi::READ_TIMER => Some(sense::read(|sensors| sensors.time)),
        abi::READ_KEY_DOWN => {
            let key = sense::normalize_key(a);
            blockloom_core::touch_controls::note_key(&key);
            bool_as(sense::read(|sensors| sensors.keys.contains(&key)))
        }
        abi::READ_MOUSE => {
            let index = if arg as i32 == 1 { 1 } else { 0 };
            Some(sense::read(|sensors| sensors.mouse[index]) as f64)
        }
        abi::READ_MOUSE_DOWN => bool_as(sense::read(|sensors| sensors.mouse_down)),
        abi::READ_MOUSE_DELTA => {
            let index = if arg as i32 == 1 { 1 } else { 0 };
            Some(sense::read(|sensors| sensors.mouse_delta[index]) as f64)
        }
        abi::READ_MOUSE_LOCKED => bool_as(sense::read(|sensors| sensors.mouse_locked)),
        abi::READ_MOUSE_BUTTON => {
            let button = a.trim().to_lowercase();
            bool_as(sense::read(|sensors| {
                if button == "left" {
                    sensors.mouse_down
                } else {
                    sensors.mouse_buttons.contains(&button)
                }
            }))
        }
        abi::READ_ACTION_DOWN => {
            blockloom_core::touch_controls::note_action(a);
            bool_as(sense::read(|sensors| {
                sensors
                    .actions
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case(a.trim()))
                    .is_some_and(|(_, action)| action.held)
            }))
        }
        abi::READ_ACTION_PRESSED => {
            blockloom_core::touch_controls::note_action(a);
            bool_as(sense::read(|sensors| {
                sensors
                    .actions
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case(a.trim()))
                    .is_some_and(|(_, action)| action.pressed)
            }))
        }
        abi::READ_ACTION_RELEASED => {
            blockloom_core::touch_controls::note_action(a);
            bool_as(sense::read(|sensors| {
                sensors
                    .actions
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case(a.trim()))
                    .is_some_and(|(_, action)| action.released)
            }))
        }
        abi::READ_ACTION_VALUE => {
            blockloom_core::touch_controls::note_action(a);
            Some(sense::read(|sensors| {
                sensors
                    .actions
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case(a.trim()))
                    .map(|(_, action)| action.value as f64)
                    .unwrap_or(0.0)
            }))
        }
        abi::READ_TOUCH_COUNT => Some(sense::read(|sensors| sensors.touches.len() as f64)),
        abi::READ_TOUCH => {
            // Even args are x, odd are y, of the 1-based index they halve to.
            let slot = arg as usize;
            let (index, axis) = (slot / 2, slot % 2);
            Some(sense::read(|sensors| {
                index
                    .checked_sub(1)
                    .and_then(|i| sensors.touches.get(i))
                    .map(|touch| touch.position[axis] as f64)
                    .unwrap_or(0.0)
            }))
        }
        abi::READ_PLAYER_COUNT => Some(sense::read(|s| s.player_count() as f64)),
        abi::READ_PLAYER_CONNECTED => bool_as(sense::read(|s| s.player_connected(arg))),
        abi::READ_DEDICATED_SERVER => bool_as(sense::read(|s| s.dedicated)),
        abi::READ_PLAYER_KEY_DOWN => {
            let key = sense::normalize_key(a);
            if arg == 1.0 {
                blockloom_core::touch_controls::note_key(&key);
            }
            bool_as(sense::read(|s| s.player_key_down(arg, &key)))
        }
        abi::READ_GAMEPAD_CONNECTED => bool_as(sense::read(|sensors| sensors.gamepad_connected)),
        abi::READ_GAMEPAD_AXIS => {
            let axis = blockloom_core::input::normalize_pad_axis(a);
            Some(sense::read(|sensors| {
                sensors.gamepad_axes.get(&axis).copied().unwrap_or(0.0) as f64
            }))
        }
        abi::READ_GAMEPAD_BUTTON => {
            let button = blockloom_core::input::normalize_pad_button(a);
            bool_as(sense::read(|sensors| {
                sensors.gamepad_buttons.contains(&button)
            }))
        }
        abi::READ_GAME_PAUSED => bool_as(sense::read(|sensors| sensors.paused)),
        abi::READ_UI_SHOWN => bool_as(sense::read(|sensors| {
            sensors
                .ui
                .get(a.trim())
                .is_some_and(|element| element.shown)
        })),
        abi::READ_UI_EXISTS => bool_as(sense::read(|sensors| sensors.ui.contains_key(a.trim()))),
        abi::READ_UI_VALUE => sense::read(|sensors| {
            sensors
                .ui
                .get(a.trim())
                .and_then(|element| element.value.as_number().ok())
        }),
        abi::READ_TOUCHING => {
            let me = me(actor)?;
            if a.trim().is_empty() {
                return bool_as(!me.touching.is_empty());
            }
            bool_as(sense::read(|sensors| {
                me.touching.iter().any(|id| {
                    id == a
                        || sensors
                            .actors
                            .get(id)
                            .is_some_and(|other| other.name.eq_ignore_ascii_case(a))
                })
            }))
        }
        abi::READ_DISTANCE_TO => {
            let me = me(actor)?;
            sense::read(|sensors| {
                let to = if a.eq_ignore_ascii_case("mouse") {
                    [sensors.mouse[0], sensors.mouse[1], me.position[2]]
                } else {
                    sensors.find(a)?.position
                };
                let d = |i: usize| (me.position[i] - to[i]) as f64;
                Some((d(0) * d(0) + d(1) * d(1) + d(2) * d(2)).sqrt())
            })
        }
        abi::READ_HAS_COMPONENT => bool_as(me(actor)?.attached.contains(a.trim())),
        abi::READ_FIELD => me(actor)?
            .components
            .get(a.trim())?
            .get(b.trim())?
            .as_number()
            .ok(),
        abi::READ_IS_CLONE => bool_as(me(actor)?.is_clone),
        abi::READ_SOUND_PLAYING => {
            bool_as(sense::read(|sensors| sensors.sounds.contains(a.trim())))
        }
        abi::READ_BUS_VOLUME => {
            let bus = SoundBus::parse(a)?;
            Some(
                sense::read(|sensors| sensors.bus_volumes.get(&bus).copied().unwrap_or(100.0))
                    as f64,
            )
        }
        abi::READ_FRAME_TIME => Some(sense::read(|s| s.performance.frame_ms)),
        abi::READ_DRAW_CALLS => Some(sense::read(|s| s.performance.draw_calls) as f64),
        abi::READ_DLSS_AVAILABLE => bool_as(sense::read(|s| s.performance.dlss_available)),
        abi::READ_CUTSCENE_TIME => Some(sense::read(|s| s.cutscene_time) as f64),
        abi::READ_CAMERA_2D => {
            let camera = sense::read(|s| s.camera2d);
            match a
                .trim()
                .to_ascii_lowercase()
                .replace(['_', '-'], " ")
                .as_str()
            {
                "zoom" => Some(camera.zoom as f64),
                "rotation" => Some(camera.rotation as f64),
                "at bounds" => bool_as(camera.at_bounds),
                "shaking" => bool_as(camera.shaking),
                "cover" => Some(camera.cover as f64),
                _ => None,
            }
        }
        abi::READ_CAMERA_POSITION | abi::READ_CAMERA_DIRECTION => {
            let axis = match a.trim().to_ascii_lowercase().as_str() {
                "x" => 0,
                "y" => 1,
                "z" => 2,
                _ => return None,
            };
            Some(sense::read(|s| {
                if what == abi::READ_CAMERA_POSITION {
                    s.camera.position[axis]
                } else {
                    s.camera.forward[axis]
                }
            }) as f64)
        }
        abi::READ_LIGHT_LEVEL => {
            let mut at = a.split_whitespace().map(|n| n.parse::<f32>().ok());
            let (x, y) = (at.next()??, at.next()??);
            Some(sense::read(|s| s.light2d.level_at([x, y])) as f64)
        }
        abi::READ_IS_NIGHT => bool_as(sense::read(|s| s.light2d.night)),
        abi::READ_ATMOSPHERE => sense::read(|sensors| sensors.atmosphere.field(a)),
        abi::READ_PLUGIN => plugin_answer(actor, a, b)?.as_number().ok(),
        abi::READ_VERB => verb_answer(actor, a, b)?.as_number().ok(),
        abi::READ_WATER => {
            let mut at = a.split_whitespace().map(|n| n.parse::<f32>().ok());
            let (x, z) = (at.next()??, at.next().flatten().unwrap_or(0.0));
            let sample = sense::read(|sensors| sensors.water.surface_at(x, z).map(|(_, s)| s))?;
            water_reading(&sample, b).map(f64::from)
        }
        abi::READ_UNDERWATER => {
            let position = if a.trim().is_empty() {
                me(actor)?.position
            } else {
                sense::read(|sensors| sensors.find(a.trim()).map(|found| found.position))?
            };
            bool_as(sense::read(|sensors| sensors.water.underwater(position)))
        }
        abi::READ_TILE_AT => {
            let mut at = a.split_whitespace().map(|n| n.parse::<f32>().ok());
            let (x, y) = (at.next()??, at.next()??);
            let z = at.next().flatten().unwrap_or(0.0);
            sense::read(|sensors| sensors.level.tile_at([x, y, z], b).ok()).map(f64::from)
        }
        abi::READ_PARTICLES => {
            let me = me(actor)?;
            let what = a.trim().to_ascii_lowercase();
            if what == "alive" {
                return Some(me.particles.alive as f64);
            }
            let (event, axis) = what.split_once(' ').unwrap_or((&what, ""));
            let event = blockloom_core::vfx::ParticleEvent::parse(event)?;
            if axis.is_empty() {
                return Some(me.particles.count(event) as f64);
            }
            let at = me.particles.at(event).unwrap_or(me.position);
            let index = match axis.trim() {
                "x" => 0,
                "y" => 1,
                "z" => 2,
                _ => return None,
            };
            Some(at[index] as f64)
        }
        abi::READ_IS_TWEENING => bool_as(me(actor)?.tweening),
        abi::READ_ANIM_FRAME => Some(me(actor)?.anim_frame as f64),
        abi::READ_ANIM_PLAYING => bool_as(me(actor)?.anim_playing),
        abi::READ_ACTOR_COUNT => Some(sense::read(|sensors| sensors.count_named(a)) as f64),
        abi::READ_POSITION_OF => {
            let axis = axis_of(arg).index();
            sense::read(|sensors| {
                sensors
                    .find(a.trim())
                    .map(|other| other.position[axis] as f64)
            })
        }
        abi::READ_LOCAL_POSITION => Some(me(actor)?.local_position[axis_of(arg).index()] as f64),
        abi::READ_LOCAL_POSITION_OF => {
            let axis = axis_of(arg).index();
            sense::read(|sensors| {
                sensors
                    .find(a.trim())
                    .map(|other| other.local_position[axis] as f64)
            })
        }
        abi::READ_CASTS_SHADOWS => {
            let casts = if a.trim().is_empty() {
                me(actor)?.casts_shadows
            } else {
                sense::read(|sensors| sensors.find(a.trim()).map(|found| found.casts_shadows))?
            };
            Some(if casts { 1.0 } else { 0.0 })
        }
        abi::READ_IS_TRIGGER => {
            let target = trigger_target(actor, a)?;
            Some(if target { 1.0 } else { 0.0 })
        }
        abi::READ_COLLISION_LAYER => {
            let layer = if a.trim().is_empty() {
                me(actor)?.layer
            } else {
                sense::read(|sensors| sensors.find(a.trim()).map(|found| found.layer))?
            };
            Some(layer as f64)
        }
        abi::READ_RAY_DISTANCE => {
            let from = parse_triple(a)?;
            let to = parse_triple(b)?;
            nearest_ray(actor, from, to).map(|hit| hit.distance as f64)
        }
        abi::READ_QUERY => match query::read_field(
            actor,
            arg.max(0.0) as usize,
            query::HitField::parse(a).filter(|field| !field.is_text())?,
            actor_name,
        ) {
            query::HitValue::Number(number) => Some(number),
            query::HitValue::Text(_) => None,
        },
        abi::READ_CONTROLLER => Some(blockloom_core::physics::controller::read_number(
            actor,
            a,
            arg.max(0.0) as usize,
        )),
        abi::READ_VELOCITY => {
            let axis = axis_of(arg).index();
            if a.trim().is_empty() {
                Some(me(actor)?.velocity[axis] as f64)
            } else {
                sense::read(|sensors| {
                    sensors
                        .find(a.trim())
                        .map(|other| other.velocity[axis] as f64)
                })
            }
        }
        abi::READ_ANGULAR_VELOCITY => {
            let axis = axis_of(arg).index();
            if a.trim().is_empty() {
                Some(me(actor)?.angular_velocity[axis] as f64)
            } else {
                sense::read(|sensors| {
                    sensors
                        .find(a.trim())
                        .map(|other| other.angular_velocity[axis] as f64)
                })
            }
        }
        abi::READ_MASS => {
            if a.trim().is_empty() {
                Some(me(actor)?.mass as f64)
            } else {
                sense::read(|sensors| sensors.find(a.trim()).map(|other| other.mass as f64))
            }
        }
        abi::READ_GROUNDED => {
            let grounded = if a.trim().is_empty() {
                me(actor)?.grounded
            } else {
                sense::read(|sensors| sensors.find(a.trim()).map(|other| other.grounded))?
            };
            bool_as(grounded)
        }
        abi::READ_DATA => {
            let key = a.trim();
            if key.is_empty() {
                return None;
            }
            SCRIPT_DATA.with(|data| {
                let data = data.borrow();
                // A nonzero arg probes presence: either kind answers 1.0.
                if arg != 0.0 {
                    data.has(actor, key).then_some(1.0)
                } else {
                    data.get_number(actor, key)
                }
            })
        }
        abi::READ_VARIABLE => Some(script_variable_number(actor, a)),
        abi::READ_LIST_LENGTH => Some(script_list_len(actor, a) as f64),
        abi::READ_LIST_ITEM => script_list_number(actor, a, arg),
        abi::READ_LIST_CONTAINS => script_list_report(
            actor,
            "ListContains",
            vec![Evaluated::Text(a.to_string()), script_needle(b, arg)],
        )
        .and_then(evaluated_number),
        abi::READ_LIST_AMOUNT | abi::READ_LIST_INDEX_OF => script_list_report(
            actor,
            if what == abi::READ_LIST_AMOUNT {
                "ListAmount"
            } else {
                "ListItemNumber"
            },
            vec![script_needle(b, arg), Evaluated::Text(a.to_string())],
        )
        .and_then(evaluated_number),
        abi::READ_LIST_HAS_INDEX => script_list_report(
            actor,
            "ListItemExists",
            vec![Evaluated::Number(arg), Evaluated::Text(a.to_string())],
        )
        .and_then(evaluated_number),
        abi::READ_DICT_SIZE => {
            script_dict_report(actor, "DictSize", vec![Evaluated::Text(a.to_string())])
                .and_then(evaluated_number)
        }
        abi::READ_DICT_HAS_KEY => script_dict_report(
            actor,
            "DictHasKey",
            vec![
                Evaluated::Text(a.to_string()),
                Evaluated::Text(b.to_string()),
            ],
        )
        .and_then(evaluated_number),
        abi::READ_DICT_VALUE => script_dict_report(
            actor,
            "DictValue",
            vec![
                Evaluated::Text(b.to_string()),
                Evaluated::Text(a.to_string()),
            ],
        )
        .and_then(evaluated_number),
        _ => None,
    }
}

/// The block variable `actor` reads as a number: its own value first, then
/// the shared one, else 0. Mirrors what the canvas reporter answers.
fn script_variable_number(actor: &str, name: &str) -> f64 {
    let name = name.trim();
    if name.is_empty() {
        return 0.0;
    }
    SCRIPT_VARS.with(|vars| {
        let vars = vars.borrow();
        let Some(vars) = vars.as_ref() else {
            return 0.0;
        };
        vars.read(actor, name).as_number().unwrap_or(0.0)
    })
}

/// How many items the block list `actor` reads holds. Unknown names read
/// as 0, like the length reporter.
fn script_list_len(actor: &str, name: &str) -> usize {
    let name = name.trim();
    if name.is_empty() {
        return 0;
    }
    SCRIPT_LISTS.with(|stored| {
        let stored = stored.borrow();
        let Some(stored) = stored.as_ref() else {
            return 0;
        };
        stored.snapshot_for(actor).get(name).map_or(0, Vec::len)
    })
}

/// The 1-based item `index` as a number, or [`None`] for an unknown list or
/// an out-of-range index. Text that reads as a number answers with it.
fn script_list_number(actor: &str, name: &str, index: f64) -> Option<f64> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    SCRIPT_LISTS.with(|stored| {
        let stored = stored.borrow();
        let stored = stored.as_ref()?;
        let lists = stored.snapshot_for(actor);
        let list = lists.get(name)?;
        let at = blockloom_core::blocks::list_index(index, list.len(), false)?;
        match &list[at] {
            blockloom_core::blocks::ListItem::Number(n) => Some(*n),
            blockloom_core::blocks::ListItem::Text(text) => text.trim().parse().ok(),
        }
    })
}

/// The block variable `actor` reads, as text. Unknown names read as `"0"`,
/// the way a canvas reporter shows one.
fn script_variable_text(actor: &str, name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        return "0".to_string();
    }
    SCRIPT_VARS.with(|vars| {
        let vars = vars.borrow();
        let Some(vars) = vars.as_ref() else {
            return "0".to_string();
        };
        vars.read(actor, name).as_text()
    })
}

/// The 1-based item of the block list `actor` reads, as text, or [`None`]
/// for an unknown list or an out-of-range index.
fn script_list_text(actor: &str, name: &str, index: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let index = index.trim().parse::<f64>().ok()?;
    SCRIPT_LISTS.with(|stored| {
        let stored = stored.borrow();
        let stored = stored.as_ref()?;
        let lists = stored.snapshot_for(actor);
        let list = lists.get(name)?;
        let at = blockloom_core::blocks::list_index(index, list.len(), false)?;
        Some(list[at].evaluated().as_text())
    })
}

/// The nearest collider on a segment, asked of the physics world as `actor`.
/// Nothing found, or no world to ask, is `None`.
fn nearest_ray(actor: &str, from: [f32; 3], to: [f32; 3]) -> Option<query::QueryHit> {
    if !query::available() {
        return None;
    }
    let request = query::QueryRequest::Ray {
        from,
        to,
        all: false,
    };
    let filter = query::QueryFilter::as_actor(actor);
    query::dispatch(&request, &filter, 1)
        .hits
        .into_iter()
        .next()
}

/// The nearest collider within `radius` of `center`.
fn nearest_within(actor: &str, center: [f32; 3], radius: f32) -> Option<query::QueryHit> {
    if !query::available() {
        return None;
    }
    let request = query::QueryRequest::Closest {
        point: center,
        max_distance: radius.max(0.0),
    };
    let filter = query::QueryFilter::as_actor(actor);
    query::dispatch(&request, &filter, 1)
        .hits
        .into_iter()
        .next()
}

/// Appends `item` to the block list `actor` writes. A name nobody declared
/// is a no-op, like the add block.
fn script_list_edit(
    actor: &str,
    name: &str,
    f: impl FnOnce(&mut Vec<blockloom_core::blocks::ListItem>),
) {
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    SCRIPT_LISTS.with(|stored| {
        if let Some(stored) = stored.borrow().as_ref() {
            stored.with_list_mut(actor, name, f);
        }
    });
}

/// Mutates the dict `actor` writes by that name; unknown names are a no-op.
fn script_dict_edit(
    actor: &str,
    name: &str,
    f: impl FnOnce(&mut Vec<blockloom_core::blocks::DictEntry>),
) {
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    SCRIPT_DICTS.with(|stored| {
        if let Some(stored) = stored.borrow().as_ref() {
            stored.with_dict_mut(actor, name, f);
        }
    });
}

/// A list reporter answered through the shared `Lists::read`, so a script and
/// the blocks agree on every edge. `args` follow the op's own argument order.
fn script_list_report(actor: &str, op: &str, args: Vec<Evaluated>) -> Option<Evaluated> {
    SCRIPT_LISTS.with(|stored| {
        let stored = stored.borrow();
        stored
            .as_ref()?
            .read(actor, op, args.into_iter().map(Ok).collect())
            .ok()
    })
}

fn script_dict_report(actor: &str, op: &str, args: Vec<Evaluated>) -> Option<Evaluated> {
    SCRIPT_DICTS.with(|stored| {
        let stored = stored.borrow();
        stored
            .as_ref()?
            .read(actor, op, args.into_iter().map(Ok).collect())
            .ok()
    })
}

/// A NaN argument explicitly selects text, including an empty string.
fn script_needle(text: &str, number: f64) -> Evaluated {
    if text.is_empty() && !number.is_nan() {
        Evaluated::Number(number)
    } else {
        Evaluated::Text(text.to_string())
    }
}

fn evaluated_number(value: Evaluated) -> Option<f64> {
    value.as_number().ok()
}

fn script_list_push(actor: &str, name: &str, item: blockloom_core::blocks::ListItem) {
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    SCRIPT_LISTS.with(|stored| {
        if let Some(stored) = stored.borrow().as_ref() {
            stored.with_list_mut(actor, name, |list| list.push(item));
        }
    });
}

/// Inserts `item` at the 1-based `index`, allowing one past the end. Out of
/// range changes nothing.
fn script_list_insert(actor: &str, name: &str, index: f64, item: blockloom_core::blocks::ListItem) {
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    SCRIPT_LISTS.with(|stored| {
        if let Some(stored) = stored.borrow().as_ref() {
            stored.with_list_mut(actor, name, |list| {
                if let Some(at) = blockloom_core::blocks::list_index(index, list.len(), true) {
                    list.insert(at, item);
                }
            });
        }
    });
}

/// Replaces the 1-based `index` with `item`. Out of range changes nothing.
fn script_list_replace(
    actor: &str,
    name: &str,
    index: f64,
    item: blockloom_core::blocks::ListItem,
) {
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    SCRIPT_LISTS.with(|stored| {
        if let Some(stored) = stored.borrow().as_ref() {
            stored.with_list_mut(actor, name, |list| {
                if let Some(at) = blockloom_core::blocks::list_index(index, list.len(), false) {
                    list[at] = item;
                }
            });
        }
    });
}

/// Deletes the 1-based `index`. Out of range changes nothing.
fn script_list_delete(actor: &str, name: &str, index: f64) {
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    SCRIPT_LISTS.with(|stored| {
        if let Some(stored) = stored.borrow().as_ref() {
            stored.with_list_mut(actor, name, |list| {
                if let Some(at) = blockloom_core::blocks::list_index(index, list.len(), false) {
                    list.remove(at);
                }
            });
        }
    });
}

/// The name blocks use for an actor id, or the id itself when it has none.
fn actor_name(id: &str) -> String {
    sense::read(|sensors| {
        sensors
            .actors
            .get(id)
            .map(|actor| actor.name.clone())
            .unwrap_or_else(|| id.to_string())
    })
}

/// Whether `target` is a trigger: empty names the running actor itself.
fn trigger_target(running: &str, target: &str) -> Option<bool> {
    if target.trim().is_empty() {
        return Some(me(running)?.trigger);
    }
    sense::read(|sensors| sensors.find(target.trim()).map(|found| found.trigger))
}

/// Which running id a cross-actor write means. Empty, `me` and `myself`
/// mean the running actor; otherwise an id wins over a name, like
/// `Sensors::find` does. `None` is nothing at all.
fn script_target_id(running: &str, wanted: &str) -> Option<String> {
    let wanted = wanted.trim();
    if wanted.is_empty()
        || wanted.eq_ignore_ascii_case("myself")
        || wanted.eq_ignore_ascii_case("me")
    {
        return Some(running.to_string());
    }
    sense::read(|sensors| {
        if sensors.actors.contains_key(wanted) {
            return Some(wanted.to_string());
        }
        sensors
            .actors
            .iter()
            .find(|(_, other)| other.name.eq_ignore_ascii_case(wanted))
            .map(|(id, _)| id.clone())
    })
}

/// The id a cross-actor write applies to, or an error for the running actor
/// when nothing answers to `wanted`.
fn target_or_error(ctx: &mut Ctx, wanted: &str) -> Option<String> {
    let running = ctx.actor.to_string();
    match script_target_id(&running, wanted) {
        Some(id) => Some(id),
        None => {
            ctx.asked.effects.push(Effect::Error {
                actor: running,
                message: format!("there's no actor named \"{wanted}\""),
            });
            None
        }
    }
}

/// Three space-separated numbers, as the prelude sends a point across.
fn parse_triple(text: &str) -> Option<[f32; 3]> {
    let mut numbers = text.split_whitespace().map(|part| part.parse::<f32>());
    let x = numbers.next()?.ok()?;
    let y = numbers.next()?.ok()?;
    let z = numbers.next()?.ok()?;
    Some([x, y, z])
}

// Copy only the numeric pose while the snapshot is borrowed.
pub fn pose_bytes_for(actor: &str, target: &str) -> Option<[u8; abi::POSE_BYTES]> {
    let target = target.trim();
    sense::read(|s| {
        let me = if target.is_empty() {
            s.actors.get(actor)
        } else {
            s.find(target)
        }?;
        let mut bytes = [0u8; abi::POSE_BYTES];
        for (chunk, value) in bytes
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(me.position.into_iter().chain(me.rotation).chain([me.scale]))
        {
            chunk.copy_from_slice(&value.to_le_bytes());
        }
        Some(bytes)
    })
}

#[cfg(not(target_arch = "wasm32"))]
extern "C" fn read_text(
    pointer: *mut c_void,
    what: u32,
    a: Str,
    b: Str,
    out: *mut u8,
    capacity: usize,
    length: *mut usize,
) -> u32 {
    let ctx = unsafe { ctx(pointer) };
    let a = unsafe { a.as_str() };
    let b = unsafe { b.as_str() };
    if what == abi::BYTES_POSE {
        let Some(answer) = pose_bytes_for(ctx.actor, a) else {
            return abi::MISSING;
        };
        unsafe { *length = answer.len() };
        if capacity < answer.len() {
            return abi::TOO_LONG;
        }
        unsafe { std::ptr::copy_nonoverlapping(answer.as_ptr(), out, answer.len()) };
        return abi::OK;
    }
    let Some(answer) = text_for(ctx.actor, what, a, b) else {
        return abi::MISSING;
    };
    // Always report the length, so a caller told the buffer was too small
    // knows exactly how big to make the next one.
    unsafe { *length = answer.len() };
    if answer.len() > capacity {
        return abi::TOO_LONG;
    }
    unsafe { std::ptr::copy_nonoverlapping(answer.as_ptr(), out, answer.len()) };
    abi::OK
}

pub fn text_for(actor: &str, what: u32, a: &str, b: &str) -> Option<String> {
    match what {
        abi::TEXT_ACTOR_NAME => me(actor).map(|me| me.name),
        abi::TEXT_FIELD => me(actor)
            .and_then(|me| me.components.get(a.trim())?.get(b.trim()).cloned())
            .map(|value| value.as_text()),
        abi::TEXT_ACTOR_ID => Some(actor.to_string()),
        // An actor with no parent and one that made nothing both answer
        // `MISSING`, which the prelude turns into `None`.
        abi::TEXT_PARENT => me(actor).map(|me| me.parent).filter(|id| !id.is_empty()),
        abi::TEXT_NEW_ACTOR => me(actor)
            .map(|me| me.last_created)
            .filter(|id| !id.is_empty()),
        abi::TEXT_ENTERED_ROOM => sense::read(|sensors| sensors.level.entered.get(actor).cloned()),
        abi::TEXT_ROOM => {
            let position = if a.trim().is_empty() {
                me(actor)?.position
            } else {
                sense::read(|sensors| sensors.find(a.trim()).map(|found| found.position))?
            };
            sense::read(|sensors| {
                sensors
                    .level
                    .room_at(position)
                    .map(|room| room.name.clone())
            })
        }
        abi::TEXT_UI_VALUE => sense::read(|sensors| {
            sensors
                .ui
                .get(a.trim())
                .map(|element| element.value.as_text())
        }),
        abi::TEXT_UI_TEXT => {
            sense::read(|sensors| sensors.ui.get(a.trim()).map(|element| element.text.clone()))
        }
        // An empty answer is [`MISSING`], which a script reads as "nobody
        // holds it" - the same shape `the parent` uses for none.
        abi::TEXT_UI_FOCUS => {
            sense::read(|sensors| Some(sensors.ui_focus.clone()).filter(|id| !id.is_empty()))
        }
        abi::TEXT_RAY_HIT => (|| {
            let from = parse_triple(a)?;
            let to = parse_triple(b)?;
            Some(actor_name(&nearest_ray(actor, from, to)?.actor)).filter(|name| !name.is_empty())
        })(),
        abi::TEXT_CIRCLE_HIT => (|| {
            let at = parse_triple(a)?;
            let radius = b.trim().parse::<f32>().ok()?;
            let hit = nearest_within(actor, at, radius)?;
            Some(actor_name(&hit.actor)).filter(|name| !name.is_empty())
        })(),
        abi::TEXT_QUERY => {
            let field = query::HitField::parse(a).filter(|field| field.is_text())?;
            let index = b.trim().parse::<usize>().ok()?;
            match query::read_field(actor, index, field, actor_name) {
                query::HitValue::Text(text) => Some(text).filter(|text| !text.is_empty()),
                query::HitValue::Number(_) => None,
            }
        }
        abi::TEXT_CONTROLLER => {
            let index = b.trim().parse::<usize>().ok()?;
            let text = blockloom_core::physics::controller::read_text(actor, a, index);
            let text = if a.trim() == "actor" && !text.is_empty() {
                actor_name(&text)
            } else {
                text
            };
            Some(text).filter(|text| !text.is_empty())
        }
        abi::TEXT_CURRENT_CLIP => me(actor)
            .map(|me| me.anim_clip)
            .filter(|clip| !clip.is_empty()),
        abi::TEXT_CURRENT_SCENE => sense::read(|sensors| {
            Some(sensors.current_scene.clone()).filter(|name| !name.is_empty())
        }),
        abi::TEXT_CURRENT_WEATHER => sense::read(|sensors| {
            Some(sensors.atmosphere.weather.clone()).filter(|name| !name.is_empty())
        }),
        abi::TEXT_CUTSCENE_NAME => sense::read(|sensors| {
            Some(sensors.cutscene_name.clone()).filter(|name| !name.is_empty())
        }),
        abi::TEXT_DATA => SCRIPT_DATA
            .with(|data| data.borrow().get_text(actor, a.trim()).map(str::to_string))
            .filter(|text| !text.is_empty()),
        abi::TEXT_VARIABLE => Some(script_variable_text(actor, a)),
        abi::TEXT_LIST_ITEM => script_list_text(actor, a, b),
        abi::TEXT_LIST_JSON => {
            script_list_report(actor, "ListAsJson", vec![Evaluated::Text(a.to_string())])
                .map(|v| v.as_text())
        }
        abi::TEXT_DICT_VALUE => script_dict_report(
            actor,
            "DictValue",
            vec![
                Evaluated::Text(b.to_string()),
                Evaluated::Text(a.to_string()),
            ],
        )
        .map(|v| v.as_text()),
        abi::TEXT_DICT_KEYS => {
            script_dict_report(actor, "DictKeys", vec![Evaluated::Text(a.to_string())])
                .map(|v| v.as_text())
        }
        abi::TEXT_DICT_JSON => {
            script_dict_report(actor, "DictAsJson", vec![Evaluated::Text(a.to_string())])
                .map(|v| v.as_text())
        }
        abi::TEXT_SAVE_SLOT => Some(sense::read(|sensors| {
            if sensors.current_save_slot.is_empty() {
                blockloom_core::save::DEFAULT_SLOT.to_string()
            } else {
                sensors.current_save_slot.clone()
            }
        })),
        abi::TEXT_SAVE_SLOTS => serde_json::to_string(&sense::read(|s| s.save_slots.clone())).ok(),
        abi::TEXT_LANGUAGE => Some(sense::read(|sensors| {
            if sensors.language.is_empty() {
                blockloom_core::locale::DEFAULT_LANGUAGE.to_string()
            } else {
                sensors.language.clone()
            }
        })),
        abi::TEXT_LOCALE_TEXT => Some(blockloom_core::sense::locale_text(a)),
        abi::TEXT_SCENE_NAMES => {
            serde_json::to_string(&sense::read(|s| s.scene_names.clone())).ok()
        }
        abi::TEXT_ACTIVE_VOLUMES => {
            serde_json::to_string(&sense::read(|s| s.atmosphere.volumes.clone())).ok()
        }
        abi::TEXT_CURRENT_QUALITY => Some(format!("{:?}", sense::read(|s| s.performance.quality))),
        abi::TEXT_PLUGIN => plugin_answer(actor, a, b).map(|answer| answer.as_text()),
        abi::TEXT_VERB => verb_answer(actor, a, b).map(|answer| answer.as_text()),
        abi::TEXT_EVENT => EVENT_WORDS.with(|words| {
            let words = words.borrow();
            let (subject, detail) = words.as_ref()?;
            Some(
                if a.trim() == "detail" {
                    detail
                } else {
                    subject
                }
                .clone(),
            )
        }),
        _ => None,
    }
}

#[cfg(not(target_arch = "wasm32"))]
extern "C" fn act(
    pointer: *mut c_void,
    what: u32,
    a: Str,
    b: Str,
    c: Str,
    numbers: *const f64,
    count: usize,
) {
    let ctx = unsafe { ctx(pointer) };
    let a = unsafe { a.as_str() };
    let b = unsafe { b.as_str() };
    let c = unsafe { c.as_str() };
    // A run of numbers rather than a fixed three, because one interface
    // element names ten at once. A short run reads as zeros from there on.
    let numbers: &[f64] = if numbers.is_null() || count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(numbers, count) }
    };
    act_for(ctx, what, a, b, c, numbers);
}

#[doc(hidden)]
pub fn act_for(ctx: &mut Ctx, what: u32, a: &str, b: &str, c: &str, numbers: &[f64]) {
    let actor = ctx.actor.to_string();
    let at = |index: usize| numbers.get(index).copied().unwrap_or(0.0);
    let (n0, n1, n2) = (at(0), at(1), at(2));
    let vector = [n0 as f32, n1 as f32, n2 as f32];
    let effect = match what {
        abi::ACT_MOVE => Effect::Move {
            actor,
            steps: n0 as f32,
        },
        abi::ACT_GO_TO => Effect::GoTo {
            actor,
            position: vector,
        },
        abi::ACT_NAVIGATE_TO => Effect::NavigateTo {
            actor,
            target: vector,
            speed: at(3) as f32,
        },
        abi::ACT_CHANGE_POSITION => Effect::ChangePosition {
            actor,
            axis: axis_of(n0),
            by: n1 as f32,
        },
        abi::ACT_TURN => Effect::Turn {
            actor,
            axis: axis_of(n0),
            degrees: n1 as f32,
        },
        abi::ACT_SET_ROTATION => Effect::SetRotation {
            actor,
            axis: axis_of(n0),
            degrees: n1 as f32,
        },
        abi::ACT_POINT_TOWARDS => Effect::PointTowards {
            actor,
            target: a.to_string(),
        },
        abi::ACT_SET_SCALE => Effect::SetScale {
            actor,
            factor: n0 as f32,
        },
        abi::ACT_APPLY_IMPULSE => Effect::ApplyImpulse {
            actor,
            impulse: vector,
        },
        abi::ACT_PHYSICS_QUERY => match query::QueryKind::parse(a) {
            Some(kind) => {
                let record = query::ask_call(
                    &actor,
                    kind,
                    query::TriggerPolicy::parse(b),
                    n0 as u32,
                    numbers.get(1..).unwrap_or(&[]),
                );
                match record.error {
                    Some(message) => Effect::Error { actor, message },
                    None => Effect::PhysicsQuery {
                        actor,
                        kind: kind.name().to_string(),
                        hits: record.hits.len(),
                    },
                }
            }
            None => Effect::Error {
                actor,
                message: format!("there's no query called \"{a}\""),
            },
        },
        abi::ACT_CONTROLLER => {
            match blockloom_core::physics::controller::run_op(&actor, a, vector) {
                Ok(flags) => Effect::Controller {
                    actor,
                    op: a.trim().to_string(),
                    vector,
                    flags,
                },
                Err(message) => Effect::Error { actor, message },
            }
        }
        abi::ACT_ADD_FORCE => match blockloom_core::physics::ForceMode::parse(a) {
            Some(mode) => Effect::AddForce {
                actor,
                mode,
                torque: b == "torque",
                vector,
            },
            None => Effect::Error {
                actor,
                message: format!("there's no force mode called \"{a}\""),
            },
        },
        abi::ACT_SET_VELOCITY => Effect::SetVelocity {
            actor,
            velocity: vector,
        },
        abi::ACT_SET_TRIGGER => Effect::SetTrigger {
            actor,
            trigger: n0 != 0.0,
        },
        abi::ACT_SET_COLLISION_LAYER => Effect::SetCollisionLayer {
            actor,
            layer: (n0.round() as i32).clamp(1, 8) as u8,
        },
        abi::ACT_SET_COLLISION_MASK => Effect::SetCollisionMask {
            actor,
            mask: (n0.round() as i32).clamp(0, 255) as u8,
        },
        abi::ACT_SAY => Effect::Say {
            actor,
            text: a.to_string(),
        },
        abi::ACT_SET_VISIBLE => Effect::SetVisible {
            actor,
            visible: n0 != 0.0,
        },
        abi::ACT_SET_COLOR => Effect::SetColor {
            actor,
            color: a.to_string(),
        },
        abi::ACT_SET_FIELD => Effect::SetComponentField {
            actor,
            component: a.trim().to_string(),
            field: b.trim().to_string(),
            value: Evaluated::Number(n0),
        },
        abi::ACT_SET_FIELD_TEXT => Effect::SetComponentField {
            actor,
            component: a.trim().to_string(),
            field: b.trim().to_string(),
            value: Evaluated::Text(c.to_string()),
        },
        abi::ACT_ATTACH => Effect::AttachComponent {
            actor,
            component: a.trim().to_string(),
        },
        abi::ACT_DETACH => Effect::DetachComponent {
            actor,
            component: a.trim().to_string(),
        },
        abi::ACT_SET_CAMERA_VIEW => Effect::SetCameraView {
            actor,
            view: view_of(n0),
        },
        abi::ACT_SET_CAMERA_PITCH => Effect::SetCameraPitch {
            actor,
            degrees: n0 as f32,
        },
        abi::ACT_SET_CAMERA_FOV => Effect::SetCameraFov {
            actor,
            fov: n0 as f32,
        },
        abi::ACT_UI_SHOW => Effect::ShowElement {
            element: UiElement {
                id: a.trim().to_string(),
                kind: UiKind::from_index(at(0) as usize),
                content: b.to_string(),
                anchor: UiAnchor::from_index(at(1) as usize),
                offset: [at(2) as f32, at(3) as f32],
                size: [at(4) as f32, at(5) as f32],
                parent: c.trim().to_string(),
                modal: UiKind::from_index(at(0) as usize) == UiKind::Panel && at(6) != 0.0,
                range: [at(7) as f32, at(8) as f32],
                value: ui_start(UiKind::from_index(at(0) as usize), at(6) != 0.0, at(9)),
            },
        },
        abi::ACT_UI_SET | abi::ACT_UI_SET_TEXT => {
            let Some(prop) = UiProp::from_name(b) else {
                return;
            };
            Effect::SetUiProp {
                id: a.trim().to_string(),
                prop,
                value: if what == abi::ACT_UI_SET_TEXT {
                    Evaluated::Text(c.to_string())
                } else {
                    Evaluated::Number(n0)
                },
            }
        }
        abi::ACT_UI_HIDE => Effect::HideElement {
            id: a.trim().to_string(),
            all: n0 != 0.0,
        },
        abi::ACT_UI_DELETE => Effect::DeleteElement {
            id: a.trim().to_string(),
        },
        abi::ACT_UI_FOCUS => Effect::SetFocus {
            id: a.trim().to_string(),
        },
        abi::ACT_UI_THEME => Effect::SetUiTheme {
            theme: UiTheme::from_index(n0 as usize),
        },
        abi::ACT_UI_SCREEN => Effect::SetScreenOpen {
            screen: a.trim().to_string(),
            open: n0 != 0.0,
        },
        abi::ACT_SAVE_VARIABLE => Effect::SaveVariable {
            actor,
            name: a.trim().to_string(),
            clear: n0 != 0.0,
        },
        abi::ACT_SET_PAUSED => Effect::SetPaused { paused: n0 != 0.0 },
        abi::ACT_STOP_ALL => Effect::Stopped,
        abi::ACT_SET_MOUSE_LOCKED => Effect::SetMouseLocked { locked: n0 != 0.0 },
        abi::ACT_RUMBLE_GAMEPAD => Effect::RumbleGamepad {
            strength: (n0 as f32).clamp(0.0, 100.0),
            duration: (n1 as f32).max(0.0),
        },
        abi::ACT_BIND_ACTION => Effect::BindAction {
            actor,
            action: a.trim().to_string(),
            binding: b.trim().to_string(),
        },
        abi::ACT_CLEAR_ACTION_BINDINGS => Effect::ClearActionBindings {
            actor,
            action: a.trim().to_string(),
        },
        abi::ACT_SET_PARENT => Effect::SetParent {
            actor,
            parent: a.trim().to_string(),
        },
        abi::ACT_PLAY_SOUND => {
            let sound = a.trim().to_string();
            if sound.is_empty() {
                ctx.asked.effects.push(Effect::Error {
                    actor: actor.clone(),
                    message: "which sound should I play?".to_string(),
                });
                return;
            }
            let at = if c.trim().is_empty() {
                Some(actor.clone())
            } else {
                // Id first, then name, the same order the blocks resolve in.
                let wanted = c.trim();
                let id = sense::read(|sensors| {
                    if sensors.actors.contains_key(wanted) {
                        Some(wanted.to_string())
                    } else {
                        sensors
                            .actors
                            .iter()
                            .find(|(_, other)| other.name.eq_ignore_ascii_case(wanted))
                            .map(|(id, _)| id.clone())
                    }
                });
                match id {
                    Some(id) => Some(id),
                    None => {
                        ctx.asked.effects.push(Effect::Error {
                            actor: actor.clone(),
                            message: format!("there's no actor named \"{c}\" to play at"),
                        });
                        return;
                    }
                }
            };
            Effect::PlaySound {
                actor,
                sound,
                volume: user_to_gain(n0),
                pitch: clamp_pitch(n1 as f32),
                loop_: n2 != 0.0,
                bus: SoundBus::parse(b).unwrap_or(SoundBus::Sfx),
                at,
            }
        }
        abi::ACT_STOP_SOUND => Effect::StopSound {
            actor,
            sound: a.trim().to_string(),
        },
        abi::ACT_SET_SOUND_VOLUME => {
            let sound = a.trim().to_string();
            if sound.is_empty() {
                ctx.asked.effects.push(Effect::Error {
                    actor: actor.clone(),
                    message: "which sound's volume should I set?".to_string(),
                });
                return;
            }
            Effect::SetSoundVolume {
                actor,
                sound,
                volume: user_to_gain(n0),
            }
        }
        abi::ACT_SET_SOUND_PITCH => {
            let sound = a.trim().to_string();
            if sound.is_empty() {
                ctx.asked.effects.push(Effect::Error {
                    actor: actor.clone(),
                    message: "which sound's pitch should I set?".to_string(),
                });
                return;
            }
            Effect::SetSoundPitch {
                actor,
                sound,
                pitch: clamp_pitch(n0 as f32),
            }
        }
        abi::ACT_SET_RENDER_SETTING => Effect::SetRenderSetting {
            setting: match blockloom_core::quality::Setting::parse(a) {
                Some(setting) => setting,
                None => return,
            },
            value: b.to_string(),
        },
        abi::ACT_SET_EXPOSURE => Effect::SetExposure { ev: n0 as f32 },
        abi::ACT_SET_LIGHT_INTENSITY => Effect::SetLightIntensity {
            actor,
            intensity: n0 as f32,
        },
        abi::ACT_TWEEN_SCALE => Effect::TweenScale {
            actor,
            factor: n0 as f32,
            seconds: n1 as f32,
            easing: blockloom_core::animation::TweenEasing::parse(b)
                .unwrap_or(blockloom_core::animation::TweenEasing::Linear),
        },
        abi::ACT_TWEEN_ROTATION => Effect::TweenRotation {
            actor,
            axis: axis_of(n0),
            degrees: n1 as f32,
            seconds: n2 as f32,
            easing: blockloom_core::animation::TweenEasing::parse(b)
                .unwrap_or(blockloom_core::animation::TweenEasing::Linear),
        },
        abi::ACT_TWEEN_COLOR => Effect::TweenColor {
            actor,
            color: a.to_string(),
            seconds: n0 as f32,
            easing: blockloom_core::animation::TweenEasing::parse(b)
                .unwrap_or(blockloom_core::animation::TweenEasing::Linear),
        },
        abi::ACT_STOP_TWEENS => Effect::StopTweens { actor },
        abi::ACT_PLAY_ANIMATION => Effect::PlayAnimation {
            actor,
            clip: a.trim().to_string(),
            speed: n0 as f32,
        },
        abi::ACT_STOP_ANIMATION => Effect::StopAnimation { actor },
        abi::ACT_SET_ANIMATION_SPEED => Effect::SetAnimationSpeed {
            actor,
            speed: n0 as f32,
        },
        abi::ACT_FIRE_ANIMATION_TRIGGER => Effect::FireAnimationTrigger {
            actor,
            name: a.trim().to_string(),
        },
        abi::ACT_SET_RIG_SLOT => Effect::SetRigSlot {
            actor,
            slot: a.trim().to_string(),
            attachment: b.trim().to_string(),
        },
        abi::ACT_SET_SLOT_TINT => Effect::SetSlotTint {
            actor,
            slot: a.trim().to_string(),
            color: b.to_string(),
        },
        abi::ACT_SET_IK_TARGET => Effect::SetIkTarget {
            actor,
            constraint: a.trim().to_string(),
            x: n0 as f32,
            y: n1 as f32,
        },
        abi::ACT_BURST_PARTICLES => Effect::BurstParticles {
            actor,
            count: (n0 as i64).clamp(0, 512) as u32,
        },
        abi::ACT_SET_EMITTER_DIAL => match blockloom_core::blocks::EmitterDial::parse(a) {
            Some(dial) => Effect::SetEmitterDial {
                actor,
                dial,
                value: n0 as f32,
            },
            None => Effect::Error {
                actor,
                message: format!("there's no emitter dial called \"{a}\""),
            },
        },
        abi::ACT_SET_EMITTER_PLAYING => Effect::SetEmitterPlaying {
            actor,
            playing: n0 != 0.0,
        },
        abi::ACT_SET_SPRITE_DIAL => match blockloom_core::blocks::SpriteDial::parse(a) {
            Some(dial) => Effect::SetSpriteDial {
                actor,
                dial,
                value: n0 as f32,
            },
            None => return,
        },
        abi::ACT_SET_EMISSIVE_STRENGTH => Effect::SetEmissiveStrength {
            actor,
            strength: n0 as f32,
        },
        abi::ACT_SET_HDR_OUTPUT => Effect::SetHdrOutput { enabled: n0 != 0.0 },
        abi::ACT_SET_PEAK_BRIGHTNESS => Effect::SetPeakBrightness { nits: n0 as f32 },
        abi::ACT_ENABLE_VOLUME => Effect::SetVolumeEnabled {
            actor,
            volume: a.trim().to_string(),
            enabled: n0 != 0.0,
        },
        abi::ACT_SET_VOLUME_WEIGHT => Effect::SetVolumeWeight {
            actor,
            volume: a.trim().to_string(),
            weight: n0 as f32,
        },
        abi::ACT_CAPTURE_PROBES => Effect::CaptureProbes,
        abi::ACT_SET_SHADOW_DISTANCE => Effect::SetShadowDistance {
            distance: n0 as f32,
        },
        abi::ACT_SET_LIGHT_SHADOWS => Effect::SetLightShadows {
            actor,
            enabled: n0 != 0.0,
        },
        abi::ACT_SET_RAY_TRACING => Effect::SetRayTracing { enabled: n0 != 0.0 },
        abi::ACT_SET_GI_BOUNCES => Effect::SetGiBounces { bounces: n0 as f32 },
        abi::ACT_SET_GI_SAMPLES => Effect::SetGiSamples { samples: n0 as f32 },
        abi::ACT_SET_FOG_DENSITY => Effect::SetFogDensity { density: n0 as f32 },
        abi::ACT_SET_AURORA => Effect::SetAurora { kp: n0 as f32 },
        abi::ACT_STRIKE_LIGHTNING => Effect::StrikeLightning { at: vector },
        abi::ACT_SET_LIGHTNING_RATE => Effect::SetLightningRate { rate: n0 as f32 },
        abi::ACT_SET_WIND => match blockloom_core::wind::WindProperty::parse(a) {
            Some(property) => Effect::SetWind {
                property,
                value: n0 as f32,
            },
            None => Effect::Error {
                actor,
                message: format!("there's no wind dial called \"{a}\""),
            },
        },
        abi::ACT_SET_CLOUD_DRIFT => Effect::SetCloudDrift { drift: vector },
        abi::ACT_SET_CLOUD_LAYER => {
            match blockloom_core::cloud_layers::CloudLayerProperty::parse(a) {
                Some(property) => Effect::SetCloudLayer {
                    layer: n0 as f32,
                    property,
                    value: n1 as f32,
                },
                None => Effect::Error {
                    actor,
                    message: format!("there's no cloud layer dial called \"{a}\""),
                },
            }
        }
        abi::ACT_SET_CLOUDS => match blockloom_core::clouds::CloudProperty::parse(a) {
            Some(property) => Effect::SetClouds {
                property,
                value: n0 as f32,
            },
            None => Effect::Error {
                actor,
                message: format!("there's no cloud dial called \"{a}\""),
            },
        },
        abi::ACT_SET_TIME_OF_DAY => Effect::SetTimeOfDay { time: n0 as f32 },
        abi::ACT_ADVANCE_TIME => Effect::AdvanceTime { hours: n0 as f32 },
        abi::ACT_SET_PRECIPITATION => match blockloom_core::director::PrecipitationKind::parse(a) {
            Some(property) => Effect::SetPrecipitation {
                property,
                value: n0 as f32,
            },
            None => Effect::Error {
                actor,
                message: format!("there's no precipitation called \"{a}\""),
            },
        },
        abi::ACT_BLEND_WEATHER => Effect::BlendWeather {
            weather: a.trim().to_string(),
            seconds: n0 as f32,
        },
        abi::ACT_PLAY_CUTSCENE => Effect::PlayCutscene {
            cutscene: a.trim().to_string(),
        },
        abi::ACT_SKIP_CUTSCENE => Effect::SkipCutscene,
        abi::ACT_CAMERA_SHAKE => Effect::CameraShake { amount: n0 as f32 },
        abi::ACT_SET_TIME_SCALE => Effect::SetTimeScale { scale: n0 as f32 },
        abi::ACT_HITSTOP => Effect::Hitstop { frames: n0 as f32 },
        abi::ACT_SET_LETTERBOX => Effect::SetLetterbox { on: n0 as f32 },
        abi::ACT_FADE_SCREEN => Effect::FadeScreen {
            color: blockloom_core::cinematic::normalize_fade(a),
        },
        abi::ACT_PAINT_TILE => Effect::PaintTile {
            actor,
            map: a.trim().to_string(),
            tile: (n0.floor() as i32).max(-1),
            x: n1 as f32,
            y: n2 as f32,
            z: at(3) as f32,
        },
        abi::ACT_SET_PARALLAX => match blockloom_core::tilemap::ParallaxAxis::parse(b) {
            Some(axis) => Effect::SetParallax {
                actor,
                layer: a.trim().to_string(),
                axis,
                value: n0 as f32,
            },
            None => Effect::Error {
                actor,
                message: format!("there's no parallax axis called \"{b}\""),
            },
        },
        abi::ACT_PLUGIN_CALL => match serde_json::from_str::<Vec<serde_json::Value>>(c) {
            Ok(args) => Effect::PluginCall {
                actor,
                plugin: a.to_string(),
                block: b.to_string(),
                args,
            },
            Err(error) => Effect::Error {
                actor,
                message: format!("{a}/{b} got slot values it couldn't read: {error}"),
            },
        },
        abi::ACT_VERB => match serde_json::from_str::<Vec<serde_json::Value>>(c) {
            Ok(args) => {
                blockloom_core::verbs::effect(&actor, a, &blockloom_core::verbs::args_of(&args))
            }
            Err(error) => Effect::Error {
                actor,
                message: format!("{a} got values it couldn't read: {error}"),
            },
        },
        abi::ACT_SWITCH_SCENE => Effect::SwitchScene {
            actor,
            scene: a.trim().to_string(),
            transition: normalize_scene_transition(b),
        },
        abi::ACT_SWITCH_SAVE_SLOT => Effect::SwitchSaveSlot {
            actor,
            slot: a.trim().to_string(),
        },
        abi::ACT_DELETE_SAVE_SLOT => Effect::DeleteSaveSlot {
            actor,
            slot: a.trim().to_string(),
        },
        abi::ACT_SET_LANGUAGE => Effect::SetLanguage {
            actor,
            language: a.trim().to_string(),
        },
        abi::ACT_SET_LOOK_2D => match blockloom_core::blocks::Look2dDial::parse(a) {
            Some(dial) => Effect::SetLook2d {
                dial,
                value: b.to_string(),
            },
            None => Effect::Error {
                actor,
                message: format!("script: {a:?} is not a 2D look dial"),
            },
        },
        abi::ACT_SET_WATER => match blockloom_core::water::WaterProperty::parse(a) {
            Some(property) => Effect::SetWater {
                actor,
                property,
                value: n0 as f32,
            },
            None => Effect::Error {
                actor,
                message: format!("there's no water dial called \"{a}\""),
            },
        },
        abi::ACT_SET_REVERB => Effect::SetReverb {
            preset: a.trim().to_string(),
        },
        abi::ACT_MUFFLE_UNDERWATER => Effect::SetUnderwaterMuffle {
            bus: SoundBus::parse(a).unwrap_or(SoundBus::Sfx),
            enabled: n0 != 0.0,
        },
        abi::ACT_SET_BUS_VOLUME => Effect::SetBusVolume {
            bus: SoundBus::parse(a).unwrap_or(SoundBus::Sfx),
            volume: user_to_gain(n0),
        },
        // The clone's own id isn't minted here: the VM registers it so the
        // copy's `when I start as a clone` strands have a scheduler slot,
        // and `the actor I made` answers with it next frame.
        abi::ACT_CREATE_CLONE => {
            ctx.asked.clones.push((actor, a.trim().to_string()));
            return;
        }
        abi::ACT_CREATE_ACTOR => {
            ctx.asked
                .created
                .push((actor, a.trim().to_string(), vector));
            return;
        }
        abi::ACT_DELETE_ACTOR => {
            ctx.asked.deleted.push((actor, a.trim().to_string()));
            return;
        }
        // A broadcast isn't a change to the world, so it isn't an effect:
        // the caller fires it at the VM once this run is over.
        abi::ACT_BROADCAST => {
            ctx.asked.messages.push(a.trim().to_string());
            return;
        }
        // A log line is for the editor, not the world, so it goes straight
        // out rather than through the effect list.
        abi::ACT_LOG => {
            crate::send(&RuntimeMessage::Say {
                actor,
                text: a.to_string(),
            });
            return;
        }
        // Per-actor storage lands at once rather than as an effect: it is
        // the script's own state, so a read straight after sees it.
        abi::ACT_SET_DATA => {
            SCRIPT_DATA.with(|data| data.borrow_mut().set_number(&actor, a.trim(), n0));
            return;
        }
        abi::ACT_SET_DATA_TEXT => {
            SCRIPT_DATA.with(|data| data.borrow_mut().set_text(&actor, a.trim(), c));
            return;
        }
        abi::ACT_CLEAR_DATA => {
            SCRIPT_DATA.with(|data| {
                let mut data = data.borrow_mut();
                if a.trim().is_empty() {
                    data.clear_actor(&actor);
                } else {
                    data.remove(&actor, a.trim());
                }
            });
            return;
        }
        // Block variables and lists land at once too, through the same
        // stores the VM writes: a canvas counter and a script counter stay
        // one counter, and a read straight after sees the write.
        abi::ACT_SET_VARIABLE => {
            let name = a.trim();
            if !name.is_empty() {
                SCRIPT_VARS.with(|vars| {
                    if let Some(vars) = vars.borrow().as_ref() {
                        vars.write(&actor, name, Evaluated::Number(n0));
                    }
                });
            }
            return;
        }
        abi::ACT_SET_VARIABLE_TEXT => {
            let name = a.trim();
            if !name.is_empty() {
                SCRIPT_VARS.with(|vars| {
                    if let Some(vars) = vars.borrow().as_ref() {
                        vars.write(&actor, name, Evaluated::Text(c.to_string()));
                    }
                });
            }
            return;
        }
        abi::ACT_LIST_ADD => {
            script_list_push(&actor, a, blockloom_core::blocks::ListItem::Number(n0));
            return;
        }
        abi::ACT_LIST_ADD_TEXT => {
            script_list_push(
                &actor,
                a,
                blockloom_core::blocks::ListItem::Text(c.to_string()),
            );
            return;
        }
        abi::ACT_LIST_INSERT => {
            script_list_insert(&actor, a, n0, blockloom_core::blocks::ListItem::Number(n1));
            return;
        }
        abi::ACT_LIST_INSERT_TEXT => {
            script_list_insert(
                &actor,
                a,
                n0,
                blockloom_core::blocks::ListItem::Text(c.to_string()),
            );
            return;
        }
        abi::ACT_LIST_REPLACE => {
            script_list_replace(&actor, a, n0, blockloom_core::blocks::ListItem::Number(n1));
            return;
        }
        abi::ACT_LIST_REPLACE_TEXT => {
            script_list_replace(
                &actor,
                a,
                n0,
                blockloom_core::blocks::ListItem::Text(c.to_string()),
            );
            return;
        }
        abi::ACT_LIST_DELETE => {
            script_list_delete(&actor, a, n0);
            return;
        }
        abi::ACT_LIST_REVERSE => {
            script_list_edit(&actor, a, |list| list.reverse());
            return;
        }
        abi::ACT_LIST_SHIFT => {
            script_list_edit(&actor, a, |list| {
                if !list.is_empty() {
                    let len = list.len();
                    let distance = n0.round() as isize;
                    if distance >= 0 {
                        list.rotate_right(distance as usize % len);
                    } else {
                        list.rotate_left(distance.unsigned_abs() % len);
                    }
                }
            });
            return;
        }
        abi::ACT_JSON_TO_LIST => match blockloom_core::blocks::parse_json_array(c) {
            Ok(items) => {
                script_list_edit(&actor, a, |list| *list = items);
                return;
            }
            Err(message) => Effect::Error { actor, message },
        },
        abi::ACT_DICT_SET | abi::ACT_DICT_SET_TEXT => {
            let item = if what == abi::ACT_DICT_SET {
                blockloom_core::blocks::DictItem::Number(n0)
            } else {
                blockloom_core::blocks::DictItem::Text(c.to_string())
            };
            let key = b.to_string();
            script_dict_edit(&actor, a, |dict| {
                blockloom_core::blocks::dict_set(dict, key, item)
            });
            return;
        }
        abi::ACT_DICT_DELETE_KEY => {
            let key = b.to_string();
            script_dict_edit(&actor, a, |dict| {
                blockloom_core::blocks::dict_remove(dict, &key);
            });
            return;
        }
        abi::ACT_DICT_CLEAR => {
            script_dict_edit(&actor, a, Vec::clear);
            return;
        }
        abi::ACT_JSON_TO_DICT => match blockloom_core::blocks::parse_json_object(c) {
            Ok(entries) => {
                script_dict_edit(&actor, a, |dict| *dict = entries);
                return;
            }
            Err(message) => Effect::Error { actor, message },
        },
        abi::ACT_SET_BODY => Effect::SetBody {
            actor,
            body: crate::body_of(a.trim()),
        },
        abi::ACT_SET_GRAVITY => Effect::SetGravity { gravity: vector },
        abi::ACT_SET_DENSITY => Effect::SetDensity {
            actor,
            density: n0 as f32,
        },
        abi::ACT_SET_MASS => Effect::SetMass {
            actor,
            mass: n0 as f32,
        },
        abi::ACT_SET_BODY_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            Effect::SetBody {
                actor: target,
                body: crate::body_of(b.trim()),
            }
        }
        abi::ACT_SET_DENSITY_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            Effect::SetDensity {
                actor: target,
                density: n0 as f32,
            }
        }
        abi::ACT_SET_MASS_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            Effect::SetMass {
                actor: target,
                mass: n0 as f32,
            }
        }
        abi::ACT_SET_TRAIL_ENABLED => Effect::SetTrailEnabled {
            actor,
            enabled: n0 != 0.0,
        },
        abi::ACT_GLIDE => Effect::Glide {
            actor,
            seconds: n0 as f32,
            target: [n1 as f32, n2 as f32, at(3) as f32],
            easing: blockloom_core::animation::TweenEasing::parse(b)
                .unwrap_or(blockloom_core::animation::TweenEasing::Linear),
        },
        abi::ACT_FRACTURE => match target_or_error(ctx, a) {
            Some(target) => Effect::Fracture { actor: target },
            None => return,
        },
        abi::ACT_SPLASH => Effect::Splash {
            at: vector,
            radius: at(3) as f32,
            strength: at(4) as f32,
        },
        abi::ACT_PUFF_SMOKE => Effect::PuffSmoke {
            at: vector,
            radius: at(3) as f32,
            strength: at(4) as f32,
        },
        abi::ACT_SPAWN_DECAL => match blockloom_core::decals::DecalPreset::parse(a) {
            Some(preset) => Effect::SpawnDecal(blockloom_core::decals::Spawn {
                preset,
                at: vector,
                normal: [at(3) as f32, at(4) as f32, at(5) as f32],
                size: at(6) as f32,
                lifetime: at(7) as f32,
                fade: at(8) as f32,
            }),
            None => Effect::Error {
                actor,
                message: format!("script: {a:?} is not a decal preset"),
            },
        },
        abi::ACT_FADE_DECALS => Effect::FadeDecals {
            at: vector,
            radius: at(3) as f32,
            seconds: at(4) as f32,
        },
        abi::ACT_LIST_CLEAR => {
            let name = a.trim();
            if !name.is_empty() {
                SCRIPT_LISTS.with(|stored| {
                    if let Some(stored) = stored.borrow().as_ref() {
                        stored.with_list_mut(&actor, name, Vec::clear);
                    }
                });
            }
            return;
        }
        // Cross-actor writes: the same effects with an explicit target. `a`
        // always names who to act on; the rest matches the self-only verb.
        // Reads still go through the `*_of` helpers, so a read straight
        // after one of these sees the old snapshot, like a self-write does.
        abi::ACT_GO_TO_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            Effect::GoTo {
                actor: target,
                position: vector,
            }
        }
        abi::ACT_CHANGE_POSITION_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            Effect::ChangePosition {
                actor: target,
                axis: axis_of(n0),
                by: n1 as f32,
            }
        }
        abi::ACT_MOVE_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            Effect::Move {
                actor: target,
                steps: n0 as f32,
            }
        }
        abi::ACT_TURN_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            Effect::Turn {
                actor: target,
                axis: axis_of(n0),
                degrees: n1 as f32,
            }
        }
        abi::ACT_SET_ROTATION_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            Effect::SetRotation {
                actor: target,
                axis: axis_of(n0),
                degrees: n1 as f32,
            }
        }
        abi::ACT_SET_SCALE_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            Effect::SetScale {
                actor: target,
                factor: n0 as f32,
            }
        }
        abi::ACT_POINT_TOWARDS_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            Effect::PointTowards {
                actor: target,
                target: b.to_string(),
            }
        }
        abi::ACT_SET_VISIBLE_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            Effect::SetVisible {
                actor: target,
                visible: n0 != 0.0,
            }
        }
        abi::ACT_SET_COLOR_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            Effect::SetColor {
                actor: target,
                color: b.to_string(),
            }
        }
        abi::ACT_SAY_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            Effect::Say {
                actor: target,
                text: b.to_string(),
            }
        }
        abi::ACT_APPLY_IMPULSE_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            Effect::ApplyImpulse {
                actor: target,
                impulse: vector,
            }
        }
        abi::ACT_SET_VELOCITY_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            Effect::SetVelocity {
                actor: target,
                velocity: vector,
            }
        }
        abi::ACT_ADD_FORCE_OTHER => {
            let Some(target) = target_or_error(ctx, a) else {
                return;
            };
            match blockloom_core::physics::ForceMode::parse(b) {
                Some(mode) => Effect::AddForce {
                    actor: target,
                    mode,
                    torque: c == "torque",
                    vector,
                },
                None => Effect::Error {
                    actor: target,
                    message: format!("there's no force mode called \"{b}\""),
                },
            }
        }
        // A verb this runtime doesn't know is a script built against a newer
        // ABI, which the load-time check should already have caught.
        _ => return,
    };
    ctx.asked.effects.push(effect);
}

/// One named reading of a water sample, as `READ_WATER` spells them.
fn water_reading(sample: &blockloom_core::water::WaterSample, what: &str) -> Option<f32> {
    let key: String = what
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_')
        .flat_map(char::to_lowercase)
        .collect();
    Some(match key.as_str() {
        "height" | "level" => sample.height,
        "normalx" => sample.normal[0],
        "normaly" => sample.normal[1],
        "normalz" => sample.normal[2],
        "velocityx" => sample.velocity[0],
        "velocityy" => sample.velocity[1],
        "velocityz" => sample.velocity[2],
        "foam" => (1.0 - sample.jacobian).clamp(0.0, 1.0),
        _ => return None,
    })
}

/// Forgets one owner's script storage, so a system that starts again in a
/// new scene starts empty.
pub fn forget_script_data(actor: &str) {
    SCRIPT_DATA.with(|data| data.borrow_mut().clear_actor(actor));
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::sense::{ActorSense, Sensors};
    use std::collections::{HashMap, HashSet};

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
    fn host_scripts_see_players_with_the_same_numbers_as_blocks() {
        use blockloom_core::vm::Event;
        for (event, kind) in [
            (Event::PlayerJoined(3), abi::EVENT_PLAYER_JOINED),
            (Event::PlayerLeft(3), abi::EVENT_PLAYER_LEFT),
        ] {
            let (target, heard) = ScriptEvent::of(&event, str::to_owned).unwrap();
            assert!(target.is_none());
            assert_eq!((heard.kind, heard.subject.as_str()), (kind, "3"));
        }
        let read = |id, n| number_for("any", id, "Space", "", n).unwrap();
        sense::publish(Sensors {
            guest_players: vec![3],
            lan_hosting: true,
            dedicated: true,
            ..Default::default()
        });
        assert_eq!(read(abi::READ_PLAYER_COUNT, 0.0), 1.0);
        assert_eq!(read(abi::READ_PLAYER_CONNECTED, 1.0), 0.0);
        assert_eq!(read(abi::READ_PLAYER_CONNECTED, 3.0), 1.0);
        assert_eq!(read(abi::READ_DEDICATED_SERVER, 0.0), 1.0);
        assert_eq!(read(abi::READ_PLAYER_KEY_DOWN, 3.0), 0.0);
        let mut local = Sensors::default();
        local.keys.insert("space".to_string());
        sense::publish(local);
        assert_eq!(read(abi::READ_PLAYER_KEY_DOWN, 1.0), 1.0);
        assert_eq!(read(abi::READ_PLAYER_COUNT, 0.0), 1.0);
        assert_eq!(read(abi::READ_PLAYER_CONNECTED, 1.0), 1.0);
        assert_eq!(read(abi::READ_DEDICATED_SERVER, 0.0), 0.0);
    }

    #[test]
    fn only_the_actor_an_event_names_hears_it() {
        use blockloom_core::vm::Event;
        let names = |_: &str| String::new();
        let (to, _) = ScriptEvent::of(&Event::Key("space".to_string()), names).unwrap();
        assert_eq!(to, None);
        let click = Event::Click {
            actor: "a1".to_string(),
        };
        let (to, heard) = ScriptEvent::of(&click, names).unwrap();
        assert_eq!(to.as_deref(), Some("a1"));
        assert_eq!(heard.kind, abi::EVENT_CLICKED);
        // `start` already covers these.
        assert!(ScriptEvent::of(&Event::Started, names).is_none());
    }

    #[test]
    fn timers_cooldowns_and_intervals_accumulate_dt() {
        use blockloom_core::script::timing::{Cooldown, Every, Timer};
        let mut once = Timer::after(0.5);
        assert!(!once.done());
        assert!(!once.tick(0.2));
        assert!(!once.tick(0.2));
        assert!(once.tick(0.2));
        assert!(once.done());
        assert!(!once.tick(0.2));
        once.reset(0.1);
        assert!(!once.done());
        assert!(once.tick(0.1));

        let mut beat = Every::new(0.5);
        assert_eq!(beat.tick(0.2), 0);
        assert_eq!(beat.tick(0.4), 1);
        assert_eq!(beat.tick(1.1), 2);

        let mut gate = Cooldown::new(1.0);
        assert!(gate.ready());
        gate.trigger();
        assert!(!gate.ready());
        gate.trigger();
        gate.tick(0.5);
        assert!(!gate.ready());
        gate.tick(0.5);
        assert!(gate.ready());
    }

    #[test]
    fn pose_buffer_reports_capacity_and_leaves_failed_reads_untouched() {
        publish_one("a1");
        let mut asked = Asked::default();
        let mut ctx = Ctx {
            actor: "a1",
            asked: &mut asked,
        };
        let pointer = (&raw mut ctx).cast::<c_void>();
        let mut out = [0xa5; abi::POSE_BYTES];
        let mut length = 99;
        assert_eq!(
            read_text(
                pointer,
                abi::BYTES_POSE,
                Str::EMPTY,
                Str::EMPTY,
                out.as_mut_ptr(),
                out.len() - 1,
                &mut length
            ),
            abi::TOO_LONG
        );
        assert_eq!(length, abi::POSE_BYTES);
        assert_eq!(out, [0xa5; abi::POSE_BYTES]);
        assert_eq!(
            read_text(
                pointer,
                abi::BYTES_POSE,
                Str::borrow("absent"),
                Str::EMPTY,
                out.as_mut_ptr(),
                out.len(),
                &mut length
            ),
            abi::MISSING
        );
        assert_eq!(out, [0xa5; abi::POSE_BYTES]);
        assert_eq!(
            read_text(
                pointer,
                abi::BYTES_POSE,
                Str::EMPTY,
                Str::EMPTY,
                out.as_mut_ptr(),
                out.len(),
                &mut length
            ),
            abi::OK
        );
        let values: Vec<f32> = out
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_le_bytes(*chunk))
            .collect();
        assert_eq!(values, [3.0, 7.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn motion_reads_answer_self_and_others_from_the_snapshot() {
        let mut sensors = Sensors::default();
        sensors.actors.insert(
            "a1".to_string(),
            ActorSense {
                name: "Player".to_string(),
                velocity: [30.0, -9.0, 0.0],
                angular_velocity: [0.0, 0.0, 1.5],
                mass: 2.5,
                grounded: true,
                ..Default::default()
            },
        );
        sensors.actors.insert(
            "b2".to_string(),
            ActorSense {
                name: "Crate".to_string(),
                ..Default::default()
            },
        );
        sense::publish(sensors);

        // Empty names the running actor; a missing actor is MISSING, which
        // the prelude turns into zero or false.
        assert_eq!(
            number_for("a1", abi::READ_VELOCITY, "", "", 0.0),
            Some(30.0)
        );
        assert_eq!(
            number_for("a1", abi::READ_VELOCITY, "Player", "", 1.0),
            Some(-9.0)
        );
        assert_eq!(
            number_for("a1", abi::READ_VELOCITY, "Crate", "", 0.0),
            Some(0.0)
        );
        assert_eq!(
            number_for("a1", abi::READ_VELOCITY, "Nobody", "", 0.0),
            None
        );
        assert_eq!(
            number_for("a1", abi::READ_ANGULAR_VELOCITY, "", "", 2.0),
            Some(1.5)
        );
        assert_eq!(
            number_for("a1", abi::READ_ANGULAR_VELOCITY, "Crate", "", 2.0),
            Some(0.0)
        );
        assert_eq!(number_for("a1", abi::READ_MASS, "", "", 0.0), Some(2.5));
        assert_eq!(
            number_for("a1", abi::READ_MASS, "Crate", "", 0.0),
            Some(0.0)
        );
        assert_eq!(number_for("a1", abi::READ_MASS, "Nobody", "", 0.0), None);
        assert_eq!(number_for("a1", abi::READ_GROUNDED, "", "", 0.0), Some(1.0));
        assert_eq!(
            number_for("a1", abi::READ_GROUNDED, "Crate", "", 0.0),
            Some(0.0)
        );
        assert_eq!(
            number_for("a1", abi::READ_GROUNDED, "Nobody", "", 0.0),
            None
        );
    }

    #[test]
    fn script_data_is_per_actor_immediate_and_cleared_on_run_start() {
        clear_script_data();
        let mut asked = Asked::default();
        let mut ctx = Ctx {
            actor: "a1",
            asked: &mut asked,
        };

        // Unset keys miss, including the presence probe.
        assert_eq!(number_for("a1", abi::READ_DATA, "t", "", 0.0), None);
        assert_eq!(number_for("a1", abi::READ_DATA, "t", "", 1.0), None);
        assert_eq!(text_for("a1", abi::TEXT_DATA, "mode", ""), None);
        assert_eq!(number_for("a1", abi::READ_DATA, "", "", 0.0), None);

        // A write lands at once: the straight-back read sees it.
        act_for(&mut ctx, abi::ACT_SET_DATA, "t", "", "", &[1.5]);
        assert_eq!(number_for("a1", abi::READ_DATA, "t", "", 0.0), Some(1.5));
        assert_eq!(number_for("a1", abi::READ_DATA, "t", "", 1.0), Some(1.0));
        assert_eq!(number_for("a1", abi::READ_DATA, "t", "", -1.0), Some(1.0));

        // Text and numbers keep to their kind, but presence sees both.
        act_for(&mut ctx, abi::ACT_SET_DATA_TEXT, "mode", "", "hot", &[]);
        assert_eq!(
            text_for("a1", abi::TEXT_DATA, "mode", ""),
            Some("hot".to_string())
        );
        assert_eq!(number_for("a1", abi::READ_DATA, "mode", "", 0.0), None);
        assert_eq!(number_for("a1", abi::READ_DATA, "mode", "", 1.0), Some(1.0));

        // Another actor - a clone, say - keeps its own copy.
        assert_eq!(number_for("~1", abi::READ_DATA, "t", "", 0.0), None);
        assert_eq!(text_for("~1", abi::TEXT_DATA, "mode", ""), None);

        // Clearing one key leaves the others; clearing the actor, then the
        // run, leaves nothing.
        act_for(&mut ctx, abi::ACT_CLEAR_DATA, "t", "", "", &[]);
        assert_eq!(number_for("a1", abi::READ_DATA, "t", "", 1.0), None);
        assert_eq!(
            text_for("a1", abi::TEXT_DATA, "mode", ""),
            Some("hot".to_string())
        );
        act_for(&mut ctx, abi::ACT_CLEAR_DATA, "", "", "", &[]);
        assert_eq!(text_for("a1", abi::TEXT_DATA, "mode", ""), None);

        act_for(&mut ctx, abi::ACT_SET_DATA, "t", "", "", &[2.0]);
        clear_script_data();
        assert_eq!(number_for("a1", abi::READ_DATA, "t", "", 0.0), None);

        // An empty key stores nothing, so it never reads back.
        act_for(&mut ctx, abi::ACT_SET_DATA, "", "", "", &[3.0]);
        assert_eq!(number_for("a1", abi::READ_DATA, "", "", 0.0), None);
        clear_script_data();
    }

    #[test]
    fn cross_actor_writes_target_ids_and_miss_as_errors() {
        use blockloom_core::scene::Axis;
        let mut sensors = Sensors::default();
        sensors.actors.insert(
            "a1".to_string(),
            ActorSense {
                name: "Me".to_string(),
                position: [0.0, 0.0, 0.0],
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

        // By name, by id, and the self spellings all resolve.
        assert_eq!(script_target_id("a1", "Friend"), Some("b1".to_string()));
        assert_eq!(script_target_id("a1", "friend"), Some("b1".to_string()));
        assert_eq!(script_target_id("a1", "b1"), Some("b1".to_string()));
        assert_eq!(script_target_id("a1", ""), Some("a1".to_string()));
        assert_eq!(script_target_id("a1", "me"), Some("a1".to_string()));
        assert_eq!(script_target_id("a1", "MYSELF"), Some("a1".to_string()));
        assert_eq!(script_target_id("a1", "Nobody"), None);

        let mut asked = Asked::default();
        let mut ctx = Ctx {
            actor: "a1",
            asked: &mut asked,
        };
        act_for(
            &mut ctx,
            abi::ACT_GO_TO_OTHER,
            "Friend",
            "",
            "",
            &[1.0, 2.0, 3.0],
        );
        act_for(&mut ctx, abi::ACT_SET_COLOR_OTHER, "b1", "red", "", &[]);
        act_for(&mut ctx, abi::ACT_SAY_OTHER, "", "hi", "", &[]);
        act_for(
            &mut ctx,
            abi::ACT_ADD_FORCE_OTHER,
            "Friend",
            "Impulse",
            "",
            &[1.0, 0.0, 0.0],
        );
        act_for(
            &mut ctx,
            abi::ACT_GO_TO_OTHER,
            "Nobody",
            "",
            "",
            &[0.0, 0.0, 0.0],
        );
        assert_eq!(
            asked.effects,
            vec![
                Effect::GoTo {
                    actor: "b1".to_string(),
                    position: [1.0, 2.0, 3.0],
                },
                Effect::SetColor {
                    actor: "b1".to_string(),
                    color: "red".to_string(),
                },
                Effect::Say {
                    actor: "a1".to_string(),
                    text: "hi".to_string(),
                },
                Effect::AddForce {
                    actor: "b1".to_string(),
                    mode: blockloom_core::physics::ForceMode::Impulse,
                    torque: false,
                    vector: [1.0, 0.0, 0.0],
                },
                Effect::Error {
                    actor: "a1".to_string(),
                    message: "there's no actor named \"Nobody\"".to_string(),
                },
            ]
        );
        // Reads still see the snapshot, not the queued writes.
        assert_eq!(
            number_for("a1", abi::READ_POSITION_OF, "Friend", "", 0.0),
            Some(3.0)
        );
        let _ = Axis::X;
    }

    #[test]
    fn data_physics_and_effect_verbs_match_the_blocks() {
        use blockloom_core::value::Evaluated;
        let variables = Variables::default();
        let lists = Lists::default();
        let dicts = Dicts::default();
        let mut project =
            blockloom_core::project::Project::starter("data", blockloom_core::scene::Mode::TwoD);
        project.create_global_list("bag").unwrap();
        project.global_lists[0].items = vec![
            blockloom_core::blocks::ListItem::Number(1.0),
            blockloom_core::blocks::ListItem::Text("two".to_string()),
            blockloom_core::blocks::ListItem::Number(1.0),
        ];
        lists.load(&project);
        project.create_global_dict("stats").unwrap();
        dicts.load(&project);
        publish_one("a1");
        with_script_stores(&variables, &lists, &dicts, || {
            let mut asked = Asked::default();
            let mut ctx = Ctx {
                actor: "a1",
                asked: &mut asked,
            };
            let read = |what, a: &str, b: &str, arg| number_for("a1", what, a, b, arg);
            assert_eq!(read(abi::READ_LIST_CONTAINS, "bag", "two", 0.0), Some(1.0));
            assert_eq!(read(abi::READ_LIST_CONTAINS, "bag", "", 1.0), Some(1.0));
            assert_eq!(read(abi::READ_LIST_CONTAINS, "bag", "nope", 0.0), Some(0.0));
            assert_eq!(read(abi::READ_LIST_AMOUNT, "bag", "", 1.0), Some(2.0));
            assert_eq!(read(abi::READ_LIST_INDEX_OF, "bag", "two", 0.0), Some(2.0));
            assert_eq!(read(abi::READ_LIST_HAS_INDEX, "bag", "", 3.0), Some(1.0));
            assert_eq!(read(abi::READ_LIST_HAS_INDEX, "bag", "", 4.0), Some(0.0));
            act_for(&mut ctx, abi::ACT_LIST_REVERSE, "bag", "", "", &[]);
            assert_eq!(
                text_for("a1", abi::TEXT_LIST_JSON, "bag", ""),
                Some("[1.0,\"two\",1.0]".to_string())
            );
            act_for(&mut ctx, abi::ACT_LIST_DELETE, "bag", "", "", &[3.0]);
            act_for(&mut ctx, abi::ACT_LIST_SHIFT, "bag", "", "", &[1.0]);
            assert_eq!(
                text_for("a1", abi::TEXT_LIST_ITEM, "bag", "1"),
                Some("two".to_string())
            );
            act_for(&mut ctx, abi::ACT_JSON_TO_LIST, "bag", "", "[5,6]", &[]);
            assert_eq!(read(abi::READ_LIST_LENGTH, "bag", "", 0.0), Some(2.0));
            act_for(&mut ctx, abi::ACT_LIST_ADD_TEXT, "bag", "", "", &[]);
            assert_eq!(
                read(abi::READ_LIST_INDEX_OF, "bag", "", f64::NAN),
                Some(3.0)
            );
            assert_eq!(read(abi::READ_LIST_AMOUNT, "bag", "", 0.0), Some(0.0));
            act_for(&mut ctx, abi::ACT_JSON_TO_LIST, "bag", "", "{", &[]);
            assert!(matches!(ctx.asked.effects[0], Effect::Error { .. }));

            act_for(&mut ctx, abi::ACT_DICT_SET, "stats", "hp", "", &[7.0]);
            act_for(
                &mut ctx,
                abi::ACT_DICT_SET_TEXT,
                "stats",
                "name",
                "Ada",
                &[],
            );
            assert_eq!(read(abi::READ_DICT_SIZE, "stats", "", 0.0), Some(2.0));
            assert_eq!(read(abi::READ_DICT_HAS_KEY, "stats", "hp", 0.0), Some(1.0));
            assert_eq!(read(abi::READ_DICT_VALUE, "stats", "hp", 0.0), Some(7.0));
            assert_eq!(
                text_for("a1", abi::TEXT_DICT_VALUE, "stats", "name"),
                Some("Ada".to_string())
            );
            assert_eq!(
                text_for("a1", abi::TEXT_DICT_KEYS, "stats", ""),
                Some("[\"hp\",\"name\"]".to_string())
            );
            act_for(&mut ctx, abi::ACT_DICT_DELETE_KEY, "stats", "hp", "", &[]);
            assert_eq!(read(abi::READ_DICT_SIZE, "stats", "", 0.0), Some(1.0));
            act_for(
                &mut ctx,
                abi::ACT_JSON_TO_DICT,
                "stats",
                "",
                "{\"a\":1}",
                &[],
            );
            assert_eq!(read(abi::READ_DICT_VALUE, "stats", "a", 0.0), Some(1.0));
            act_for(&mut ctx, abi::ACT_DICT_CLEAR, "stats", "", "", &[]);
            assert_eq!(read(abi::READ_DICT_SIZE, "stats", "", 0.0), Some(0.0));
            let _ = Evaluated::Number(0.0);
        });

        let mut asked = Asked::default();
        let mut ctx = Ctx {
            actor: "a1",
            asked: &mut asked,
        };
        act_for(&mut ctx, abi::ACT_SET_BODY, "Dynamic", "", "", &[]);
        act_for(
            &mut ctx,
            abi::ACT_SET_GRAVITY,
            "",
            "",
            "",
            &[0.0, -9.0, 0.0],
        );
        act_for(&mut ctx, abi::ACT_SET_DENSITY, "", "", "", &[2.0]);
        act_for(&mut ctx, abi::ACT_SET_MASS, "", "", "", &[3.0]);
        act_for(&mut ctx, abi::ACT_SET_TRAIL_ENABLED, "", "", "", &[1.0]);
        act_for(
            &mut ctx,
            abi::ACT_GLIDE,
            "",
            "EaseIn",
            "",
            &[1.5, 1.0, 2.0, 3.0],
        );
        act_for(
            &mut ctx,
            abi::ACT_SPLASH,
            "",
            "",
            "",
            &[1.0, 2.0, 3.0, 4.0, 5.0],
        );
        act_for(
            &mut ctx,
            abi::ACT_FADE_DECALS,
            "",
            "",
            "",
            &[0.0, 0.0, 0.0, 2.0, 1.0],
        );
        act_for(
            &mut ctx,
            abi::ACT_SPAWN_DECAL,
            "no such preset",
            "",
            "",
            &[],
        );
        let effects = &asked.effects;
        assert_eq!(
            effects[0],
            Effect::SetBody {
                actor: "a1".to_string(),
                body: blockloom_core::scene::BodyKind::Dynamic,
            }
        );
        assert_eq!(
            effects[1],
            Effect::SetGravity {
                gravity: [0.0, -9.0, 0.0]
            }
        );
        assert_eq!(
            effects[2],
            Effect::SetDensity {
                actor: "a1".to_string(),
                density: 2.0
            }
        );
        assert_eq!(
            effects[3],
            Effect::SetMass {
                actor: "a1".to_string(),
                mass: 3.0
            }
        );
        assert_eq!(
            effects[4],
            Effect::SetTrailEnabled {
                actor: "a1".to_string(),
                enabled: true
            }
        );
        assert_eq!(
            effects[5],
            Effect::Glide {
                actor: "a1".to_string(),
                seconds: 1.5,
                target: [1.0, 2.0, 3.0],
                easing: blockloom_core::animation::TweenEasing::EaseIn,
            }
        );
        assert_eq!(
            effects[6],
            Effect::Splash {
                at: [1.0, 2.0, 3.0],
                radius: 4.0,
                strength: 5.0
            }
        );
        assert_eq!(
            effects[7],
            Effect::FadeDecals {
                at: [0.0, 0.0, 0.0],
                radius: 2.0,
                seconds: 1.0
            }
        );
        assert!(matches!(effects[8], Effect::Error { .. }));

        // Soundscape verbs reach the same effects the blocks do.
        let mut asked = Asked::default();
        let mut ctx = Ctx {
            actor: "a1",
            asked: &mut asked,
        };
        act_for(&mut ctx, abi::ACT_SET_REVERB, "Cave", "", "", &[]);
        act_for(
            &mut ctx,
            abi::ACT_MUFFLE_UNDERWATER,
            "Music",
            "",
            "",
            &[1.0],
        );
        assert_eq!(
            asked.effects,
            vec![
                Effect::SetReverb {
                    preset: "Cave".to_string()
                },
                Effect::SetUnderwaterMuffle {
                    bus: SoundBus::Music,
                    enabled: true
                },
            ]
        );

        // A screen opens and closes the way `open screen` and `close screen`
        // do, by the name the script gave.
        let mut asked = Asked::default();
        let mut ctx = Ctx {
            actor: "a1",
            asked: &mut asked,
        };
        act_for(&mut ctx, abi::ACT_UI_SCREEN, " pause ", "", "", &[1.0]);
        act_for(
            &mut ctx,
            abi::ACT_UI_SCREEN,
            "ui/hud.screen",
            "",
            "",
            &[0.0],
        );
        assert_eq!(
            asked.effects,
            vec![
                Effect::SetScreenOpen {
                    screen: "pause".to_string(),
                    open: true
                },
                Effect::SetScreenOpen {
                    screen: "ui/hud.screen".to_string(),
                    open: false
                },
            ]
        );

        // The other-actor forms resolve their target like every `_OTHER` verb.
        let mut asked = Asked::default();
        let mut ctx = Ctx {
            actor: "a1",
            asked: &mut asked,
        };
        act_for(&mut ctx, abi::ACT_SET_BODY_OTHER, "me", "Static", "", &[]);
        act_for(&mut ctx, abi::ACT_SET_DENSITY_OTHER, "me", "", "", &[4.0]);
        act_for(&mut ctx, abi::ACT_SET_MASS_OTHER, "me", "", "", &[5.0]);
        act_for(&mut ctx, abi::ACT_SET_MASS_OTHER, "nobody", "", "", &[5.0]);
        let effects = &asked.effects;
        assert_eq!(
            effects[0],
            Effect::SetBody {
                actor: "a1".to_string(),
                body: blockloom_core::scene::BodyKind::Static,
            }
        );
        assert_eq!(
            effects[1],
            Effect::SetDensity {
                actor: "a1".to_string(),
                density: 4.0
            }
        );
        assert_eq!(
            effects[2],
            Effect::SetMass {
                actor: "a1".to_string(),
                mass: 5.0
            }
        );
        assert!(matches!(effects[3], Effect::Error { .. }));
    }

    #[test]
    fn grab_events_reach_the_held_actors_script() {
        use blockloom_core::grab::{GrabPhase, Hand};
        let heard = ScriptEvent::of(
            &blockloom_core::vm::Event::Grab {
                actor: "a1".to_string(),
                hand: Hand::Left,
                phase: GrabPhase::Released,
            },
            |id| id.to_string(),
        )
        .expect("a grab event is heard");
        assert_eq!(heard.0, Some("a1".to_string()));
        assert_eq!(heard.1.kind, abi::EVENT_GRAB);
        assert_eq!(heard.1.subject, "let go");
        assert_eq!(heard.1.detail, "left hand");
    }

    #[test]
    fn motor_events_reach_the_owner_script() {
        use blockloom_core::physics::motor::MotorEvent;
        let heard = ScriptEvent::of(
            &blockloom_core::vm::Event::Motor {
                actor: "a1".to_string(),
                event: MotorEvent::LeftGround,
            },
            |id| id.to_string(),
        )
        .expect("a motor event is heard");
        assert_eq!(heard.0, Some("a1".to_string()));
        assert_eq!(heard.1.kind, abi::EVENT_MOTOR);
        assert_eq!(heard.1.subject, "leave ground");
    }

    #[test]
    fn look_2d_verbs_match_the_blocks_effects_and_readers() {
        let mut sensors = Sensors {
            camera2d: blockloom_core::sense::Camera2dSense {
                zoom: 48.0,
                rotation: 2.5,
                at_bounds: true,
                shaking: false,
                cover: 0.25,
            },
            ..Sensors::default()
        };
        sensors.light2d.night = true;
        sensors.camera.position = [1.0, 2.0, 3.0];
        sensors.camera.forward = [0.0, 0.0, -1.0];
        sense::publish(sensors);
        assert_eq!(
            number_for("a1", abi::READ_CAMERA_POSITION, "y", "", 0.0),
            Some(2.0)
        );
        assert_eq!(
            number_for("a1", abi::READ_CAMERA_DIRECTION, "Z", "", 0.0),
            Some(-1.0)
        );
        assert_eq!(
            number_for("a1", abi::READ_CAMERA_POSITION, "w", "", 0.0),
            None
        );
        assert_eq!(
            number_for("a1", abi::READ_CAMERA_2D, "zoom", "", 0.0),
            Some(48.0)
        );
        assert_eq!(
            number_for("a1", abi::READ_CAMERA_2D, "Rotation", "", 0.0),
            Some(2.5)
        );
        assert_eq!(
            number_for("a1", abi::READ_CAMERA_2D, "at bounds", "", 0.0),
            Some(1.0)
        );
        assert_eq!(
            number_for("a1", abi::READ_CAMERA_2D, "at_bounds", "", 0.0),
            Some(1.0)
        );
        assert_eq!(
            number_for("a1", abi::READ_CAMERA_2D, "shaking", "", 0.0),
            Some(0.0)
        );
        assert_eq!(
            number_for("a1", abi::READ_CAMERA_2D, "cover", "", 0.0),
            Some(0.25)
        );
        assert_eq!(number_for("a1", abi::READ_CAMERA_2D, "nope", "", 0.0), None);
        assert_eq!(number_for("a1", abi::READ_IS_NIGHT, "", "", 0.0), Some(1.0));
        // No 2D lighting reads 1 everywhere, as `light level at` does.
        assert_eq!(
            number_for("a1", abi::READ_LIGHT_LEVEL, "3 4", "", 0.0),
            Some(1.0)
        );
        assert_eq!(number_for("a1", abi::READ_LIGHT_LEVEL, "3", "", 0.0), None);

        let mut asked = Asked::default();
        let mut ctx = Ctx {
            actor: "a1",
            asked: &mut asked,
        };
        act_for(&mut ctx, abi::ACT_SET_LOOK_2D, "Zoom Height", "12", "", &[]);
        act_for(
            &mut ctx,
            abi::ACT_SET_LOOK_2D,
            "cover_kind",
            "circle",
            "",
            &[],
        );
        act_for(&mut ctx, abi::ACT_SET_LOOK_2D, "bogus", "1", "", &[]);
        use blockloom_core::blocks::Look2dDial;
        assert_eq!(
            asked.effects[..2],
            [
                Effect::SetLook2d {
                    dial: Look2dDial::ZoomHeight,
                    value: "12".to_string(),
                },
                Effect::SetLook2d {
                    dial: Look2dDial::CoverKind,
                    value: "circle".to_string(),
                },
            ]
        );
        assert!(matches!(asked.effects[2], Effect::Error { .. }));
    }

    #[test]
    fn script_variables_share_the_vm_store_and_lists_follow_block_rules() {
        use blockloom_core::value::Evaluated;
        let variables = Variables::default();
        let lists = Lists::default();
        // One shared list, as the editor declares it: a global the run loads.
        let mut project =
            blockloom_core::project::Project::starter("vars", blockloom_core::scene::Mode::TwoD);
        project.create_global_list("bag").unwrap();
        project.global_lists[0].items = vec![
            blockloom_core::blocks::ListItem::Number(1.0),
            blockloom_core::blocks::ListItem::Text("two".to_string()),
        ];
        lists.load(&project);
        variables.write("a1", "score", Evaluated::Number(1.0));

        with_script_stores(&variables, &lists, &Dicts::default(), || {
            let mut asked = Asked::default();
            let mut ctx = Ctx {
                actor: "a1",
                asked: &mut asked,
            };
            // Reads see the VM's store: a canvas counter and a script
            // counter are the same counter.
            assert_eq!(
                number_for("a1", abi::READ_VARIABLE, "score", "", 0.0),
                Some(1.0)
            );
            assert_eq!(
                text_for("a1", abi::TEXT_VARIABLE, "score", ""),
                Some("1".to_string())
            );
            // Unknown names read as blocks do: 0 and "0", empty lists.
            assert_eq!(
                number_for("a1", abi::READ_VARIABLE, "missing", "", 0.0),
                Some(0.0)
            );
            assert_eq!(
                text_for("a1", abi::TEXT_VARIABLE, "missing", ""),
                Some("0".to_string())
            );
            assert_eq!(
                number_for("a1", abi::READ_LIST_LENGTH, "bag", "", 0.0),
                Some(2.0)
            );
            assert_eq!(
                number_for("a1", abi::READ_LIST_LENGTH, "missing", "", 0.0),
                Some(0.0)
            );
            assert_eq!(
                number_for("a1", abi::READ_LIST_ITEM, "bag", "", 1.0),
                Some(1.0)
            );
            assert_eq!(number_for("a1", abi::READ_LIST_ITEM, "bag", "", 2.0), None);
            assert_eq!(
                text_for("a1", abi::TEXT_LIST_ITEM, "bag", "2"),
                Some("two".to_string())
            );
            assert_eq!(text_for("a1", abi::TEXT_LIST_ITEM, "bag", "9"), None);

            // Writes land at once, through the same stores.
            act_for(&mut ctx, abi::ACT_SET_VARIABLE, "score", "", "", &[5.0]);
            assert_eq!(
                number_for("a1", abi::READ_VARIABLE, "score", "", 0.0),
                Some(5.0)
            );
            act_for(&mut ctx, abi::ACT_SET_VARIABLE_TEXT, "mode", "", "hot", &[]);
            assert_eq!(
                text_for("a1", abi::TEXT_VARIABLE, "mode", ""),
                Some("hot".to_string())
            );
            // An empty name writes nothing.
            act_for(&mut ctx, abi::ACT_SET_VARIABLE, "", "", "", &[3.0]);
            assert_eq!(number_for("a1", abi::READ_VARIABLE, "", "", 0.0), Some(0.0));

            act_for(&mut ctx, abi::ACT_LIST_ADD, "bag", "", "", &[3.0]);
            assert_eq!(
                number_for("a1", abi::READ_LIST_LENGTH, "bag", "", 0.0),
                Some(3.0)
            );
            act_for(&mut ctx, abi::ACT_LIST_ADD_TEXT, "bag", "", "four", &[]);
            assert_eq!(
                text_for("a1", abi::TEXT_LIST_ITEM, "bag", "4"),
                Some("four".to_string())
            );
            act_for(&mut ctx, abi::ACT_LIST_INSERT, "bag", "", "", &[2.0, 9.0]);
            assert_eq!(
                number_for("a1", abi::READ_LIST_ITEM, "bag", "", 2.0),
                Some(9.0)
            );
            act_for(&mut ctx, abi::ACT_LIST_REPLACE, "bag", "", "", &[2.0, 8.0]);
            assert_eq!(
                number_for("a1", abi::READ_LIST_ITEM, "bag", "", 2.0),
                Some(8.0)
            );
            act_for(
                &mut ctx,
                abi::ACT_LIST_REPLACE_TEXT,
                "bag",
                "",
                "eight",
                &[2.0],
            );
            assert_eq!(
                text_for("a1", abi::TEXT_LIST_ITEM, "bag", "2"),
                Some("eight".to_string())
            );
            act_for(&mut ctx, abi::ACT_LIST_DELETE, "bag", "", "", &[2.0]);
            assert_eq!(
                number_for("a1", abi::READ_LIST_LENGTH, "bag", "", 0.0),
                Some(4.0)
            );
            // Out of range changes nothing; unknown names are a no-op.
            act_for(&mut ctx, abi::ACT_LIST_DELETE, "bag", "", "", &[99.0]);
            act_for(&mut ctx, abi::ACT_LIST_ADD, "missing", "", "", &[1.0]);
            assert_eq!(
                number_for("a1", abi::READ_LIST_LENGTH, "bag", "", 0.0),
                Some(4.0)
            );
            assert_eq!(
                number_for("a1", abi::READ_LIST_LENGTH, "missing", "", 0.0),
                Some(0.0)
            );
            act_for(&mut ctx, abi::ACT_LIST_CLEAR, "bag", "", "", &[]);
            assert_eq!(
                number_for("a1", abi::READ_LIST_LENGTH, "bag", "", 0.0),
                Some(0.0)
            );
            // No effects: these are immediate store writes, not world writes.
            assert!(asked.effects.is_empty());
        });

        // The VM sees what the script wrote, since it is the same store.
        assert_eq!(variables.read("a1", "score"), Evaluated::Number(5.0));
        assert_eq!(
            variables.read("a1", "mode"),
            Evaluated::Text("hot".to_string())
        );
    }

    #[test]
    fn slot_and_language_reads_default_without_a_run() {
        publish_one("a1");
        assert_eq!(
            text_for("a1", abi::TEXT_SAVE_SLOT, "", ""),
            Some("default".to_string())
        );
        assert_eq!(
            text_for("a1", abi::TEXT_SAVE_SLOTS, "", ""),
            Some("[]".to_string())
        );
        assert_eq!(
            text_for("a1", abi::TEXT_LANGUAGE, "", ""),
            Some("en".to_string())
        );
        assert_eq!(
            text_for("a1", abi::TEXT_LOCALE_TEXT, "greeting", ""),
            Some("greeting".to_string())
        );
    }
}

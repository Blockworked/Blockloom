//! The integrated server: a world's simulation half on its own thread, with
//! every player, the host included, as a client of it. A client sends its
//! seat's input; the server answers each fixed tick with that tick's effects
//! and the settled pose of every actor. Nothing here draws.

use crate::doorways3::camera::{CrossingPose, PortalInterval};
use crate::engine::{ActorId, Engine, PendingEffects, PhysicsPose, PrevPose};
use crate::motor::SeatStep;
use crate::simulation::SimStep;
use bevy::prelude::*;
use blockloom_core::project::Project;
use blockloom_core::scene::Mode;
use blockloom_core::sense::Sensors;
use blockloom_core::vm::{Effect, Event};
use blockloom_protocol::EditorMessage;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

#[cfg(all(test, not(any(target_arch = "wasm32", target_os = "android"))))]
mod layout;
pub(crate) mod roster;
pub use roster::Roster;

/// What a client says about its own seat for the next tick: its input as a
/// sensor snapshot (actors are the server's and are ignored) and the edges
/// it saw, such as a key going down.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct ClientInput {
    pub sensors: Sensors,
    pub events: Vec<Event>,
    #[serde(default)]
    pub switches: Vec<(String, String)>,
    pub view: SeatView,
    /// The integrated tick whose settled tangent frame the view angles use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view_tick: Option<u64>,
    /// True on Play <-> Create or blur boundaries so the server resets Seat 0's
    /// motor without synthesizing a jump-cut release.
    #[serde(default)]
    pub reset_seat0_motor: bool,
}

/// Where a player's camera looks, in radians about local up. A motor that moves
/// with the camera, or a first-person camera that turns the body, needs the
/// seat's own view: the server draws nothing and has no camera of its own.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SeatView {
    pub yaw: Option<f32>,
    /// The body the camera turns, and to what. No actor means the seat's own
    /// motor (a LAN guest only sends the angle).
    pub facing: Option<(Option<String>, f32)>,
}

/// Each seat's latest view, on a server.
#[derive(Resource, Default)]
pub struct SeatViews(pub std::collections::HashMap<u8, SeatView>);

impl SeatViews {
    /// Transport the integrated player's cached view between redraws.
    pub(crate) fn transport(&mut self, actor: &str, yaw: impl Fn(f32) -> f32) {
        let Some(view) = self.0.get_mut(&0) else {
            return;
        };
        if let Some((Some(who), _)) = &view.facing
            && who != actor
        {
            return;
        }
        view.yaw = view.yaw.map(&yaw);
        if let Some((_, angle)) = &mut view.facing {
            *angle = yaw(*angle);
        }
    }

    /// The camera yaw and body facing a motor driven by `seat` follows.
    pub fn for_motor(&self, seat: u8, actor: &str) -> (Option<f32>, Option<f32>) {
        let Some(view) = self.0.get(&seat) else {
            return (None, None);
        };
        let facing = view
            .facing
            .as_ref()
            .filter(|(who, _)| who.as_deref().is_none_or(|who| who == actor))
            .map(|(_, yaw)| *yaw);
        (view.yaw, facing)
    }
}

pub enum ToServer {
    Input(Box<ClientInput>, u64),
}

/// One actor as a tick left it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ActorPose {
    pub id: String,
    #[serde(with = "transform_wire")]
    pub transform: Transform,
    pub visible: bool,
}

/// What one fixed tick did, in order.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct ServerTick {
    #[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
    #[serde(skip)]
    pub lobby: Option<std::sync::Arc<crate::lan::Lobby>>,
    #[cfg(test)]
    #[serde(skip)]
    pub authority_times: Option<(Instant, Instant)>,
    #[cfg(test)]
    #[serde(skip)]
    pub sequence: u64,
    pub tick: u64,
    pub effects: Vec<Effect>,
    /// Accepted captions for this process only. LAN snapshots do not carry these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub captions: Vec<blockloom_core::hearing::Caption>,
    pub poses: Vec<ActorPose>,
    #[serde(skip)]
    pub(crate) cloth: crate::cloth::Frames,
    /// Segment anchors travel with their settled poses on the integrated link.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) crossings: Vec<(String, CrossingPose)>,
    /// Present even on ticks without crossings if the mouths move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) portal_interval: Option<PortalInterval>,
    /// `poses` holds only who changed since the last tick, not everyone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
    /// Every actor the server has, by id and the actor it was cloned from,
    /// when this world may have missed how they came and went (a LAN guest
    /// joining late). Its own server never sends one.
    pub roster: Option<Roster>,
    /// A scene swap this tick made, by scene id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    /// A transition this tick started, by its block spelling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<String>,
    /// The input and motor state the drawing world can predict from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<SeatAck>,
    /// Authoritative Encounter Zone trace mirrored when changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encounter_trace: Option<Vec<blockloom_protocol::EncounterTraceEntry>>,
    /// Authoritative Workbench runtime status mirrored to the drawing world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workbench: Option<blockloom_protocol::WorkbenchRuntimeStatus>,
    /// What the characters are up to, for the editor, when that changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub characters: Option<Vec<blockloom_protocol::NpcStatus>>,
    /// The living world, for the editor, when that changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub living: Option<Box<blockloom_core::living::view::Report>>,
    /// The machine the editor watches, when that changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<Box<blockloom_core::machine::sense::Watched>>,
    /// The planets' time, and what was done to them since the last tick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planets: Option<Box<crate::planet::Told>>,
    /// What the VR hands hold, when that changed, so the drawing world draws
    /// it in the hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<crate::grab::HeldNow>,
    /// Where a headset player stands, every tick there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vr: Option<crate::vr_player::VrStand>,
    /// Where every headset player's head and hands are, while there are any
    /// and once after.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<Vec<crate::vr_player::Seen>>,
}

/// The newest of this world's input ticks a host applied, and the motor
/// state its seat's player was left with.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SeatAck {
    pub epoch: u64,
    pub actor: String,
    pub reset_tick: u64,
    /// Guest fixed tick or the latest native frame the server consumed.
    pub input_tick: u64,
    #[serde(default)]
    pub jump_held: bool,
    pub motor: Vec<u8>,
}

/// A transform as ten numbers (translation, rotation, scale) for a worker's
/// messages.
pub(crate) mod transform_wire {
    use bevy::prelude::*;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(t: &Transform, s: S) -> Result<S::Ok, S::Error> {
        let (p, r, k) = (t.translation, t.rotation, t.scale);
        [p.x, p.y, p.z, r.x, r.y, r.z, r.w, k.x, k.y, k.z].serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Transform, D::Error> {
        let n = <[f32; 10]>::deserialize(d)?;
        Ok(Transform {
            translation: Vec3::new(n[0], n[1], n[2]),
            rotation: Quat::from_xyzw(n[3], n[4], n[5], n[6]),
            scale: Vec3::new(n[7], n[8], n[9]),
        })
    }
}

/// Where a client's ticks come from: its own integrated server, or a host's
/// over LAN.
pub trait ServerLink: Send {
    #[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
    fn snapshot(&self) -> Option<&blockloom_net::game::Snapshot> {
        None
    }
    /// Every tick that finished since the last call, oldest first.
    fn ticks(&mut self) -> Vec<ServerTick>;
    /// Apply a complete snapshot after any scene change and before local prediction.
    #[cfg(feature = "plugins")]
    fn sync_plugins(&mut self, _engine: &mut Engine) {}
    fn send(&mut self, input: ClientInput);
    /// This world's input for one of its fixed ticks, for a host that
    /// applies a guest's input tick by tick. Its own server takes `send`.
    /// Answers the tick it sent, for this world to predict with.
    fn sample_tick(&mut self, _sensors: &Sensors, _view: &SeatView) -> Option<u64> {
        None
    }
    /// Input the native client will send at the end of this frame.
    fn local_input(&self, _sensors: &Sensors, _view: &SeatView) -> Option<(u64, SeatStep)> {
        None
    }
    #[cfg(test)]
    fn pose_ticks(&self, _actor: &str) -> Vec<u64> {
        Vec::new()
    }
    /// Where to draw another actor between reliable LAN snapshots.
    fn remote_pose(&self, _actor: &str, _dt: f32) -> Option<Transform> {
        None
    }
    /// Reliable snapshot and remote playback times, in host ticks.
    fn playback(&self) -> Option<(u64, f64)> {
        None
    }
    /// Only carry across samples from the same spawn as the reliable baseline.
    fn support_reset(&self, _actor: &str) -> Option<u64> {
        None
    }
    /// Whether this tick starts a fresh pose track, even for a short move.
    fn remote_reset(&self, _actor: &str) -> bool {
        false
    }
    /// What the editor told this world. A remote host ignores it.
    fn editor(&mut self, message: EditorMessage);
    fn is_running(&self) -> bool;
    /// The seat this world plays: 0 on its own server, a guest's on a host's.
    fn seat(&self) -> u8 {
        0
    }
    #[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
    fn joining(&self) -> bool {
        false
    }
    /// A host on another machine: losing it sends this world back to its
    /// own game rather than closing it.
    fn remote(&self) -> bool {
        false
    }
    /// Why the link stopped, when it failed.
    fn failure(&self) -> Option<String> {
        None
    }
}

/// Effects a client must never apply for a server: saves and plugin calls
/// are the server's to make, on its own machine.
pub fn for_clients(effect: &Effect) -> bool {
    match effect {
        Effect::SaveVariable { .. }
        | Effect::SwitchSaveSlot { .. }
        | Effect::DeleteSaveSlot { .. }
        | Effect::PluginCall { .. } => false,
        // The server opens and closes LAN; its own player joins elsewhere.
        // The living world is the server's too.
        Effect::Verb { verb, .. } => {
            verb != "host_lan" && verb != "close_lan" && !verb.starts_with("living_")
                // Changed ground comes as news, in order.
                && verb != "planet_dig"
                && verb != "planet_raise"
                // So does a star system, and its scenes.
                && !verb.starts_with("system_")
        }
        _ => true,
    }
}

/// Verbs about hosting and joining, which never reach LAN guests.
#[cfg(feature = "multiplayer")]
pub const LAN_VERBS: &[&str] = &["host_lan", "close_lan", "join_lan"];

/// Apply the same boundary before encoding and on the receiving client.
#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
pub fn for_guests(effect: &Effect) -> bool {
    for_clients(effect)
        && !matches!(
            effect,
            Effect::GoTo { .. }
                | Effect::PaintTile { .. }
                | Effect::Error { .. }
                | Effect::BindAction { .. }
                | Effect::ClearActionBindings { .. }
                | Effect::SetLanguage { .. }
        )
        && !matches!(effect, Effect::Verb { verb, .. } if LAN_VERBS.contains(&verb.as_str()))
}

/// A running integrated server. Dropping it stops the thread.
pub struct IntegratedServer {
    to: Sender<ToServer>,
    editor: Sender<EditorMessage>,
    from: Receiver<ServerTick>,
    thread: Option<std::thread::JoinHandle<()>>,
    #[cfg(any(target_os = "android", test))]
    activity: Option<Sender<Activity>>,
    frame: u64,
}

#[cfg(any(target_os = "android", test))]
enum Activity {
    Foreground,
    Suspended(Option<Instant>),
}

impl IntegratedServer {
    /// A server for a `mode` world, waiting for the editor's messages.
    pub fn spawn(mode: Mode, rate: f32) -> Self {
        let (to, inbox) = channel();
        let (outbox, from) = channel();
        let (editor, incoming) = channel();
        #[cfg(any(target_os = "android", test))]
        let (activity, visibility) = channel();
        let thread = std::thread::Builder::new()
            .name("blockloom-server".into())
            .spawn(move || {
                run(
                    mode,
                    rate,
                    incoming,
                    inbox,
                    outbox,
                    #[cfg(any(target_os = "android", test))]
                    visibility,
                )
            })
            .expect("spawn the integrated server");
        Self {
            to,
            editor,
            from,
            thread: Some(thread),
            #[cfg(any(target_os = "android", test))]
            activity: Some(activity),
            frame: 0,
        }
    }

    /// A server already running `project`, past its green flag.
    #[allow(dead_code)]
    pub fn start(project: Project, mode: Mode) -> Self {
        let server = Self::spawn(mode, project.world.fixed_rate);
        server.editor(EditorMessage::Load {
            project: Box::new(project),
            dir: None,
        });
        server.editor(EditorMessage::Start);
        server
    }

    /// Hands the server what the editor told this world.
    pub fn editor(&self, message: EditorMessage) {
        #[cfg(target_os = "android")]
        if let EditorMessage::AndroidForeground { active, copied } = message {
            let _ = self.editor.send(message);
            let change = if active {
                Activity::Foreground
            } else {
                Activity::Suspended(copied.map(|(_, until)| until))
            };
            if let Some(activity) = &self.activity {
                let _ = activity.send(change);
            }
            return;
        }
        let _ = self.editor.send(message);
    }

    /// Every tick that finished since the last call, oldest first.
    pub fn ticks(&self) -> Vec<ServerTick> {
        self.from.try_iter().collect()
    }

    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
}

impl ServerLink for IntegratedServer {
    fn ticks(&mut self) -> Vec<ServerTick> {
        IntegratedServer::ticks(self)
    }
    fn send(&mut self, input: ClientInput) {
        self.frame += 1;
        let _ = self.to.send(ToServer::Input(Box::new(input), self.frame));
    }
    fn local_input(&self, sensors: &Sensors, view: &SeatView) -> Option<(u64, SeatStep)> {
        let step = SeatStep::read(
            |base| sensors.actions.get(base).map(|a| (a.held, a.vector)),
            view.yaw,
        );
        Some((self.frame + 1, step))
    }
    fn editor(&mut self, message: EditorMessage) {
        IntegratedServer::editor(self, message)
    }
    fn is_running(&self) -> bool {
        IntegratedServer::is_running(self)
    }
}

impl Drop for IntegratedServer {
    fn drop(&mut self) {
        #[cfg(any(target_os = "android", test))]
        self.activity.take();
        // The server stops when its inbox closes.
        let (dead, _) = channel();
        self.to = dead;
        let (dead, _) = channel();
        self.editor = dead;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Effects the world is done with, on their way to the client.
#[derive(Resource, Default)]
pub struct Outgoing(pub Vec<Effect>);

#[derive(Resource)]
struct Link {
    inbox: std::sync::Mutex<Receiver<ToServer>>,
    outbox: Sender<ServerTick>,
    #[cfg(test)]
    received: Instant,
    closed: bool,
    frame: u64,
    jump_held: bool,
    tick: u64,
    last_view_turn: u64,
    effects: Vec<Effect>,
    last_scene: String,
    last_switch_serial: u64,
    last_sent_trace_rev: u64,
    last_characters: u64,
    last_living: u64,
    last_machine: u64,
    /// The last tick had a headset player.
    vr: bool,
    /// The last tick told of players in headsets.
    seen: bool,
}

/// A server stepped one fixed tick at a time by its owner: the thread
/// below, or a Web Worker's timer on the web.
pub struct SteppedServer {
    app: App,
}

impl SteppedServer {
    pub fn new(
        mode: Mode,
        rate: f32,
        incoming: Receiver<EditorMessage>,
        inbox: Receiver<ToServer>,
        outbox: Sender<ServerTick>,
        setup: impl FnOnce(&mut App),
    ) -> Self {
        blockloom_core::value::register_blockloom_operators();
        crate::bridge::mark_server_thread();
        let engine = Engine::new(incoming, mode);
        let last_scene = engine.project.active_scene.clone();
        let last_switch_serial = engine.scene_serial;
        let mut app = crate::simulation::headless_server(engine, mode, tick_rate(rate), setup);
        app.insert_resource(Link {
            inbox: std::sync::Mutex::new(inbox),
            outbox,
            #[cfg(test)]
            received: Instant::now(),
            closed: false,
            frame: 0,
            jump_held: false,
            tick: 0,
            last_view_turn: 0,
            effects: Vec::new(),
            last_scene,
            last_switch_serial,
            last_sent_trace_rev: 0,
            last_characters: 0,
            last_living: 0,
            last_machine: 0,
            vr: false,
            seen: false,
        });
        app.init_resource::<Outgoing>();
        register(&mut app);
        Self { app }
    }

    /// One fixed tick. False once the server has stopped.
    pub fn step(&mut self) -> bool {
        self.app.update();
        !(self.app.world().resource::<Link>().closed || self.app.should_exit().is_some())
    }

    /// Ticks a second.
    #[cfg(any(test, target_arch = "wasm32"))]
    pub fn rate(&self) -> f64 {
        self.app
            .world()
            .resource::<Time<Fixed>>()
            .timestep()
            .as_secs_f64()
            .recip()
    }
}

/// A [`SteppedServer`] that speaks JSON, the way a Web Worker's messages
/// carry it: input and editor messages in, each tick out.
#[cfg(any(test, target_arch = "wasm32"))]
pub struct JsonServer {
    server: SteppedServer,
    to: Sender<ToServer>,
    editor: Sender<EditorMessage>,
    from: Receiver<ServerTick>,
}

#[cfg(any(test, target_arch = "wasm32"))]
impl JsonServer {
    pub fn new(mode: Mode, rate: f32, setup: impl FnOnce(&mut App)) -> Self {
        let (to, inbox) = channel();
        let (outbox, from) = channel();
        let (editor, incoming) = channel();
        Self {
            server: SteppedServer::new(mode, rate, incoming, inbox, outbox, setup),
            to,
            editor,
            from,
        }
    }

    pub fn input(&self, json: &str) -> Result<(), String> {
        let input: ClientInput =
            serde_json::from_str(json).map_err(|e| format!("bad input for the server: {e}"))?;
        let _ = self.to.send(ToServer::Input(Box::new(input), 0));
        Ok(())
    }

    pub fn editor(&self, json: &str) -> Result<(), String> {
        let message = blockloom_protocol::decode::<EditorMessage>(json)
            .unwrap_or_else(|| Err("an empty message".into()))
            .map_err(|e| format!("bad editor message for the server: {e}"))?;
        let _ = self.editor.send(message);
        Ok(())
    }

    /// One fixed tick and what it did, as JSON. None once the server stopped.
    pub fn step(&mut self) -> Option<Vec<String>> {
        let running = self.server.step();
        let ticks = self
            .from
            .try_iter()
            .filter_map(|tick| serde_json::to_string(&tick).ok())
            .collect();
        running.then_some(ticks)
    }

    pub fn rate(&self) -> f64 {
        self.server.rate()
    }
}

pub(crate) fn tick_rate(rate: f32) -> f64 {
    if rate.is_finite() {
        f64::from(rate).clamp(1.0, 1000.0)
    } else {
        60.0
    }
}

fn run(
    mode: Mode,
    rate: f32,
    incoming: Receiver<EditorMessage>,
    inbox: Receiver<ToServer>,
    outbox: Sender<ServerTick>,
    #[cfg(any(target_os = "android", test))] visibility: Receiver<Activity>,
) {
    let mut server = SteppedServer::new(mode, rate, incoming, inbox, outbox, |_| {});
    let step = Duration::from_secs_f64(1.0 / tick_rate(rate));
    let mut next = Instant::now();
    #[cfg(any(target_os = "android", test))]
    let mut activity = Activity::Foreground;
    loop {
        // Process the suspension command in one last tick before sleeping.
        #[cfg(any(target_os = "android", test))]
        if let Some(change) = visibility.try_iter().last() {
            activity = change;
        }
        if !server.step() {
            break;
        }
        #[cfg(any(target_os = "android", test))]
        if let Activity::Suspended(until) = &mut activity {
            use std::sync::mpsc::RecvTimeoutError;
            let wake = match until.take() {
                Some(deadline) => {
                    visibility.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                }
                None => visibility
                    .recv()
                    .map_err(|_| RecvTimeoutError::Disconnected),
            };
            match wake {
                Ok(change) => activity = change,
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            next = Instant::now();
            continue;
        }
        pace(&mut next, step);
    }
}

pub(crate) fn pace(next: &mut Instant, step: Duration) {
    *next += step;
    let now = Instant::now();
    if *next > now {
        std::thread::sleep(*next - now);
    } else if now - *next > step * 10 {
        // Drop the debt after a long stall.
        *next = now;
    }
}

fn register(app: &mut App) {
    app.add_systems(
        FixedUpdate,
        receive
            .before(SimStep::Sample)
            .in_set(crate::world::SimulationSet),
    )
    .add_systems(
        FixedPostUpdate,
        send_tick
            .after(crate::dim2::record_poses)
            .after(crate::dim3::record_poses)
            .after(crate::encounters::sample_encounters),
    );
}

/// Drains clients' input: the newest snapshot stands for the seat, and every
/// edge is fired once.
fn receive(
    mut link: ResMut<Link>,
    mut engine: NonSendMut<Engine>,
    mut views: ResMut<SeatViews>,
    mut effects: ResMut<PendingEffects>,
) {
    let mut newest = None;
    loop {
        let got = link.inbox.lock().expect("server inbox").try_recv();
        match got {
            Ok(ToServer::Input(input, frame)) => {
                #[cfg(test)]
                {
                    link.received = Instant::now();
                }
                link.frame = frame;
                link.jump_held = input.sensors.actions.get("Jump").is_some_and(|a| a.held);
                if input.reset_seat0_motor {
                    crate::workbench::reset_seat0_motors();
                }
                for event in input.events.iter().cloned() {
                    engine.fire(event);
                }
                for (scene, transition) in input.switches {
                    crate::world::request_scene_switch(
                        &mut engine,
                        "",
                        &scene,
                        &transition,
                        &mut effects.0,
                    );
                }
                // Keep the transported view until the client has seen that turn.
                if input.view_tick.unwrap_or_default() >= link.last_view_turn {
                    views.0.insert(0, input.view);
                }
                newest = Some(input.sensors);
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                link.closed = true;
                break;
            }
        }
    }
    if let Some(sensors) = newest {
        take_input(sensors);
    }
}

/// Lets blocks read what a client sees. Actors, time and the run's own state
/// stay the server's.
fn take_input(mut sensors: Sensors) {
    blockloom_core::sense::read(|s| {
        sensors.time = s.time;
        sensors.wall_time = s.wall_time;
        sensors.paused = s.paused;
        sensors.current_scene = s.current_scene.clone();
        sensors.scene_names = s.scene_names.clone();
        sensors.current_save_slot = s.current_save_slot.clone();
        sensors.save_slots = s.save_slots.clone();
        sensors.language = s.language.clone();
        sensors.lan_games = s.lan_games.clone();
        sensors.lan_hosting = s.lan_hosting;
        sensors.machines = s.machines.clone();
        sensors.planets = s.planets.clone();
        sensors.system = s.system.clone();
    });
    sensors.actors = blockloom_core::sense::take_actors();
    // Characters live here too, and an approach waits on what they know.
    sensors.npcs = blockloom_core::sense::update_npcs(std::mem::take);
    blockloom_core::sense::publish(sensors);
}

fn local_ack(link: &Link, engine: &Engine) -> SeatAck {
    let mut ack = SeatAck {
        epoch: engine.scene_serial,
        input_tick: link.frame,
        jump_held: link.jump_held,
        ..Default::default()
    };
    if engine.running
        && !engine.paused
        && !engine.rebuild
        && let Some(actor) = crate::predict::own_motor(0)
        && !link
            .effects
            .iter()
            .any(|e| matches!(e, Effect::GoTo { actor: target, .. } if target == &actor))
        && let Some(bytes) = blockloom_core::physics::motor::save_state(&actor)
    {
        ack.actor = actor;
        ack.motor = bytes;
    }
    ack
}

type Posed<'a> = (
    &'a ActorId,
    &'a Transform,
    Option<&'a PhysicsPose>,
    &'a Visibility,
);
type PoseChanged = Or<(
    Changed<Transform>,
    Changed<PhysicsPose>,
    Changed<Visibility>,
)>;

fn send_tick(
    mut link: ResMut<Link>,
    mut outgoing: ResMut<Outgoing>,
    mut hearing: ResMut<crate::hearing::Hearing>,
    engine: NonSendMut<Engine>,
    encounters: Option<Res<crate::encounters::EncounterRuntime>>,
    workbench: Option<Res<crate::workbench::WorkbenchHost>>,
    held: Option<Res<crate::grab::HeldNow>>,
    vr: Option<Res<crate::vr_player::VrStands>>,
    (characters, living, machine, planets): (
        Option<Res<crate::ai::watch::NpcWatch>>,
        Option<Res<crate::living::watch::LivingReport>>,
        Option<Res<crate::machines::watch::MachineReport>>,
        Option<ResMut<crate::planet::Planets>>,
    ),
    actors: Query<Posed>,
    changed: Query<Posed, PoseChanged>,
    doors: Option<Res<crate::doorways3::Doorways3>>,
    previous: Query<&PrevPose>,
    cloth: Query<(&ActorId, &crate::cloth::Surface)>,
    // Whether the last tick was sent by a running world.
    mut ran: Local<Option<bool>>,
) {
    link.tick += 1;
    let captions = hearing.for_owner(&mut outgoing.0);
    link.effects.append(&mut outgoing.0);
    // Deliver the scene with its initial poses and UI effects. The swap
    // tick still has the outgoing entities until Update rebuilds them.
    let scene = (!engine.scene_start_pending && engine.project.active_scene != link.last_scene)
        .then(|| {
            link.last_scene = engine.project.active_scene.clone();
            engine.project.active_scene.clone()
        });
    let transition = (engine.scene_serial != link.last_switch_serial).then(|| {
        link.last_switch_serial = engine.scene_serial;
        engine.scene_transition.clone()
    });
    let pose_of =
        |(id, t, pose, visible): (&ActorId, &Transform, Option<&PhysicsPose>, &Visibility)| {
            ActorPose {
                id: id.0.clone(),
                transform: pose.map_or(*t, |p| p.0),
                visible: *visible != Visibility::Hidden,
            }
        };
    // Everyone at a start or a stop, so nothing outlives the run it is from.
    let partial = ran.replace(engine.running) == Some(engine.running) && scene.is_none();
    let poses: Vec<ActorPose> = if partial {
        changed.iter().map(pose_of).collect()
    } else {
        actors.iter().map(pose_of).collect()
    };
    let encounter_trace = encounters.and_then(|e| {
        if e.trace_revision != link.last_sent_trace_rev {
            link.last_sent_trace_rev = e.trace_revision;
            Some(e.trace.clone())
        } else {
            None
        }
    });
    let mut crossings = Vec::new();
    let mut portal_interval = None;
    if !engine.running || engine.rebuild || scene.is_some() {
        link.last_view_turn = 0;
    }
    if engine.running
        && !engine.rebuild
        && let Some(doors) = doors
    {
        portal_interval = doors.presentation_interval(engine.paused);
        let mut ordered: Vec<_> = doors.receipts.iter().collect();
        ordered.sort_unstable_by_key(|(_, receipt)| receipt.ordinal);
        for (&entity, receipt) in ordered {
            if let Ok((id, ..)) = actors.get(entity)
                && let Ok(start) = previous.get(entity)
            {
                if engine
                    .actor(&id.0)
                    .is_some_and(|a| a.components.camera().is_some())
                    && blockloom_core::physics::controller::spec_of(&id.0).is_some()
                {
                    link.last_view_turn = link.tick;
                }
                let samples = doors.samples.get(&entity).map_or(&[][..], Vec::as_slice);
                crossings.push((
                    id.0.clone(),
                    CrossingPose::new(start.0, receipt, samples, engine.paused),
                ));
            }
        }
    }
    let tick = ServerTick {
        #[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
        lobby: engine
            .project
            .multiplayer
            .enabled
            .then(|| engine.lan.lobby.clone()),
        #[cfg(test)]
        authority_times: Some((link.received, Instant::now())),
        #[cfg(test)]
        sequence: 0,
        tick: link.tick,
        seat: (link.frame != 0).then(|| local_ack(&link, &engine)),
        effects: std::mem::take(&mut link.effects),
        captions,
        poses,
        cloth: if engine.running && !engine.rebuild && !engine.scene_start_pending {
            cloth
                .iter()
                .filter_map(|(actor, s)| Some((actor.0.clone(), s.update()?)))
                .collect()
        } else {
            Vec::new()
        },
        crossings,
        portal_interval,
        partial,
        roster: None,
        scene,
        transition,
        encounter_trace,
        workbench: workbench.and_then(|w| w.status(engine.save_branch.as_deref())),
        characters: characters
            .filter(|watch| {
                std::mem::replace(&mut link.last_characters, watch.revision) != watch.revision
            })
            .map(|watch| watch.characters.clone()),
        living: living
            .filter(|living| {
                std::mem::replace(&mut link.last_living, living.revision) != living.revision
            })
            .and_then(|living| living.report.clone()),
        machine: machine
            .filter(|machine| {
                std::mem::replace(&mut link.last_machine, machine.revision) != machine.revision
            })
            .and_then(|machine| machine.report.clone()),
        planets: planets
            .filter(|_| engine.running && !engine.rebuild)
            .and_then(|mut planets| planets.tell()),
        held: held
            .filter(|held| held.is_changed() || !partial)
            .map(|held| held.clone()),
        // Once more when they leave, which says so.
        vr: vr.and_then(|vr| vr.0.get(&0).copied()).filter(|vr| {
            let was = std::mem::replace(&mut link.vr, vr.on);
            vr.on || was
        }),
        seen: {
            let seen = crate::vr_player::everybody();
            let was = std::mem::replace(&mut link.seen, !seen.is_empty());
            (was || !seen.is_empty()).then_some(seen)
        },
    };
    if link.outbox.send(tick).is_err() {
        link.closed = true;
    }
}

/// A world following an integrated server: it applies each tick's effects
/// the way the server did, poses every actor where the server left it, and
/// sends its own input back.
#[derive(Resource)]
pub struct Following {
    pub(crate) server: std::sync::Mutex<Box<dyn ServerLink>>,
    /// Where the server last left each actor, applied after this world's own
    /// step.
    pub(crate) poses: Poses,
    pub(crate) crossings: Vec<(String, CrossingPose)>,
    pub(crate) crossing_batch: bool,
    pub(crate) portal_interval: Option<PortalInterval>,
    pub last_tick: u64,
    #[cfg(test)]
    pub trace: Option<Vec<(Instant, ServerTick)>>,
    /// This world's own player, moved ahead of the authority.
    pub(crate) prediction: crate::predict::Prediction,
    /// Guest action presses since the last fixed tick.
    presses: std::collections::HashMap<String, blockloom_core::input::ActionSense>,
}

/// Each actor's newest pose, and who has one this world has yet to apply.
#[derive(Default)]
pub(crate) struct Poses {
    all: blockloom_core::sense::IdMap<ActorPose>,
    fresh: Vec<String>,
    /// Apply everyone's: the set was replaced, or this world stopped following.
    pub everyone: bool,
}

impl Poses {
    pub fn get(&self, actor: &str) -> Option<&ActorPose> {
        self.all.get(actor)
    }

    fn take(&mut self, poses: Vec<ActorPose>, partial: bool) {
        if !partial {
            self.all.clear();
            self.fresh.clear();
            self.everyone = true;
        }
        for pose in poses {
            match self.all.get_mut(&pose.id) {
                Some(held) => {
                    held.transform = pose.transform;
                    held.visible = pose.visible;
                }
                None => {
                    self.all.insert(pose.id.clone(), pose.clone());
                }
            }
            if !self.everyone {
                self.fresh.push(pose.id);
            }
        }
    }
}

impl Following {
    pub fn editor(&self, message: EditorMessage) {
        self.server.lock().expect("server link").editor(message);
    }

    /// Whether the server is a host on another machine.
    pub fn remote(&self) -> bool {
        self.server.lock().expect("server link").remote()
    }

    /// The seat this world plays.
    pub fn seat(&self) -> u8 {
        self.server.lock().expect("server link").seat()
    }

    /// A remote player number, zero while the host is assigning a seat.
    #[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
    pub fn remote_player(&self) -> Option<u8> {
        let link = self.server.lock().expect("server link");
        link.remote()
            .then(|| if link.joining() { 0 } else { link.seat() + 1 })
    }

    pub fn new(server: Box<dyn ServerLink>) -> Self {
        Self {
            server: std::sync::Mutex::new(server),
            poses: Poses::default(),
            crossings: Vec::new(),
            crossing_batch: false,
            portal_interval: None,
            last_tick: 0,
            #[cfg(test)]
            trace: None,
            prediction: Default::default(),
            presses: Default::default(),
        }
    }
}

/// Whether this world runs its game on an integrated server: every game
/// does, on a thread or, on the web, in the page's worker (a page that
/// started none plays directly). `BLOCKLOOM_SERVER=direct` runs the
/// simulation in this world instead, to compare.
#[cfg(not(target_arch = "wasm32"))]
pub fn integrated() -> bool {
    std::env::var("BLOCKLOOM_SERVER").map_or(true, |v| v != "direct")
}

#[cfg(target_arch = "wasm32")]
pub fn integrated() -> bool {
    crate::web_server::has_worker()
}

/// Makes `app`'s world a client of `server`.
pub fn follow(app: &mut App, server: impl ServerLink + 'static) {
    register_client(app);
    app.world_mut().non_send_mut::<Engine>().authority = false;
    // The server records the run; the client's poses only follow it.
    app.world_mut().remove_resource::<crate::record::Recorder>();
    app.insert_resource(Following::new(Box::new(server)));
}

/// A switch this world makes between frames.
pub enum LinkChange {
    /// Join the LAN game this invite names, as the next player.
    Join(String),
    /// The host went away: play this world's own game again.
    Return(String),
    /// The guest chose to leave, or the application was suspended.
    Leave,
}

#[derive(Resource, Default)]
pub struct LinkRequest(pub Option<LinkChange>);

#[derive(Resource)]
struct ClientSystems;

/// The systems a world that follows a server runs, idle until it does, so
/// a world can join a LAN game mid-run.
pub fn register_client(app: &mut App) {
    if app.world().contains_resource::<ClientSystems>() {
        return;
    }
    app.insert_resource(ClientSystems)
        .init_resource::<LinkRequest>()
        .init_resource::<crate::vr_player::OwnSeat>()
        .init_resource::<crate::vr_seen::Everybody>()
        .add_systems(
            FixedUpdate,
            take_ticks
                .after(SimStep::Sample)
                .before(SimStep::PluginInput)
                .run_if(resource_exists::<Following>),
        )
        .add_systems(
            FixedUpdate,
            client_verbs
                .after(SimStep::Verbs)
                .before(SimStep::ClearEffects),
        )
        .add_systems(
            FixedPostUpdate,
            (
                pose_from_server,
                crate::doorways::follow_crossings.run_if(crate::is_2d),
                crate::doorways3::follow_crossings.run_if(crate::is_3d),
            )
                .chain()
                .after(crate::dim2::record_poses)
                .after(crate::dim3::record_poses)
                .run_if(resource_exists::<Following>),
        )
        .add_systems(Update, switch_link.before(crate::world::pump_editor))
        .add_systems(
            FixedUpdate,
            sample_tick
                .after(take_ticks)
                .before(SimStep::PluginInput)
                .run_if(resource_exists::<Following>),
        )
        .add_systems(Last, send_input.run_if(resource_exists::<Following>))
        .add_systems(
            FixedUpdate,
            (
                crate::predict::rewind,
                crate::predict::drive,
                crate::predict::apply,
            )
                .chain()
                .in_set(SimStep::Common)
                .run_if(|link: Option<Res<Following>>| link.is_some_and(|f| f.remote())),
        )
        .add_systems(
            Update,
            (
                preview_frame,
                crate::predict::rewind,
                crate::predict::drive,
                crate::predict::apply,
            )
                .chain()
                .after(crate::world::publish_sensors)
                .after(crate::world::interpolate_poses)
                .before(crate::world::drive_camera)
                .run_if(|link: Option<Res<Following>>| {
                    link.is_some_and(|f| f.prediction.local_baseline())
                }),
        )
        .add_systems(
            FixedUpdate,
            (
                crate::predict::refresh::two.run_if(crate::is_2d),
                crate::predict::refresh::three.run_if(crate::is_3d),
            )
                .after(sample_tick)
                .before(SimStep::Common)
                .run_if(resource_exists::<Following>),
        )
        .add_systems(
            Update,
            crate::predict::preview_guest
                .after(crate::world::publish_sensors)
                .after(crate::predict::show_offset)
                .before(crate::world::drive_camera)
                .run_if(|link: Option<Res<Following>>| link.is_some_and(|f| f.remote())),
        )
        .add_systems(
            Update,
            crate::predict::show_offset
                .after(crate::world::interpolate_poses)
                .before(crate::world::drive_camera)
                .run_if(resource_exists::<Following>),
        );
}

pub(crate) fn camera_yaw(
    cameras: &Query<&GlobalTransform, With<crate::world::WorldCamera>>,
) -> Option<f32> {
    cameras.iter().next().map(|camera| {
        let forward = camera.forward();
        (-forward.x).atan2(-forward.z)
    })
}

/// Where this world's camera, and the body it turns, look.
fn seat_view(
    cameras: &Query<&GlobalTransform, With<crate::world::WorldCamera>>,
    facing: &crate::player_camera::BodyFacing,
) -> SeatView {
    SeatView {
        yaw: facing.1.or_else(|| camera_yaw(cameras)),
        facing: facing
            .0
            .iter()
            .next()
            .map(|(actor, yaw)| (Some(actor.clone()), *yaw)),
    }
}

/// Hands the link this fixed tick's input.
fn sample_tick(
    mut following: ResMut<Following>,
    engine: NonSend<Engine>,
    cameras: Query<&GlobalTransform, With<crate::world::WorldCamera>>,
    facing: Res<crate::player_camera::BodyFacing>,
    mut workbench: Option<ResMut<crate::workbench::WorkbenchHost>>,
) {
    if !engine.running {
        return;
    }
    let live_view = seat_view(&cameras, &facing);
    let view = workbench
        .as_deref_mut()
        .map_or(live_view.clone(), |wb| wb.frozen_or_live_view(live_view));
    let following = &mut *following;
    let mut link = following.server.lock().expect("server link");
    blockloom_core::sense::read(|sensors| {
        // Redraws can press and release before the next tick. Feed the same
        // one-tick tap to the host and to local movement prediction.
        following
            .presses
            .retain(|name, _| sensors.actions.get(name).is_some_and(|action| !action.held));
        let tapped = (!following.presses.is_empty()).then(|| {
            let mut actions = sensors.actions.clone();
            actions.extend(following.presses.drain());
            Sensors {
                actions,
                vr: sensors.vr,
                ..Default::default()
            }
        });
        let sensors = tapped.as_ref().unwrap_or(sensors);
        if let Some(tick) = link.sample_tick(sensors, &view) {
            following.prediction.record(tick, sensors, view.yaw);
        }
    });
}

// Preview the fresh sensor snapshot even on redraws without a fixed tick.
fn preview_frame(
    time: Res<Time>,
    // The sensor snapshot lives on the simulation thread.
    _engine: NonSend<Engine>,
    mut following: ResMut<Following>,
    cameras: Query<&GlobalTransform, With<crate::world::WorldCamera>>,
    facing: Res<crate::player_camera::BodyFacing>,
    mut workbench: Option<ResMut<crate::workbench::WorkbenchHost>>,
    standing: Option<Res<crate::xr::stand::Standing>>,
) {
    // A headset draws its player on a clock of its own (`VrTrack`).
    if standing.is_some_and(|standing| standing.actor.is_some()) {
        following.prediction.rest();
        return;
    }
    let live_view = seat_view(&cameras, &facing);
    let view = workbench
        .as_deref_mut()
        .map_or(live_view.clone(), |wb| wb.frozen_or_live_view(live_view));
    let following = &mut *following;
    let link = following.server.lock().expect("server link");
    if let Some((frame, input)) = blockloom_core::sense::read(|s| link.local_input(s, &view)) {
        following
            .prediction
            .preview(frame, input, time.delta_secs());
    }
}

/// `join LAN game`, once the blocks' world has made its target an invite.
fn client_verbs(effects: Res<PendingEffects>, mut request: ResMut<LinkRequest>) {
    for (_, args) in crate::verbs::calls(&effects, "join_lan") {
        if let Some(invite) = args.first().and_then(|a| a.as_str()) {
            request.0 = Some(LinkChange::Join(invite.to_string()));
        }
    }
}

/// Joins a host, or comes back from one, and starts this world's run over.
fn switch_link(world: &mut World) {
    plugins_play_here(world);
    let Some(change) = world.resource_mut::<LinkRequest>().0.take() else {
        return;
    };
    match change {
        LinkChange::Join(invite) => join(world, invite),
        LinkChange::Return(_) | LinkChange::Leave => {
            if let LinkChange::Return(why) = change {
                crate::bridge::send(&blockloom_protocol::RuntimeMessage::Error {
                    actor: String::new(),
                    message: why.clone(),
                });
                #[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
                {
                    world.non_send_mut::<Engine>().lan.notice = Some(why);
                }
            }
            let home_has_plugins = crate::plugins::hosts_world(world.non_send::<Engine>());
            crate::plugins::end(&mut world.non_send_mut::<Engine>());
            if integrated() && !home_has_plugins {
                serve_again(world);
            } else {
                world.remove_resource::<Following>();
                let mut engine = world.non_send_mut::<Engine>();
                engine.authority = true;
                engine.plugins_here = integrated() && home_has_plugins;
            }
            world.insert_resource(crate::vr_player::OwnSeat(0));
            world.insert_resource(crate::vr_seen::Everybody::default());
            let mut engine = world.non_send_mut::<Engine>();
            engine.restart = engine.running || engine.starting;
        }
    }
}

/// The integrated server is headless: it has no presentation stage, so a
/// world plugin's streaming hook (which builds and lights what is drawn, and
/// queues the pages collision needs) never runs there, and nothing carries
/// its sections to the drawing world. Until it can, a run whose loadout hosts
/// world plugins plays in the drawing world, the way
/// `BLOCKLOOM_SERVER=direct` does; the world follows a fresh server again
/// once the loadout is empty. Only an idle world switches, and only away
/// from its own server, never a LAN host.
fn plugins_play_here(world: &mut World) {
    let engine = world.non_send::<Engine>();
    if engine.running || engine.starting {
        return;
    }
    let wants = crate::plugins::hosts_world(engine);
    let here = engine.plugins_here;
    match world.get_resource::<Following>() {
        Some(following) if wants && !following.remote() => {
            world.remove_resource::<Following>();
            let mut engine = world.non_send_mut::<Engine>();
            engine.authority = true;
            engine.plugins_here = true;
            if let Some(recorder) = crate::record::Recorder::from_env() {
                world.insert_resource(recorder);
            }
        }
        None if here && !wants => {
            world.non_send_mut::<Engine>().plugins_here = false;
            if integrated() {
                world.remove_resource::<crate::record::Recorder>();
                world.non_send_mut::<Engine>().authority = false;
                serve_again(world);
            }
        }
        _ => {}
    }
}

/// Follows a new integrated server that holds this world's project.
fn serve_again(world: &mut World) {
    let engine = world.non_send::<Engine>();
    let mode = world.resource::<crate::engine::Dimension>().0;
    let server = IntegratedServer::spawn(mode, engine.project.world.fixed_rate);
    server.editor(EditorMessage::Load {
        project: Box::new(engine.project.clone()),
        dir: engine
            .project_dir
            .as_ref()
            .map(|dir| dir.to_string_lossy().into_owned()),
    });
    server.editor(EditorMessage::Plugins {
        loadout: engine.plugins.loadout.clone(),
    });
    server.editor(EditorMessage::WatchBlocks(engine.block_watch.clone()));
    server.editor(EditorMessage::WatchLiving(engine.living_watch.clone()));
    server.editor(EditorMessage::WatchMachine(engine.machine_watch.clone()));
    server.editor(EditorMessage::WatchPlanet(engine.planet_watch.clone()));
    server.editor(EditorMessage::WatchSystem(engine.system_watch.clone()));
    if engine.save_branch.is_some() {
        server.editor(EditorMessage::Workbench(
            blockloom_protocol::WorkbenchCommand::SetSaveBranch {
                branch: engine.save_branch.clone(),
            },
        ));
    }
    #[cfg(target_os = "android")]
    if world
        .get_resource::<crate::android::Background>()
        .is_some_and(|b| b.0)
    {
        server.editor(EditorMessage::AndroidForeground {
            active: false,
            copied: None,
        });
    }
    world.insert_resource(Following::new(Box::new(server)));
}

#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
fn join(world: &mut World, invite: String) {
    let mut engine = world.non_send_mut::<Engine>();
    if !engine.project.multiplayer.enabled {
        return;
    }
    let trusted = crate::lan::own_build(&engine);
    let target = crate::lan::remote::JoinTarget { invite, trusted };
    match crate::lan::remote::RemoteServer::connect(&target) {
        Ok(remote) => {
            // This world stops hosting; its own server, if any, stops when dropped.
            crate::lan::close(&mut engine);
            crate::plugins::end(&mut engine);
            engine.authority = false;
            engine.restart = true;
            world.remove_resource::<crate::record::Recorder>();
            world.insert_resource(Following::new(Box::new(remote)));
        }
        Err(error) => {
            let message = format!("Couldn't join the LAN game: {error}");
            engine.lan.notice = Some(message.clone());
            crate::lan::report(&engine, Some(message.clone()));
            crate::bridge::send(&blockloom_protocol::RuntimeMessage::Error {
                actor: String::new(),
                message,
            });
        }
    }
}

#[cfg(not(all(feature = "multiplayer", not(target_arch = "wasm32"))))]
fn join(_: &mut World, _: String) {
    crate::bridge::send(&blockloom_protocol::RuntimeMessage::Error {
        actor: String::new(),
        message:
            "This build can't join LAN games: enable multiplayer and rebuild for desktop or Android"
                .into(),
    });
}

/// Every tick that arrived since the last step: their effects in order, and
/// the newest poses.
fn take_ticks(
    mut following: ResMut<Following>,
    mut effects: ResMut<PendingEffects>,
    mut hearing: Option<ResMut<crate::hearing::Hearing>>,
    mut engine: NonSendMut<Engine>,
    mut manager: Option<ResMut<crate::ui::UiManager>>,
    mut mirror: Option<ResMut<crate::workbench::ClientWorkbenchMirror>>,
    (mut watch, mut living, mut machine, mut planets): (
        Option<ResMut<crate::ai::watch::NpcWatch>>,
        Option<ResMut<crate::living::watch::LivingReport>>,
        Option<ResMut<crate::machines::watch::MachineReport>>,
        Option<ResMut<crate::planet::Planets>>,
    ),
    mut held: Option<ResMut<crate::grab::HeldNow>>,
    mut track: Option<ResMut<crate::vr_player::VrTrack>>,
    mut everybody: ResMut<crate::vr_seen::Everybody>,
    mut own: ResMut<crate::vr_player::OwnSeat>,
    transforms: Query<&Transform, With<ActorId>>,
    colors: Query<&roster::LiveColor>,
    mut cloth: Query<&mut crate::cloth::Surface>,
    time: Res<Time>,
) {
    let ticks = following.server.lock().expect("server link").ticks();
    following.crossings.clear();
    // A drained batch has no single interpolation interval. Keep every camera turn and snap.
    following.crossing_batch = ticks.len() != 1
        || ticks
            .first()
            .is_some_and(|tick| Some(tick.tick) != following.last_tick.checked_add(1));
    // A world that isn't running draws the document, not the server's run.
    if !engine.running {
        // Later ticks only say what changed, so these still count.
        for tick in ticks {
            if !tick.poses.is_empty() || tick.roster.is_some() {
                following.poses.take(tick.poses, tick.partial);
            }
        }
        following.poses.everyone = true;
        following.portal_interval = None;
        following.prediction = Default::default();
        following.presses.clear();
        return;
    }
    let seat = following.seat();
    let remote = following.remote();
    // An idle tick has no new interval to interpolate. Keep the accepted end.
    following.portal_interval = if remote {
        None
    } else {
        following.portal_interval.map(PortalInterval::hold)
    };
    following.prediction.set_seat(seat, remote);
    own.set_if_neq(crate::vr_player::OwnSeat(seat));
    let now = time.elapsed_secs_f64();
    for tick in ticks {
        #[cfg(test)]
        if let Some(trace) = &mut following.trace {
            trace.push((Instant::now(), tick.clone()));
        }
        #[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
        if let Some(lobby) = tick.lobby {
            engine.lan.lobby = lobby;
        }
        if let Some(transition) = tick.transition.as_deref() {
            engine.veil.start(transition);
        }
        let lan_scene = tick
            .roster
            .as_ref()
            .filter(|r| r.scene != engine.project.active_scene().name)
            .map(|r| r.scene.as_str());
        if let Some(scene) = tick.scene.as_deref().or(lan_scene) {
            // Anything still queued belongs to the outgoing scene and would
            // otherwise hit the incoming interface before its own effects.
            effects.0.clear();
            following.crossings.clear();
            following.portal_interval = None;
            following.presses.clear();
            crate::world::apply_remote_scene_switch(
                &mut engine,
                &transforms,
                scene,
                manager.as_deref_mut(),
                now,
            );
            if engine.rebuild
                && let Some(hearing) = hearing.as_deref_mut()
            {
                hearing.switching();
            }
        }
        if !remote && !engine.rebuild {
            crate::cloth::receive(&engine, &mut cloth, tick.cloth);
        }
        // Only the authority runs the VM. Its bridge leaves editor output to the client.
        for effect in tick.effects.into_iter().filter(for_clients) {
            engine.report_output(&effect);
            effects.0.push(effect);
        }
        if !remote
            && !tick.captions.is_empty()
            && let Some(hearing) = hearing.as_deref_mut()
        {
            hearing.receive(tick.captions);
        }
        following.last_tick = tick.tick;
        if !tick.poses.is_empty() || tick.roster.is_some() {
            following.poses.take(tick.poses, tick.partial);
        }
        if !remote {
            following.portal_interval = if let Some(next) = tick.portal_interval {
                following.crossing_batch =
                    following.crossing_batch || !next.follows(following.portal_interval);
                Some(if following.crossing_batch {
                    next.hold()
                } else {
                    next
                })
            } else {
                None
            };
            following.crossings.extend(tick.crossings);
        }
        if let Some(mut seat) = tick.seat {
            // Never rewind an interpolated crossing to the final chart during preview.
            if following.portal_interval.is_some()
                || following.crossings.iter().any(|(id, _)| id == &seat.actor)
            {
                seat.motor.clear();
            }
            following.prediction.acknowledge(seat);
        }
        if let (Some(now), Some(held)) = (tick.held, held.as_deref_mut()) {
            *held = now;
        }
        if let (Some(stand), Some(track)) = (tick.vr, track.as_deref_mut()) {
            track.push(stand);
        }
        if let Some(seen) = tick.seen {
            everybody.0 = seen;
        }
        if let Some(mirror) = mirror.as_deref_mut() {
            if let Some(trace) = tick.encounter_trace {
                mirror.encounter_trace = trace;
            }
            mirror.workbench = tick.workbench;
        }
        if let (Some(watch), Some(characters)) = (watch.as_deref_mut(), tick.characters) {
            watch.set(characters);
        }
        if let (Some(living), Some(report)) = (living.as_deref_mut(), tick.living) {
            living.set(Some(report));
        }
        if let (Some(machine), Some(report)) = (machine.as_deref_mut(), tick.machine) {
            machine.set(Some(report));
        }
        if let (Some(planets), Some(told)) = (planets.as_deref_mut(), tick.planets) {
            planets.follow(*told);
        }
        if let Some(roster) = tick.roster
            && !engine.rebuild
        {
            roster.catch_up(&mut engine, &mut effects.0, |entity| {
                colors.get(entity).copied().ok()
            });
        }
    }
    #[cfg(feature = "plugins")]
    following
        .server
        .lock()
        .expect("server link")
        .sync_plugins(&mut engine);
}

type PoseParts<'a> = (
    &'a ActorId,
    &'a mut Transform,
    Option<&'a mut PhysicsPose>,
    &'a mut Visibility,
    Option<&'a mut crate::engine::PrevPose>,
);

/// Settles this world where the server left it: everyone it hasn't posed yet,
/// and everyone this world's own step moved.
fn pose_from_server(
    mut following: ResMut<Following>,
    engine: NonSend<Engine>,
    fixed: Res<Time<Fixed>>,
    mut actors: Query<PoseParts>,
) {
    if !engine.running {
        return;
    }
    let following = &mut *following;
    let everyone = std::mem::take(&mut following.poses.everyone);
    let fresh = std::mem::take(&mut following.poses.fresh);
    let poses = &following.poses;
    let link = following.server.lock().expect("server link");
    if !link.remote() && !everyone {
        // With most of the cast moving, one walk beats finding each by id.
        if fresh.len() * 2 > actors.iter().len() {
            for (id, mut transform, physics, mut visible, _) in &mut actors {
                if let Some(pose) = poses.get(&id.0) {
                    settle(pose, pose.transform, &mut transform, physics, &mut visible);
                }
            }
            return;
        }
        for (id, mut transform, physics, mut visible, _) in &mut actors {
            if (transform.is_changed()
                || visible.is_changed()
                || physics.as_ref().is_some_and(|p| p.is_changed()))
                && let Some(pose) = poses.get(&id.0)
            {
                settle(pose, pose.transform, &mut transform, physics, &mut visible);
            }
        }
        for id in &fresh {
            if let Some(&entity) = engine.entities.get(id)
                && let Some(pose) = poses.get(id)
                && let Ok((_, mut transform, physics, mut visible, _)) = actors.get_mut(entity)
            {
                settle(pose, pose.transform, &mut transform, physics, &mut visible);
            }
        }
        return;
    }
    // A local preview belongs to display only. Fixed poses stay authoritative.
    let own = following.prediction.predicted().filter(|_| link.remote());
    let dt = fixed.timestep().as_secs_f32();
    for pose in poses.all.values() {
        let Some(entity) = engine.entities.get(&pose.id) else {
            continue;
        };
        let Ok((_, mut transform, physics, mut visible, previous)) = actors.get_mut(*entity) else {
            continue;
        };
        // This world moves its own player: the host only turns and sizes it.
        let mut pose_transform = pose.transform;
        if own == Some(pose.id.as_str()) {
            if following.prediction.snapped
                && let Some(mut previous) = previous
            {
                previous.0 = pose.transform;
            }
            pose_transform.translation = transform.translation;
        } else if let Some(remote) = link.remote_pose(&pose.id, dt) {
            pose_transform = remote;
            if let Some(mut previous) = previous
                && (link.remote_reset(&pose.id)
                    || previous.0.translation.distance(remote.translation)
                        > crate::lan::snap_distance(engine.project.world.mode))
            {
                previous.0 = remote;
            }
        }
        settle(pose, pose_transform, &mut transform, physics, &mut visible);
    }
}

/// Writes only what differs, so an actor already there stays unmarked.
fn settle(
    pose: &ActorPose,
    at: Transform,
    transform: &mut Mut<Transform>,
    physics: Option<Mut<PhysicsPose>>,
    visible: &mut Mut<Visibility>,
) {
    if **transform != at {
        **transform = at;
    }
    if let Some(mut physics) = physics
        && physics.0 != at
    {
        physics.0 = at;
    }
    let want = if pose.visible {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    if **visible != want {
        **visible = want;
    }
}

/// The server samples its own actors and level. Flat rooms have infinite z bounds,
/// which JSON would turn into null on the way to the web worker.
fn seat_sensors(snapshot: &Sensors) -> Sensors {
    let mut sensors = snapshot.clone();
    sensors.actors.clear();
    sensors.level = Default::default();
    sensors
}

/// Once a frame: this world's input and the events it saw.
fn send_input(
    mut following: ResMut<Following>,
    mut engine: NonSendMut<Engine>,
    mut exit: MessageWriter<AppExit>,
    cameras: Query<&GlobalTransform, With<crate::world::WorldCamera>>,
    facing: Res<crate::player_camera::BodyFacing>,
    mut request: ResMut<LinkRequest>,
    mut workbench: Option<ResMut<crate::workbench::WorkbenchHost>>,
    #[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))] mut last_player: Local<
        Option<u8>,
    >,
) {
    #[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
    if crate::bridge::attached() {
        let player = following.remote_player();
        if player != *last_player {
            *last_player = player;
            if player.is_some() {
                let mut status = crate::lan::status(&engine);
                status.guest_player = player;
                crate::bridge::send(&blockloom_protocol::RuntimeMessage::LanSession(status));
            }
        }
    }
    {
        let link = following.server.lock().expect("server link");
        if !link.is_running() {
            if link.remote() {
                if request.0.is_none() {
                    let why = link
                        .failure()
                        .unwrap_or_else(|| "The LAN game ended".into());
                    request.0 = Some(LinkChange::Return(format!("{why}: back to your own game")));
                }
            } else {
                // Nothing to show once its own server is gone (a recorder
                // or profiler finished there, or it stopped).
                exit.write(AppExit::Success);
            }
            return;
        }
    }
    if std::mem::take(&mut engine.start_server) {
        // The server plays the world this run grew.
        if engine.authored.is_some() {
            following.editor(EditorMessage::Worlds {
                seeds: engine.world_seeds.clone(),
            });
        }
        following.editor(EditorMessage::Start);
    }
    let mut events = std::mem::take(&mut engine.forwarded);
    let neutral_sync = workbench
        .as_deref_mut()
        .is_some_and(|wb| wb.take_neutral_server_sync());
    let reset_seat0_motor = workbench
        .as_deref_mut()
        .is_some_and(|wb| wb.take_motor_reset_sync());
    if neutral_sync || reset_seat0_motor {
        // Also reset client-side prediction copy of Player 0's motor.
        crate::workbench::reset_seat0_motors();
    }
    let fenced = workbench.as_deref().is_some_and(|wb| wb.is_fenced());
    let live_view = seat_view(&cameras, &facing);
    let view = workbench
        .as_deref_mut()
        .map_or(live_view.clone(), |wb| wb.frozen_or_live_view(live_view));
    // Set aside, not copied: there can be thousands, and none are sent.
    let actors = blockloom_core::sense::take_actors();
    let mut sensors = blockloom_core::sense::read(seat_sensors);
    blockloom_core::sense::return_actors(actors);
    if neutral_sync || fenced {
        // fence ONLY Seat 0's raw devices, actions (`player <= 1`) and
        // events; Player 2+ actions and events continue reaching the server.
        let seat0_actions: std::collections::HashSet<String> = engine
            .project
            .settings
            .input
            .actions
            .iter()
            .filter(|a| a.player <= 1)
            .map(|a| a.name.to_lowercase())
            .collect();
        events.retain(|ev| match ev {
            Event::Key(_) | Event::Touched | Event::Click { .. } => false,
            Event::Action(name) => !seat0_actions.contains(&name.to_lowercase()),
            _ => true,
        });
        sensors.keys.clear();
        sensors.mouse_buttons.clear();
        sensors.mouse_down = false;
        sensors.mouse_delta = [0.0; 2];
        sensors.touches.clear();
        sensors.gamepad_buttons.clear();
        sensors.gamepad_axes.clear();
        for (name, action) in sensors.actions.iter_mut() {
            if seat0_actions.contains(&name.to_lowercase()) {
                *action = Default::default();
            }
        }
    }
    let following = &mut *following;
    let mut link = following.server.lock().expect("server link");
    if link.remote() {
        if !engine.running
            || !engine.window_focused
            || engine.paused
            || fenced
            || neutral_sync
            || reset_seat0_motor
            || !sensors.ui_focus.is_empty()
        {
            following.presses.clear();
        } else {
            for (name, action) in &sensors.actions {
                if action.pressed && action.held {
                    following.presses.insert(name.clone(), *action);
                }
            }
        }
    }
    let view_tick = (!link.remote() && facing.1.is_some() && !fenced && !neutral_sync)
        .then_some(following.last_tick);
    link.send(ClientInput {
        sensors,
        events,
        switches: std::mem::take(&mut engine.client_scene_switches),
        view,
        view_tick,
        reset_seat0_motor,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::blocks::{Instruction, InstructionKind, Strand};
    use blockloom_core::project::Actor;
    use blockloom_core::scene::Visual;
    use blockloom_core::value::{Op, Value};

    /// One actor that moves only while space is held.
    fn walker(mode: Mode) -> Project {
        let mut actor = Actor::new(
            "Player",
            Visual::Rect {
                color: "#FFFFFF".to_string(),
                size: [10.0, 10.0],
            },
        );
        actor.graph.strands = vec![Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::Forever {
                    body: vec![Instruction::new(InstructionKind::If {
                        condition: Value::op(Op::from_name("KeyDown"), vec![Value::text("space")]),
                        body: vec![Instruction::new(InstructionKind::Move {
                            steps: Value::number(5.0),
                        })]
                        .into(),
                    })]
                    .into(),
                }),
            ],
        )]
        .into_iter()
        .map(std::sync::Arc::new)
        .collect();
        let mut project = Project::starter("server", mode);
        project.actors = vec![actor];
        project
    }

    fn x_after(server: &mut IntegratedServer, ticks: usize, held: bool) -> (f32, Vec<ServerTick>) {
        let mut got = Vec::new();
        let end = Instant::now() + Duration::from_secs(20);
        while got.len() < ticks {
            let mut sensors = Sensors::default();
            if held {
                sensors.keys.insert("space".to_string());
            }
            server.send(ClientInput {
                sensors,
                events: Vec::new(),
                switches: Vec::new(),
                view: SeatView::default(),
                view_tick: None,
                reset_seat0_motor: false,
            });
            got.extend(server.ticks());
            assert!(Instant::now() < end, "the server stopped ticking");
            std::thread::sleep(Duration::from_millis(2));
        }
        // A tick where nothing moved carries no poses.
        let x = got
            .iter()
            .rev()
            .find_map(|t| t.poses.first())
            .map_or(f32::NAN, |p| p.transform.translation.x);
        (x, got)
    }

    /// A player's keys come in between steps and don't take away what only
    /// the server knows.
    #[test]
    fn input_leaves_the_machines_the_server_runs() {
        use blockloom_core::machine::sense::{MachineSense, View};
        let views = [("works".to_string(), View::default())].into();
        let known = MachineSense {
            views,
            near: Default::default(),
        };
        blockloom_core::sense::publish_machines(std::sync::Arc::new(known));
        let mut input = Sensors::default();
        input.keys.insert("e".into());
        take_input(input);
        blockloom_core::sense::read(|s| {
            assert!(s.keys.contains("e"));
            assert!(s.machines.views.contains_key("works"));
        });
        blockloom_core::sense::publish(Sensors::default());
    }

    #[test]
    fn a_suspended_phone_stops_queuing_ticks_until_resume_or_expiry() {
        let server = IntegratedServer::spawn(Mode::TwoD, 60.);
        let activity = server.activity.as_ref().unwrap();
        let wait = Duration::from_secs(10);
        let quiet = Duration::from_millis(100);
        let wait_for_sleep = || {
            let end = Instant::now() + wait;
            while server.from.recv_timeout(quiet).is_ok() {
                assert!(Instant::now() < end);
            }
            assert!(server.is_running());
        };
        server.from.recv_timeout(wait).unwrap();
        activity
            .send(Activity::Suspended(Some(Instant::now())))
            .unwrap();
        // One update to suspend, then one to expire the copied invite.
        server.from.recv_timeout(wait).unwrap();
        server.from.recv_timeout(wait).unwrap();
        wait_for_sleep();
        activity.send(Activity::Foreground).unwrap();
        server.from.recv_timeout(wait).unwrap();
        activity.send(Activity::Suspended(None)).unwrap();
        wait_for_sleep();
        drop(server);
    }

    #[test]
    fn flat_rooms_do_not_break_the_workers_input() {
        use blockloom_core::tilemap::{RoomSense, RoomSpec};
        let mut snapshot = Sensors::default();
        snapshot.keys.insert("d".into());
        snapshot.level.rooms.push(RoomSense {
            id: "hall".into(),
            name: "Hall".into(),
            bounds: RoomSpec::default().bounds([0.; 3], [1.; 3], true),
        });
        let input = ClientInput {
            sensors: seat_sensors(&snapshot),
            ..default()
        };
        let json = serde_json::to_string(&input).unwrap();
        let back: ClientInput = serde_json::from_str(&json).unwrap();
        assert!(back.sensors.keys.contains("d"));
        assert!(back.sensors.level.rooms.is_empty());
    }

    /// The web worker's path: the same game through JSON both ways.
    #[test]
    fn a_json_server_moves_an_actor_while_its_input_holds_the_key() {
        let project = walker(Mode::TwoD);
        let mut server = JsonServer::new(Mode::TwoD, project.world.fixed_rate, |_| {});
        assert!((server.rate() - 60.0).abs() < 1e-3, "{}", server.rate());
        let load = blockloom_protocol::encode(&EditorMessage::Load {
            project: Box::new(project),
            dir: None,
        });
        server.editor(&load).unwrap();
        server
            .editor(&blockloom_protocol::encode(&EditorMessage::Start))
            .unwrap();
        let run = |server: &mut JsonServer, ticks: usize, held: bool| {
            let mut sensors = Sensors::default();
            if held {
                sensors.keys.insert("space".to_string());
            }
            let input = ClientInput {
                sensors,
                events: Vec::new(),
                switches: Vec::new(),
                view: SeatView {
                    yaw: Some(0.5),
                    facing: Some((Some("Player".into()), 1.0)),
                },
                view_tick: None,
                reset_seat0_motor: false,
            };
            let mut got: Vec<ServerTick> = Vec::new();
            for _ in 0..ticks {
                server
                    .input(&serde_json::to_string(&input).unwrap())
                    .unwrap();
                let json = server.step().expect("the server is running");
                got.extend(
                    json.iter()
                        .map(|t| serde_json::from_str::<ServerTick>(t).unwrap()),
                );
            }
            got
        };
        let still = run(&mut server, 10, false);
        let moved = run(&mut server, 20, true);
        let x = |ticks: &[ServerTick]| {
            ticks
                .iter()
                .rev()
                .find_map(|t| t.poses.first())
                .map_or(f32::NAN, |p| p.transform.translation.x)
        };
        assert!(
            x(&moved) > x(&still) + 20.0,
            "{} -> {}",
            x(&still),
            x(&moved)
        );
        assert!(
            moved
                .iter()
                .flat_map(|t| &t.effects)
                .any(|e| matches!(e, Effect::Move { .. }))
        );
        assert!(server.input("{").is_err(), "bad input names itself");
    }

    #[test]
    fn a_delayed_camera_cannot_undo_a_portal_turn_or_swallow_button_edges() {
        use bevy::ecs::system::RunSystemOnce;
        use blockloom_core::input::ActionSense;
        let mut server = JsonServer::new(Mode::ThreeD, 60., |_| {});
        let view = |yaw| SeatView {
            yaw: Some(yaw),
            facing: Some((Some("Rider".into()), yaw)),
        };
        let world = server.server.app.world_mut();
        let mut seats = world.resource_mut::<SeatViews>();
        seats.0.insert(0, view(0.25));
        seats.0.insert(1, view(0.75));
        seats.transport("Other camera", |angle| angle - 1.);
        assert_eq!(seats.0[&0], view(0.25));
        seats.transport("Rider", |angle| angle + 1.);
        assert_eq!(seats.0[&1], view(0.75));
        world.resource_mut::<Link>().last_view_turn = 11;

        for (tick, held, expected) in [
            (Some(10), true, 1.25),
            (None, false, 1.25),
            (Some(11), true, 0.5),
            (Some(12), false, 0.5),
        ] {
            let mut input = ClientInput {
                view: view(0.5),
                view_tick: tick,
                ..default()
            };
            input.sensors.actions.insert(
                "Jump".into(),
                ActionSense {
                    pressed: held,
                    held,
                    released: !held,
                    ..default()
                },
            );
            server
                .input(&serde_json::to_string(&input).unwrap())
                .unwrap();
            let world = server.server.app.world_mut();
            world.run_system_once(receive).unwrap();
            assert_eq!(world.resource::<SeatViews>().0[&0], view(expected));
            assert_eq!(world.resource::<Link>().jump_held, held);
            blockloom_core::sense::read(|s| {
                let jump = &s.actions["Jump"];
                assert_eq!((jump.pressed, jump.released), (held, !held));
            });
        }
    }

    #[test]
    #[ignore = "requires BLOCKLOOM_PORTAL_FIXTURES from the portal_lab example"]
    fn portal_lab_rider_keeps_the_accepted_heading_until_the_camera_catches_up() {
        use blockloom_core::pack::GamePack;
        blockloom_core::init();
        let path = std::path::PathBuf::from(std::env::var_os("BLOCKLOOM_PORTAL_FIXTURES").expect(
            "Missing fixtures: run the portal_lab example and set BLOCKLOOM_PORTAL_FIXTURES",
        ))
        .join("rider/game.pack");
        let project = GamePack::read(&path).unwrap().project;
        let actor = project
            .actors
            .iter()
            .find(|a| a.name == "Rider")
            .unwrap()
            .id
            .clone();
        let mut server = JsonServer::new(Mode::ThreeD, 60., |_| {});
        for message in [
            EditorMessage::Load {
                project: Box::new(project),
                dir: None,
            },
            EditorMessage::Start,
        ] {
            server
                .editor(&blockloom_protocol::encode(&message))
                .unwrap();
        }
        for _ in 0..30 {
            server.step().unwrap();
        }
        let send = |server: &mut JsonServer, view_tick, yaw, launch| {
            let mut input = ClientInput {
                view: SeatView {
                    yaw: Some(yaw),
                    facing: Some((Some(actor.clone()), yaw)),
                },
                view_tick,
                ..default()
            };
            if launch {
                input.events.push(Event::Key("e".into()));
            }
            server
                .input(&serde_json::to_string(&input).unwrap())
                .unwrap();
            server
                .step()
                .unwrap()
                .iter()
                .map(|json| serde_json::from_str::<ServerTick>(json).unwrap())
                .collect::<Vec<_>>()
        };
        let mut seen = server.server.app.world().resource::<Link>().tick;
        let turn = (0..180)
            .find_map(|i| {
                let ticks = send(&mut server, Some(seen), 0., i == 0);
                for tick in ticks {
                    seen = tick.tick;
                    if tick.crossings.iter().any(|(id, _)| id == &actor) {
                        return Some(tick.tick);
                    }
                }
                None
            })
            .expect("rider never crossed");
        let target = -std::f32::consts::FRAC_PI_2;
        for (view_tick, input, expected) in [
            (Some(turn - 1), 0., target),
            (None, 0., target),
            (Some(turn), -1.2, -1.2),
        ] {
            send(&mut server, view_tick, input, false);
            let world = server.server.app.world();
            assert_eq!(world.resource::<Link>().last_view_turn, turn);
            let (yaw, facing) = world.resource::<SeatViews>().for_motor(0, &actor);
            for angle in [yaw, facing] {
                assert!(
                    (angle.unwrap() - expected).abs() < 0.0001,
                    "{angle:?} vs {expected}"
                );
            }
            let entity = world.non_send::<Engine>().entities[&actor];
            let direction = world.get::<PhysicsPose>(entity).unwrap().0.forward();
            assert!(
                direction.abs_diff_eq(Quat::from_rotation_y(expected) * Vec3::NEG_Z, 0.0001),
                "{direction:?} vs {expected}"
            );
        }
    }

    #[test]
    fn a_motor_follows_its_own_seats_view() {
        let mut views = SeatViews::default();
        views.0.insert(
            0,
            SeatView {
                yaw: Some(1.0),
                facing: Some((Some("Host".into()), 2.0)),
            },
        );
        views.0.insert(
            1,
            SeatView {
                yaw: Some(3.0),
                facing: Some((None, 0.5)),
            },
        );
        assert_eq!(views.for_motor(0, "Host"), (Some(1.0), Some(2.0)));
        // The host's camera turns its own body, not another of its motors.
        assert_eq!(views.for_motor(0, "Pet"), (Some(1.0), None));
        assert_eq!(views.for_motor(1, "Guest"), (Some(3.0), Some(0.5)));
        assert_eq!(views.for_motor(2, "Nobody"), (None, None));
    }

    #[test]
    fn the_server_moves_an_actor_only_while_its_client_holds_the_key() {
        let mut server = IntegratedServer::start(walker(Mode::TwoD), Mode::TwoD);
        let (still, _) = x_after(&mut server, 10, false);
        let (moved, ticks) = x_after(&mut server, 20, true);
        assert!(moved > still + 20.0, "{still} -> {moved}");
        assert!(
            ticks
                .iter()
                .flat_map(|t| &t.effects)
                .any(|e| matches!(e, Effect::Move { .. })),
            "the moves reach the client as effects"
        );
        let numbers: Vec<u64> = ticks.iter().map(|t| t.tick).collect();
        assert!(numbers.windows(2).all(|w| w[1] == w[0] + 1), "{numbers:?}");
        drop(server);
    }

    /// A run with world plugins plays in the drawing world, where their
    /// streaming hook runs; with the plugins gone it follows a server again.
    #[cfg(feature = "plugins")]
    #[test]
    fn a_run_with_world_plugins_plays_in_the_drawing_world() {
        use blockloom_plugin_api::loadout::{CodeRuntime, LinkedModule, LoadoutPlugin};
        let project = walker(Mode::ThreeD);
        let server = IntegratedServer::start(project.clone(), Mode::ThreeD);
        blockloom_core::value::register_blockloom_operators();
        let (editor, incoming) = channel();
        let mut engine = Engine::new(incoming, Mode::ThreeD);
        engine.project = project;
        let mut client = crate::simulation::headless(engine, Mode::ThreeD, false);
        client.add_systems(Update, crate::world::pump_editor);
        follow(&mut client, server);
        // `headless` pressed Play before the world followed: stop first.
        editor.send(EditorMessage::Stop).unwrap();
        client.update();
        let plugin = LoadoutPlugin {
            id: "com.example.world".into(),
            runtime: CodeRuntime::Linked(LinkedModule {
                plugin: "com.example.world".into(),
                hash: "0".into(),
                capabilities: Default::default(),
            }),
            hooks: vec![],
            blocks: vec![],
            preview: false,
            nodes: vec![],
        };
        let mut loadout = blockloom_plugin_api::loadout::Loadout::default();
        loadout.plugins.push(plugin);
        // The loadout and the green flag arrive together, as the editor sends them.
        editor.send(EditorMessage::Plugins { loadout }).unwrap();
        editor.send(EditorMessage::Start).unwrap();
        for _ in 0..4 {
            client.update();
        }
        assert!(!client.world().contains_resource::<Following>());
        let engine = client.world().non_send::<Engine>();
        assert!(engine.authority && engine.plugins_here && engine.running);
        assert!(!engine.start_server, "the run began here, not on a server");

        editor.send(EditorMessage::Stop).unwrap();
        editor
            .send(EditorMessage::Plugins {
                loadout: Default::default(),
            })
            .unwrap();
        for _ in 0..3 {
            client.update();
        }
        assert!(client.world().contains_resource::<Following>());
        let engine = client.world().non_send::<Engine>();
        assert!(!engine.authority && !engine.plugins_here);
    }

    /// What the server alone knows outlives what a client sends of its own.
    #[test]
    fn input_leaves_the_planets_and_the_star_system_as_they_were() {
        use blockloom_core::sense;
        let planets = std::sync::Arc::new(blockloom_core::planet::sense::PlanetSense::default());
        let system = std::sync::Arc::new(blockloom_core::celestial::sense::SystemSense::default());
        sense::publish_planets(planets.clone());
        sense::publish_system(system.clone());
        take_input(Sensors::default());
        sense::read(|s| {
            assert!(std::sync::Arc::ptr_eq(&s.planets, &planets));
            assert!(std::sync::Arc::ptr_eq(&s.system, &system));
        });
    }

    /// A client world built from the same document, running nothing itself:
    /// its actor stands where the server put it, and its key press is what
    /// moved it there.
    #[test]
    fn a_client_world_follows_the_server_it_sends_input_to() {
        let project = walker(Mode::TwoD);
        let server = IntegratedServer::start(project.clone(), Mode::TwoD);
        blockloom_core::value::register_blockloom_operators();
        let (_editor, incoming) = channel();
        let mut engine = Engine::new(incoming, Mode::TwoD);
        engine.project = project;
        let mut client = crate::simulation::headless(engine, Mode::TwoD, true);
        follow(&mut client, server);
        let x = |app: &mut App| {
            let mut q = app.world_mut().query::<(&ActorId, &Transform)>();
            q.iter(app.world()).next().map(|(_, t)| t.translation.x)
        };
        let end = Instant::now() + Duration::from_secs(20);
        let mut start = None;
        loop {
            let mut sensors = Sensors::default();
            sensors.keys.insert("space".to_string());
            blockloom_core::sense::publish(sensors);
            client.update();
            std::thread::sleep(Duration::from_millis(5));
            let now = x(&mut client);
            if client.world().resource::<Following>().last_tick > 0 {
                let first = *start.get_or_insert(now.unwrap());
                if now.unwrap() > first + 30.0 {
                    break;
                }
            }
            assert!(Instant::now() < end, "the client never moved: {now:?}");
        }
        // The client's own VM never ran a step.
        let engine = client.world().non_send::<Engine>();
        assert!(!engine.authority);
    }

    /// A walk takes longer than the client's next input, which must not make
    /// the server forget that it is under way.
    #[test]
    fn an_approach_lasts_until_it_arrives_while_input_comes_in() {
        let mut project = walker(Mode::TwoD);
        let mut post = Actor::blank("post", Mode::TwoD);
        post.id = "post".into();
        post.components.placement_mut().position = [150.0, 0.0, 0.0];
        project.actors.push(post);
        let verb = |name: &str, args: Vec<Value>| InstructionKind::Verb {
            verb: name.into(),
            args,
        };
        let arrived = [Value::text("arrived_at"), Value::text("post")];
        project.actors[0].graph.strands = vec![Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(verb(
                    "approach",
                    vec![
                        Value::text("post"),
                        Value::number(100.0),
                        Value::number(20.0),
                        Value::number(10.0),
                    ],
                )),
                Instruction::new(InstructionKind::If {
                    condition: Value::op(
                        Op::from_name(blockloom_core::verbs::OPERATOR),
                        arrived.to_vec(),
                    ),
                    body: vec![Instruction::new(InstructionKind::Move {
                        steps: Value::number(1000.0),
                    })]
                    .into(),
                }),
            ],
        )]
        .into_iter()
        .map(std::sync::Arc::new)
        .collect();
        let mut server = IntegratedServer::start(project, Mode::TwoD);
        let (x, _) = x_after(&mut server, 240, false);
        assert!(x > 900.0, "it stands at {x}");
    }

    /// A key the client saw go down starts the server's `when key pressed`
    /// strand once, and the client never runs it itself.
    #[test]
    fn a_key_the_client_saw_starts_the_servers_strand_once() {
        let mut project = walker(Mode::TwoD);
        project.actors[0].graph.strands = vec![Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenKeyPressed {
                    key: "space".into(),
                }),
                Instruction::new(InstructionKind::Move {
                    steps: Value::number(40.0),
                }),
            ],
        )]
        .into_iter()
        .map(std::sync::Arc::new)
        .collect();
        let server = IntegratedServer::start(project.clone(), Mode::TwoD);
        blockloom_core::value::register_blockloom_operators();
        let (_editor, incoming) = channel();
        let mut engine = Engine::new(incoming, Mode::TwoD);
        engine.project = project;
        let mut client = crate::simulation::headless(engine, Mode::TwoD, true);
        follow(&mut client, server);
        client
            .world_mut()
            .non_send_mut::<Engine>()
            .fire(Event::Key("space".into()));
        let x = |app: &mut App| {
            let mut q = app.world_mut().query::<(&ActorId, &Transform)>();
            q.iter(app.world())
                .next()
                .map_or(0.0, |(_, t)| t.translation.x)
        };
        let end = Instant::now() + Duration::from_secs(20);
        while x(&mut client) < 39.0 {
            client.update();
            std::thread::sleep(Duration::from_millis(5));
            assert!(Instant::now() < end, "the press never moved the actor");
        }
        for _ in 0..30 {
            client.update();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            (x(&mut client) - 40.0).abs() < 0.01,
            "moved once: {}",
            x(&mut client)
        );
    }

    fn switch_screen(name: &str) -> blockloom_core::ui_tree::UiScreen {
        use blockloom_core::ui::UiKind;
        use blockloom_core::ui_tree::{UiNode, UiScreen, Widget};
        let mut screen = UiScreen::default();
        let mut node = UiNode::default();
        node.name = name.into();
        node.widget = Widget::blank(UiKind::VerticalBox);
        screen.nodes.push(node);
        screen
    }

    /// The real Play topology: the simulation and its scene switch live on
    /// the integrated server, while the rendering client follows its ticks and
    /// must swap its own world and compose the incoming scene's interface.
    #[test]
    fn a_following_client_switches_scenes_for_none_and_fade() {
        use blockloom_core::ui_layers::{self, UiLayer};

        for transition in ["none", "fade"] {
            let dir = std::env::temp_dir().join(format!(
                "bloom-client-switch-{transition}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            ui_layers::write(
                &dir,
                "assets/ui/title.blockui",
                &switch_screen("title_root"),
            )
            .unwrap();
            ui_layers::write(
                &dir,
                "assets/ui/pause.blockui",
                &switch_screen("pause_root"),
            )
            .unwrap();

            blockloom_core::value::register_blockloom_operators();
            let mut project = Project::starter("client-switch", Mode::TwoD);
            project.scenes[0].name = "Title".into();
            project.scenes[0].world.screens = vec![UiLayer::new("assets/ui/title.blockui")];
            let arena = project.add_scene("Arena", Some(Mode::TwoD));
            project.scene_mut(&arena).unwrap().world.screens = vec![UiLayer {
                screen: "assets/ui/pause.blockui".into(),
                open: false,
                inputs: Default::default(),
                space: Default::default(),
            }];
            let title_id = project
                .scenes
                .iter()
                .find(|s| s.name == "Title")
                .unwrap()
                .id
                .clone();
            let mut title_flow = Actor::new(
                "TitleFlow",
                Visual::Rect {
                    color: "#FFFFFF".into(),
                    size: [1., 1.],
                },
            );
            title_flow.graph.push_strand(Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenMessage { name: "go".into() }),
                    Instruction::new(InstructionKind::SwitchScene {
                        scene: Value::text("Arena"),
                        transition: Value::text(transition),
                    }),
                ],
            ));
            let title_actor_id = title_flow.id.clone();
            project
                .scene_mut(&title_id)
                .unwrap()
                .actors
                .push(title_flow);
            let mut arena_flow = Actor::new(
                "ArenaFlow",
                Visual::Rect {
                    color: "#FFFFFF".into(),
                    size: [1., 1.],
                },
            );
            arena_flow.graph.push_strand(Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenSceneStarts),
                    Instruction::new(InstructionKind::OpenScreen {
                        screen: Value::text("pause"),
                    }),
                ],
            ));
            let arena_actor_id = arena_flow.id.clone();
            project.scene_mut(&arena).unwrap().actors.push(arena_flow);
            project.set_active_scene(&title_id).unwrap();

            let server = IntegratedServer::spawn(Mode::TwoD, project.world.fixed_rate);
            server.editor(EditorMessage::Load {
                project: Box::new(project.clone()),
                dir: Some(dir.to_string_lossy().into_owned()),
            });
            server.editor(EditorMessage::Start);

            let (_editor, incoming) = channel();
            let mut engine = Engine::new(incoming, Mode::TwoD);
            engine.project = project;
            engine.project_dir = Some(dir.clone());
            engine.vm.load(&engine.project);
            let mut client = crate::simulation::headless(engine, Mode::TwoD, true);
            client.add_systems(Update, crate::transition::drive_veil);
            client.add_systems(
                FixedUpdate,
                crate::overlay::apply_ui_effects
                    .in_set(crate::simulation::EffectReaders)
                    .after(SimStep::PluginFixed)
                    .before(SimStep::SavedData),
            );
            {
                let mut manager =
                    std::mem::take(&mut *client.world_mut().resource_mut::<crate::ui::UiManager>());
                let mut engine = client.world_mut().non_send_mut::<Engine>();
                crate::world::load_interface(&mut engine, &mut manager);
                client.world_mut().insert_resource(manager);
            }
            follow(&mut client, server);
            for _ in 0..3 {
                client.update();
            }
            client
                .world_mut()
                .non_send_mut::<Engine>()
                .fire(Event::Message("go".into()));

            let deadline = Instant::now() + Duration::from_secs(15);
            let mut switched = false;
            for _ in 0..1500 {
                client.update();
                std::thread::sleep(Duration::from_millis(3));
                let engine = client.world().non_send::<Engine>();
                let manager = client.world().resource::<crate::ui::UiManager>();
                if engine.project.active_scene().name == "Arena"
                    && !engine.veil.running()
                    && manager.get("pause_root").is_some()
                {
                    switched = true;
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "{transition}: switch never reached the client"
                );
            }
            assert!(switched, "{transition}: switch never completed");
            let engine = client.world().non_send::<Engine>();
            let manager = client.world().resource::<crate::ui::UiManager>();
            assert!(
                manager.get("title_root").is_none(),
                "{transition}: old screen lingered"
            );
            assert_eq!(
                manager.screen_states(),
                vec![("assets/ui/pause.blockui".to_string(), true)],
                "{transition}: incoming scene-start effects hit the wrong screens"
            );
            assert!(
                engine
                    .interface
                    .widgets
                    .iter()
                    .any(|w| w.element.id == "pause_root"),
                "{transition}: engine.interface stayed on the old scene"
            );
            assert!(engine.entities.contains_key(&arena_actor_id));
            assert!(!engine.entities.contains_key(&title_actor_id));
            drop(client);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[cfg(feature = "workbench")]
    mod workbench_seat_tests {
        use super::*;
        use blockloom_core::input::{InputAction, InputBinding, MouseButton as Mb};
        use blockloom_core::workbench::{WorkbenchMode, WorkbenchSettings};

        #[derive(Clone, Default)]
        struct Tap(std::sync::Arc<std::sync::Mutex<Vec<ClientInput>>>);

        impl ServerLink for Tap {
            fn ticks(&mut self) -> Vec<ServerTick> {
                Vec::new()
            }
            fn send(&mut self, input: ClientInput) {
                self.0.lock().unwrap().push(input);
            }
            fn editor(&mut self, _: EditorMessage) {}
            fn is_running(&self) -> bool {
                true
            }
        }

        fn two_seat_app() -> (App, Tap, Entity, Entity) {
            let mut project = Project::starter("Seats", Mode::TwoD);
            project.workbench = WorkbenchSettings {
                mode: WorkbenchMode::FixedBrush,
                ..Default::default()
            };
            let pad = |b: &str| InputBinding::GamepadButton { button: b.into() };
            let mut p1 = InputAction::new(
                "Fire",
                vec![pad("south"), InputBinding::Mouse { button: Mb::Left }],
            );
            p1.player = 0;
            let mut p2 = InputAction::new("Fire2", vec![pad("south")]);
            p2.player = 2;
            project.settings.input.actions = vec![p1, p2];
            let (_tx, rx) = channel();
            let mut engine = Engine::new(rx, Mode::TwoD);
            engine.project = project.clone();
            engine.running = true;
            engine.window_focused = true;
            engine.authority = false;
            let tap = Tap::default();
            let mut app = App::new();
            app.insert_resource(Time::<()>::default());
            app.insert_resource(Time::<Real>::default());
            app.insert_resource(crate::engine::Dimension(Mode::TwoD));
            app.init_resource::<ButtonInput<KeyCode>>();
            app.init_resource::<ButtonInput<MouseButton>>();
            app.add_message::<bevy::input::mouse::MouseMotion>();
            app.add_message::<bevy::window::WindowFocused>();
            app.init_resource::<crate::ui::UiManager>();
            app.init_resource::<crate::sound::SoundState>();
            app.init_resource::<bevy::input::touch::Touches>();
            app.init_resource::<crate::player_camera::BodyFacing>();
            app.init_resource::<LinkRequest>();
            let mut wb = crate::workbench::WorkbenchHost::default();
            wb.sync_from_project(&project, 1);
            app.insert_resource(wb);
            app.insert_resource(Following::new(Box::new(tap.clone())));
            crate::engine::InsertEngine::insert_engine(&mut app, engine);
            app.world_mut()
                .spawn((Window::default(), bevy::window::PrimaryWindow));
            let a = app.world_mut().spawn(Gamepad::default()).id();
            let b = app.world_mut().spawn(Gamepad::default()).id();
            app.add_systems(Update, crate::world::publish_sensors);
            app.add_systems(Last, send_input);
            // This fixture injects buttons directly, without Bevy's per-frame input reset.
            app.add_systems(Last, clear_edges.after(send_input));
            (app, tap, a, b)
        }

        fn clear_edges(
            mut keys: ResMut<ButtonInput<KeyCode>>,
            mut mouse: ResMut<ButtonInput<MouseButton>>,
            mut pads: Query<&mut Gamepad>,
        ) {
            keys.clear();
            mouse.clear();
            for mut pad in &mut pads {
                pad.digital_mut().clear();
            }
        }

        #[test]
        fn short_mouse_and_gamepad_taps_reach_the_right_seat() {
            let (mut app, tap, _, b) = two_seat_app();
            app.update();
            let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
            mouse.press(MouseButton::Left);
            mouse.release(MouseButton::Left);
            app.update();
            let last = tap.0.lock().unwrap().last().unwrap().clone();
            assert!(last.sensors.actions["Fire"].pressed);
            assert!(!last.sensors.mouse_down);
            assert!(!last.sensors.actions["Fire2"].held);
            app.update();
            assert!(tap.0.lock().unwrap().last().unwrap().sensors.actions["Fire"].released);

            app.world_mut()
                .resource_mut::<crate::workbench::WorkbenchHost>()
                .enter_create("workspace", &Default::default(), &Default::default());
            app.update();
            let mut pad = app.world_mut().get_mut::<Gamepad>(b).unwrap();
            pad.digital_mut().press(GamepadButton::South);
            pad.digital_mut().release(GamepadButton::South);
            app.update();
            let last = tap.0.lock().unwrap().last().unwrap().clone();
            assert!(last.sensors.actions["Fire2"].pressed);
            assert!(!last.sensors.actions["Fire"].held);
            assert!(last.sensors.gamepad_buttons.is_empty());
            app.update();
            assert!(tap.0.lock().unwrap().last().unwrap().sensors.actions["Fire2"].released);
        }

        #[test]
        fn player_two_reaches_server_and_fires_events_while_player_one_is_in_create() {
            let (mut app, tap, _, b) = two_seat_app();
            app.update();
            app.world_mut()
                .get_mut::<Gamepad>(b)
                .unwrap()
                .digital_mut()
                .press(GamepadButton::South);
            app.update();
            assert!(tap.0.lock().unwrap().last().unwrap().sensors.actions["Fire2"].held);

            app.world_mut()
                .resource_mut::<crate::workbench::WorkbenchHost>()
                .enter_create("workspace", &Default::default(), &Default::default());
            app.update();
            app.update();
            let last = tap.0.lock().unwrap().last().unwrap().clone();
            assert!(last.sensors.actions["Fire2"].held, "P2 held reaches server");
            assert!(!last.sensors.actions["Fire"].held, "P1 remains fenced");

            // Release and re-press P2 while P1 is still in Create -> P2 event must still fire!
            app.world_mut()
                .get_mut::<Gamepad>(b)
                .unwrap()
                .digital_mut()
                .release(GamepadButton::South);
            app.update();
            app.world_mut()
                .get_mut::<Gamepad>(b)
                .unwrap()
                .digital_mut()
                .press(GamepadButton::South);
            app.update();
            let events = format!("{:?}", tap.0.lock().unwrap().last().unwrap().events);
            assert!(
                events.to_lowercase().contains("fire2"),
                "P2 action event must still fire while P1 is in Create: {events}"
            );
        }

        #[test]
        fn mouse_pressed_in_create_stays_fenced_on_exit_and_motor_reset_syncs_to_server() {
            let (mut app, tap, _, _) = two_seat_app();
            app.update();
            app.world_mut()
                .resource_mut::<crate::workbench::WorkbenchHost>()
                .enter_create("workspace", &Default::default(), &Default::default());
            app.update();
            assert!(
                tap.0.lock().unwrap().last().unwrap().reset_seat0_motor,
                "enter_create signals server motor boundary reset (H3)"
            );
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .press(MouseButton::Left);
            app.update();
            app.world_mut()
                .resource_mut::<crate::workbench::WorkbenchHost>()
                .leave_create(&Default::default());
            app.update();
            let last = tap.0.lock().unwrap().last().unwrap().clone();
            assert!(
                !last.sensors.actions["Fire"].pressed,
                "H4: no false press on exit"
            );
            assert!(
                !last.sensors.mouse_down,
                "H4: raw mouse_down stays fenced until release"
            );
            assert!(last.events.is_empty(), "no Fire event leaked on exit");
        }

        #[test]
        fn player_one_does_not_get_false_press_on_exit_when_player_two_holds_button() {
            let (mut app, tap, _, b) = two_seat_app();
            app.update();
            app.world_mut()
                .resource_mut::<crate::workbench::WorkbenchHost>()
                .enter_create("workspace", &Default::default(), &Default::default());
            app.update();
            // Player 2 presses South while Player 1 is in Create.
            app.world_mut()
                .get_mut::<Gamepad>(b)
                .unwrap()
                .digital_mut()
                .press(GamepadButton::South);
            app.update();
            assert!(tap.0.lock().unwrap().last().unwrap().sensors.actions["Fire2"].held);
            assert!(!tap.0.lock().unwrap().last().unwrap().sensors.actions["Fire"].held);

            // Player 1 exits Create while Player 2 still holds South:
            // P1's merged `Fire` must NOT synthesize a false press, while P2 stays held.
            app.world_mut()
                .resource_mut::<crate::workbench::WorkbenchHost>()
                .leave_create(&Default::default());
            app.update();
            let last = tap.0.lock().unwrap().last().unwrap().clone();
            assert!(
                !last.sensors.actions["Fire"].pressed && !last.sensors.actions["Fire"].held,
                "Player 1 must not get a false press from Player 2's held pad button on exit"
            );
            assert!(
                last.sensors.actions["Fire2"].held,
                "Player 2 keeps holding Fire2 uninterrupted"
            );
        }
    }
}

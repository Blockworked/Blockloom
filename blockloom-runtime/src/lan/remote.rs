//! A LAN host as a guest's server: the guest runs the game's own world as a
//! client, fed by the host's effects and snapshots, and sends its seat's
//! actions back.

#[cfg(test)]
mod creatures;
#[cfg(test)]
mod headsets;
#[cfg(test)]
mod input_gap;
#[cfg(test)]
mod living;
#[cfg(test)]
mod machines;
mod motion;
#[cfg(test)]
mod oracle;
#[cfg(test)]
mod planets;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use oracle::desktop::{now as probe_time, observe_editor};

use crate::server::{
    ActorPose, ClientInput, SeatAck, SeatView, ServerLink, ServerTick, roster::RecentEffects,
};
use bevy::prelude::*;
use blockloom_net::ClientOptions;
use blockloom_net::game::{ActionInput, InputSample, Invite, LanClient, ViewInput};
use blockloom_protocol::EditorMessage;
use std::collections::BTreeMap;
#[cfg(not(target_os = "android"))]
use std::sync::OnceLock;

/// The host this process joins instead of running its own server.
pub struct JoinTarget {
    pub invite: String,
    pub trusted: String,
}

/// A playable join always checks the local game. Only a viewer can use a hash alone.
#[cfg(not(target_os = "android"))]
pub fn launch(args: &[String]) -> Result<Option<crate::player::Launch>, String> {
    use crate::player::Launch;
    let flag = |name: &str| -> Result<Option<&String>, String> {
        args.iter()
            .position(|a| a == name)
            .map(|i| {
                args.get(i + 1)
                    .filter(|s| !s.starts_with("--"))
                    .ok_or_else(|| format!("Missing value: supply an argument for {name}"))
            })
            .transpose()
    };
    let invite = match (flag("--join")?, flag("--join-file")?) {
        (None, Some(path)) => blockloom_core::multiplayer::read_code(std::path::Path::new(path))?,
        (Some(invite), None) => invite.trim().to_string(),
        _ => return Err("Choose one invite: pass --join-file or --join".into()),
    };
    let trusted = flag("--trusted-build")?;
    let game = flag("--game")?
        .map(std::path::PathBuf::from)
        .or_else(blockloom_core::pack::beside_exe);
    if args.iter().any(|a| a == "--spectate") || game.is_none() {
        super::guest::run(
            &invite,
            trusted.ok_or(
                "Missing spectator hash: pass --trusted-build or supply a game with --game",
            )?,
            game.as_deref(),
        )?;
        return Ok(None);
    }
    let path = game.unwrap();
    let mut launch =
        Launch::from_args(["--play".into(), path.to_string_lossy().into_owned()].into_iter());
    let Launch::Player { pack, .. } = &mut launch else {
        return Err("No local game: check --game".into());
    };
    pack.project.active_scene = pack.project.boot_scene_id();
    let target = target_for(&pack.project, invite, trusted.map(String::as_str))?;
    set_join(target);
    Ok(Some(launch))
}

#[cfg(not(target_os = "android"))]
fn target_for(
    project: &blockloom_core::project::Project,
    invite: String,
    trusted: Option<&str>,
) -> Result<JoinTarget, String> {
    if !project.multiplayer.enabled {
        return Err("Multiplayer is disabled: install a game with multiplayer enabled".into());
    }
    let local = super::content_hash(project);
    if Invite::decode(&invite)?.build != local
        || trusted
            .map(decode_hash)
            .transpose()?
            .is_some_and(|expected| expected != local)
    {
        return Err("Game versions differ: install the same game as the host".into());
    }
    Ok(JoinTarget {
        invite,
        trusted: local.iter().map(|byte| format!("{byte:02x}")).collect(),
    })
}

#[cfg(not(target_os = "android"))]
static JOIN: OnceLock<JoinTarget> = OnceLock::new();

/// Makes this process's world a client of the host `invite` names.
#[cfg(not(target_os = "android"))]
pub fn set_join(target: JoinTarget) {
    let _ = JOIN.set(target);
}

#[cfg(not(target_os = "android"))]
pub fn join_target() -> Option<&'static JoinTarget> {
    JOIN.get()
}

pub struct RemoteServer {
    client: LanClient,
    #[cfg(feature = "plugins")]
    plugins: crate::plugins::replica::Cursor,
    motion: motion::Motion,
    failed: Option<String>,
    seen: u64,
    epoch: Option<u64>,
    recent: RecentEffects,
    /// This world's fixed ticks of input sent, numbered from 1.
    input_tick: u64,
    /// The epoch and host tick of the newest headset poses taken.
    headsets: (u64, u64),
    /// Polls since then.
    silence: u32,
    /// This world has said it has a headset on.
    worn: bool,
    /// The last held list taken.
    held: Vec<u8>,
    planets: crate::planet::share::Received,
}

/// Polls without a word of any headset after which nobody has one on.
const NOBODY: u32 = 30;

impl RemoteServer {
    pub fn connect(target: &JoinTarget) -> Result<Self, String> {
        Self::connect_with(target, ClientOptions::default())
    }

    /// Joins with transport options of its own, such as a test's impairment.
    pub fn connect_with(target: &JoinTarget, options: ClientOptions) -> Result<Self, String> {
        let invite = Invite::decode(&target.invite)?;
        let trusted = decode_hash(&target.trusted)?;
        let client = LanClient::connect(invite, trusted, options)?;
        Ok(Self {
            client,
            #[cfg(feature = "plugins")]
            plugins: Default::default(),
            motion: Default::default(),
            failed: None,
            seen: 0,
            epoch: None,
            recent: Default::default(),
            input_tick: 0,
            headsets: (0, 0),
            silence: 0,
            worn: false,
            held: Vec::new(),
            planets: Default::default(),
        })
    }
}

impl RemoteServer {
    /// The guest tick of this world's input the host had applied in the
    /// newest snapshot, 0 before any.
    #[cfg(test)]
    pub fn acknowledged(&self) -> u64 {
        let seat = self.client.seat().unwrap_or(0);
        self.client
            .state()
            .and_then(|state| state.seats.get(&seat))
            .map_or(0, |s| s.input_tick)
    }

    /// This world's newest tick of input sent.
    #[cfg(test)]
    pub fn input_tick(&self) -> u64 {
        self.input_tick
    }
}

fn decode_hash(text: &str) -> Result<[u8; 32], String> {
    let text = text.trim();
    if text.len() != 64 || !text.is_ascii() {
        return Err("The trusted build hash must be 64 hex digits".into());
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)
            .map_err(|_| "The trusted build hash must be 64 hex digits")?;
    }
    Ok(out)
}

/// A guest's own actions by base name: player 1's, which its devices drive.
/// The host feeds them in as its seat's copies.
pub fn own_actions(sensors: &blockloom_core::sense::Sensors) -> BTreeMap<String, ActionInput> {
    sensors
        .actions
        .iter()
        .filter(|(name, _)| !blockloom_core::multiplayer::players::is_player_copy(name))
        .take(blockloom_net::game::MAX_INPUTS)
        .filter(|(name, _)| !name.is_empty() && name.len() <= blockloom_net::game::MAX_INPUT_NAME)
        .map(|(name, a)| {
            let clamp = |v: f32| {
                if v.is_finite() {
                    v.clamp(
                        -blockloom_net::game::MAX_INPUT_VALUE,
                        blockloom_net::game::MAX_INPUT_VALUE,
                    )
                } else {
                    0.0
                }
            };
            (
                name.clone(),
                ActionInput {
                    held: a.held,
                    value: clamp(a.value),
                    vector: [clamp(a.vector[0]), clamp(a.vector[1])],
                },
            )
        })
        .collect()
}

fn pose_of(state: &blockloom_net::game::ActorState) -> ActorPose {
    ActorPose {
        id: state.id.clone(),
        transform: motion::transform(&state.pose),
        visible: state.visible,
    }
}

impl Drop for RemoteServer {
    fn drop(&mut self) {
        self.client.leave();
    }
}

impl RemoteServer {
    /// What the host last said of the players' headsets, as a tick of its own.
    fn headset_tick(&mut self) -> Option<ServerTick> {
        let own = self.client.seat()?;
        let mut newest = Vec::new();
        for batch in self.client.headsets() {
            let at = (batch.epoch, batch.tick);
            if Some(batch.epoch) != self.epoch || at < self.headsets {
                continue;
            }
            if at > self.headsets {
                newest.clear();
            }
            self.headsets = at;
            newest.extend(&batch.seats);
        }
        if newest.is_empty() {
            self.silence = self.silence.saturating_add(1);
            return (self.silence == NOBODY).then(|| ServerTick {
                tick: self.headsets.1,
                seen: Some(Vec::new()),
                vr: Some(Default::default()),
                ..Default::default()
            });
        }
        self.silence = 0;
        let tick = self.headsets.1;
        let mut seen = Vec::new();
        let mut vr = None;
        for (seat, bytes) in newest {
            let Some((stand, them)) = super::headset::decode_player(*seat, tick, bytes) else {
                continue;
            };
            if *seat == own {
                vr = stand;
            }
            seen.push(them);
        }
        Some(ServerTick {
            tick,
            seen: Some(seen),
            vr,
            ..Default::default()
        })
    }
}

impl ServerLink for RemoteServer {
    fn snapshot(&self) -> Option<&blockloom_net::game::Snapshot> {
        self.client.state()
    }

    #[cfg(feature = "plugins")]
    fn sync_plugins(&mut self, engine: &mut crate::engine::Engine) {
        if self.failed.is_none()
            && let Some(state) = self.client.state()
            && let Err(why) = self.plugins.receive(engine, state, self.client.sequence())
        {
            self.failed = Some(format!("Cannot follow the LAN world's plugins: {why}"));
        }
    }

    fn ticks(&mut self) -> Vec<ServerTick> {
        if self.failed.is_some() {
            return Vec::new();
        }
        if let Err(error) = self.client.poll() {
            self.failed = Some(format!("Lost the game host: {error}"));
            return Vec::new();
        }
        let mut ticks = Vec::new();
        // Swap the interface before applying any of the new room's effects.
        // A coalesced snapshot can lag those effects and omit its roster.
        if let Some(state) = self.client.state()
            && self.epoch != Some(state.epoch)
        {
            self.epoch = Some(state.epoch);
            self.recent = Default::default();
            self.silence = 0;
            self.headsets = (state.epoch, 0);
            self.held.clear();
            ticks.push(ServerTick {
                scene: Some(state.scene.clone()),
                seen: Some(Vec::new()),
                held: Some(Default::default()),
                vr: Some(Default::default()),
                tick: state.tick,
                ..Default::default()
            });
        }
        for (tick, bytes) in self.client.take_effects() {
            match serde_json::from_slice::<Vec<blockloom_core::vm::Effect>>(&bytes) {
                Ok(mut effects) => {
                    effects.retain(crate::server::for_guests);
                    self.recent.remember(tick, &effects);
                    ticks.push(ServerTick {
                        tick,
                        effects,
                        ..Default::default()
                    })
                }
                Err(error) => {
                    let message = format!(
                        "The host sent effects this build can't read: {error}: run the same build as the host"
                    );
                    self.failed = Some(message);
                    return Vec::new();
                }
            }
        }
        ticks.extend(self.headset_tick());
        if let Some(state) = self.client.state() {
            let changed = self.client.sequence() != self.seen;
            self.motion.advance(state, changed, self.client.poses());
            if !changed {
                return ticks;
            }
            self.seen = self.client.sequence();
            let mut poses: Vec<ActorPose> = state.actors.values().map(pose_of).collect();
            poses.sort_by(|a, b| a.id.cmp(&b.id));
            let roster = match self.recent.read(state) {
                Ok(roster) => roster,
                Err(error) => {
                    self.failed = Some(format!(
                        "Invalid actor roster ({error}): check that both players use the same build."
                    ));
                    return Vec::new();
                }
            };
            let planets = match self.planets.read(state) {
                Ok(planets) => planets,
                Err(error) => {
                    self.failed = Some(error);
                    return Vec::new();
                }
            };
            let held = (state.held != self.held).then(|| {
                self.held.clone_from(&state.held);
                serde_json::from_slice(&state.held).unwrap_or_default()
            });
            let seat = self.client.seat().map(|seat| {
                let mut ack = SeatAck {
                    epoch: state.epoch,
                    ..Default::default()
                };
                if let Some(own) = state.seats.get(&seat)
                    && let Some(actor) = state.actors.get(&own.actor)
                {
                    ack.input_tick = own.input_tick;
                    ack.actor = own.actor.clone();
                    ack.reset_tick = actor.reset_tick;
                    ack.motor = own.motor.clone();
                }
                ack
            });
            ticks.push(ServerTick {
                #[cfg(test)]
                sequence: self.seen,
                tick: state.tick,
                effects: Vec::new(),
                poses,
                roster,
                seat,
                held,
                planets,
                ..Default::default()
            });
        }
        ticks
    }

    #[cfg(test)]
    fn pose_ticks(&self, actor: &str) -> Vec<u64> {
        self.client
            .poses()
            .iter()
            .filter(|batch| batch.actors.iter().any(|a| a.id == actor))
            .map(|batch| batch.tick)
            .collect()
    }

    fn remote_pose(&self, actor: &str, dt: f32) -> Option<Transform> {
        self.motion.pose(actor, dt)
    }

    fn playback(&self) -> Option<(u64, f64)> {
        Some((self.client.state()?.tick, self.motion.draw))
    }

    fn support_reset(&self, actor: &str) -> Option<u64> {
        let reset = self.client.state()?.actors.get(actor)?.reset_tick;
        (self.motion.reset_tick(actor)? == reset).then_some(reset)
    }

    fn remote_reset(&self, actor: &str) -> bool {
        self.motion.snapped(actor)
    }

    /// The host gets this world's input tick by tick, from `sample_tick`.
    fn send(&mut self, _: ClientInput) {}

    fn sample_tick(
        &mut self,
        sensors: &blockloom_core::sense::Sensors,
        view: &SeatView,
    ) -> Option<u64> {
        if self.failed.is_some() || self.client.seat().is_none() {
            return None;
        }
        self.input_tick += 1;
        // Once more after taking it off, which says so.
        let vr = &sensors.vr;
        let headset = if vr.on || self.worn {
            super::headset::encode(vr)
        } else {
            Vec::new()
        };
        self.worn |= vr.on;
        let sample = InputSample {
            headset,
            actions: own_actions(sensors),
            view: ViewInput {
                yaw: view.yaw,
                facing: view.facing.as_ref().map(|(_, yaw)| *yaw),
            },
        };
        if let Err(error) = self.client.send_input(self.input_tick, sample) {
            self.failed = Some(error);
            return None;
        }
        Some(self.input_tick)
    }

    fn editor(&mut self, _: EditorMessage) {}

    fn is_running(&self) -> bool {
        self.failed.is_none()
    }

    fn seat(&self) -> u8 {
        self.client.seat().unwrap_or(0)
    }
    fn joining(&self) -> bool {
        self.client.seat().is_none()
    }

    fn remote(&self) -> bool {
        true
    }

    fn failure(&self) -> Option<String> {
        self.failed.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(target_os = "android"))]
    fn local_play_cannot_trust_an_invite_over_the_installed_pack() {
        let mut project =
            blockloom_core::project::Project::starter("local", blockloom_core::scene::Mode::TwoD);
        project.multiplayer.enabled = true;
        let hash = crate::lan::content_hash(&project)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let invite = format!(
            "blockloom-lan/1|127.0.0.1:7777|{}|{}|{hash}",
            "01".repeat(32),
            "02".repeat(32)
        );
        assert!(target_for(&project, invite.clone(), None).is_ok());
        assert!(target_for(&project, invite.clone(), Some(&"00".repeat(32))).is_err());
        project.name.push('!');
        assert!(target_for(&project, invite, Some(&hash)).is_err());
    }

    #[test]
    fn a_guest_sends_only_its_own_actions_and_clamps_them() {
        let mut sensors = blockloom_core::sense::Sensors::default();
        let action = |held, value| blockloom_core::input::ActionSense {
            held,
            value,
            ..Default::default()
        };
        sensors.actions.insert("Jump".into(), action(true, 1.0));
        sensors.actions.insert("Jump P2".into(), action(true, 1.0));
        sensors
            .actions
            .insert("Look".into(), action(false, f32::NAN));
        let got = own_actions(&sensors);
        assert_eq!(got.len(), 2);
        assert!(got["Jump"].held);
        assert_eq!(got["Look"].value, 0.0);
        assert!(!got.contains_key("Jump P2"));
        assert!(decode_hash("zz").is_err());
        assert_eq!(decode_hash(&"ab".repeat(32)).unwrap(), [0xab; 32]);
    }

    /// A host's server with LAN open and a guest's world following it: the
    /// guest holds its own `Go`, the host sees seat 1's `Go P2`, and the
    /// guest's copy of the actor moves where the host moved it.
    #[test]
    fn a_guest_world_plays_through_the_host() {
        use crate::engine::{ActorId, Engine};
        use blockloom_core::blocks::{Instruction, InstructionKind, Strand};
        use blockloom_core::input::{InputAction, InputBinding};
        use blockloom_core::project::{Actor, Project};
        use blockloom_core::scene::{Mode, Visual};
        use blockloom_core::value::{Op, Value};
        use std::time::{Duration, Instant};

        let mut actor = Actor::new(
            "Player 2",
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
                        condition: Value::op(
                            Op::from_name("ActionDown"),
                            vec![Value::text("Go P2")],
                        ),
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
        let mut project = Project::starter("lan", Mode::TwoD);
        project.actors = vec![actor];
        project.multiplayer.enabled = true;
        let go = InputAction::new("Go", vec![InputBinding::key("g")]);
        let copy = {
            let mut c = go.clone();
            c.name = "Go P2".into();
            c.player = 1;
            c.bindings.clear();
            c
        };
        project.settings.input.actions = vec![go, copy];

        let (mut host, remote) = host_with_lan(&project);
        let end = Instant::now() + Duration::from_secs(20);
        let (_e, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::TwoD);
        engine.project = project;
        let mut guest = crate::simulation::headless(engine, Mode::TwoD, true);
        crate::server::follow(&mut guest, remote);
        let x = |app: &mut App| {
            let mut q = app.world_mut().query::<(&ActorId, &Transform)>();
            q.iter(app.world())
                .next()
                .map_or(0.0, |(_, t)| t.translation.x)
        };
        loop {
            let mut sensors = blockloom_core::sense::Sensors::default();
            sensors.actions.insert(
                "Go".into(),
                blockloom_core::input::ActionSense {
                    held: true,
                    value: 1.0,
                    ..Default::default()
                },
            );
            blockloom_core::sense::publish(sensors);
            guest.update();
            host.update();
            std::thread::sleep(Duration::from_millis(2));
            if x(&mut guest) > 30.0 {
                break;
            }
            assert!(
                Instant::now() < end,
                "the guest's actor never moved: {}",
                x(&mut guest)
            );
        }
        assert!(x(&mut host) > 30.0, "the host moved it first");
        assert_eq!(
            crate::lan::guest_players(host.world().non_send::<Engine>()),
            vec![2]
        );
    }

    /// A host's server running `project` with LAN open, and a guest link to it.
    fn host_with_lan(project: &blockloom_core::project::Project) -> (App, RemoteServer) {
        let (host, _, target) = open_host(project);
        (host, RemoteServer::connect(&target).unwrap())
    }

    /// A host's server running `project` with LAN open, its editor's side,
    /// and what joins it.
    fn open_host(
        project: &blockloom_core::project::Project,
    ) -> (App, std::sync::mpsc::Sender<EditorMessage>, JoinTarget) {
        open_host_with(project, Default::default())
    }

    pub(super) fn open_host_with(
        project: &blockloom_core::project::Project,
        impairment: blockloom_net::Impairment,
    ) -> (App, std::sync::mpsc::Sender<EditorMessage>, JoinTarget) {
        open_host_mode(project, impairment, false, None)
    }

    /// The same, for a game whose files are in `dir`.
    pub(super) fn open_host_in(
        project: &blockloom_core::project::Project,
        dir: &std::path::Path,
    ) -> (App, std::sync::mpsc::Sender<EditorMessage>, JoinTarget) {
        let dir = dir.to_string_lossy().into_owned();
        open_host_mode(project, Default::default(), false, Some(dir))
    }

    fn open_host_mode(
        project: &blockloom_core::project::Project,
        impairment: blockloom_net::Impairment,
        dedicated: bool,
        dir: Option<String>,
    ) -> (App, std::sync::mpsc::Sender<EditorMessage>, JoinTarget) {
        use crate::engine::Engine;
        use std::time::{Duration, Instant};
        blockloom_core::value::register_blockloom_operators();
        let (editor, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, project.world.mode);
        engine.lan.dedicated = dedicated.then_some(false);
        let mut host = crate::simulation::headless_server(engine, project.world.mode, 60.0, |_| {});
        editor
            .send(EditorMessage::Load {
                project: Box::new(project.clone()),
                dir,
            })
            .unwrap();
        editor.send(EditorMessage::Start).unwrap();
        host.update();
        host.update();
        host.world_mut().non_send_mut::<Engine>().lan.impairment = impairment;
        editor
            .send(EditorMessage::OpenLan {
                bind: "127.0.0.1:0".into(),
                max_guests: 2,
            })
            .unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        let invite = loop {
            host.update();
            let status = crate::lan::status(host.world().non_send::<Engine>());
            if let Some(invite) = status.invite {
                break invite;
            }
            assert!(Instant::now() < end, "LAN never opened: {:?}", status.error);
        };
        let trusted = invite.rsplit('|').next().unwrap().to_string();
        // Keep the editor's side open for the host's lifetime.
        let keep = editor.clone();
        std::mem::forget(editor);
        (host, keep, JoinTarget { invite, trusted })
    }

    /// A host on a thread of its own, as on another machine: core keeps
    /// motors per thread, and a guest predicting its player must not move
    /// the host's copy. Stops when dropped.
    pub(super) struct HostThread {
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Drop for HostThread {
        fn drop(&mut self) {
            self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    pub(super) fn host_thread(
        project: &blockloom_core::project::Project,
    ) -> (HostThread, JoinTarget) {
        host_playing(project, Some(Default::default()))
    }

    /// No local input device means a dedicated host with seat zero free.
    pub(super) fn host_playing(
        project: &blockloom_core::project::Project,
        sensors: Option<blockloom_core::sense::Sensors>,
    ) -> (HostThread, JoinTarget) {
        let project = project.clone();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let running = stop.clone();
        let thread = std::thread::spawn(move || {
            let (mut host, _editor, target) =
                open_host_mode(&project, Default::default(), sensors.is_none(), None);
            let sensors = sensors.unwrap_or_default();
            tx.send(target).unwrap();
            while !running.load(std::sync::atomic::Ordering::Relaxed) {
                blockloom_core::sense::publish(sensors.clone());
                host.update();
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        });
        let target = rx.recv().expect("the host thread opened LAN");
        (
            HostThread {
                stop,
                thread: Some(thread),
            },
            target,
        )
    }

    /// A world playing its own game joins a host mid-run, follows it, and
    /// comes back to its own game when the host closes LAN.
    #[test]
    fn a_running_game_joins_a_host_and_comes_back() {
        use crate::engine::Engine;
        use crate::server::{Following, LinkChange, LinkRequest};
        use blockloom_core::project::{Actor, Project};
        use blockloom_core::scene::{Mode, Visual};
        use std::time::{Duration, Instant};

        let mut project = Project::starter("drop-in", Mode::TwoD);
        project.actors = vec![Actor::new(
            "Box",
            Visual::Rect {
                color: "#FFFFFF".to_string(),
                size: [10.0, 10.0],
            },
        )];
        project.multiplayer.enabled = true;
        let (mut host, host_editor, target) = open_host(&project);

        // The guest plays its own copy of the same game first.
        let (editor, incoming) = std::sync::mpsc::channel();
        let mut guest = crate::simulation::headless_server(
            Engine::new(incoming, Mode::TwoD),
            Mode::TwoD,
            60.0,
            |_| {},
        );
        crate::server::register_client(&mut guest);
        editor
            .send(EditorMessage::Load {
                project: Box::new(project.clone()),
                dir: None,
            })
            .unwrap();
        editor.send(EditorMessage::Start).unwrap();
        for _ in 0..3 {
            guest.update();
        }
        assert!(guest.world().non_send::<Engine>().authority);
        guest.world_mut().resource_mut::<LinkRequest>().0 = Some(LinkChange::Join(target.invite));
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            guest.update();
            host.update();
            std::thread::sleep(Duration::from_millis(2));
            let seated = guest
                .world()
                .get_resource::<Following>()
                .is_some_and(|f| f.seat() == 1);
            if seated {
                break;
            }
            assert!(Instant::now() < end, "the guest never took a seat");
        }
        assert!(!guest.world().non_send::<Engine>().authority);
        assert!(guest.world().non_send::<Engine>().running);

        host_editor.send(EditorMessage::CloseLan).unwrap();
        loop {
            guest.update();
            host.update();
            std::thread::sleep(Duration::from_millis(2));
            // Back on its own server, or simulating itself with that off.
            let home = guest
                .world()
                .get_resource::<Following>()
                .is_none_or(|f| !f.remote());
            if home {
                break;
            }
            assert!(Instant::now() < end, "the guest never came back");
        }
        for _ in 0..3 {
            guest.update();
        }
        let engine = guest.world().non_send::<Engine>();
        assert!(engine.running);
        assert_eq!(
            engine.authority,
            guest.world().get_resource::<Following>().is_none()
        );
        drop(editor);
    }

    #[test]
    fn a_late_guest_recovers_created_actors_clones_parenting_color_and_speech() {
        use crate::engine::{ActorId, Engine};
        use blockloom_core::blocks::{Instruction, InstructionKind, Strand};
        use blockloom_core::project::{Actor, Project};
        use blockloom_core::scene::{Mode, Visual};
        use blockloom_core::value::Value;
        use std::time::{Duration, Instant};

        let mut actor = Actor::new(
            "Coin",
            Visual::Rect {
                color: "#FFFF00".to_string(),
                size: [10.0, 10.0],
            },
        );
        let actor_id = actor.id.clone();
        let mut root = Actor::blank("Platform", Mode::TwoD);
        root.graph.strands = vec![std::sync::Arc::new(Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::Forever {
                    body: vec![Instruction::new(InstructionKind::Say {
                        text: Value::text("Playing"),
                    })]
                    .into(),
                }),
            ],
        ))];
        let root_id = root.id.clone();
        actor.graph.strands = vec![Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::CreateClone {
                    of: "myself".into(),
                }),
                Instruction::new(InstructionKind::CreateActor {
                    name: Value::text("Bonus"),
                    x: Value::number(83.0),
                    y: Value::number(27.0),
                    z: Value::number(0.0),
                }),
                Instruction::new(InstructionKind::SetParent {
                    parent: Value::text("Platform"),
                }),
                Instruction::new(InstructionKind::AttachComponent {
                    component: "Emitter".into(),
                }),
                Instruction::new(InstructionKind::SetColor {
                    color: Value::text("#19B46FAA"),
                }),
                Instruction::new(InstructionKind::Say {
                    text: Value::text("Ready"),
                }),
            ],
        )]
        .into_iter()
        .map(std::sync::Arc::new)
        .collect();
        let mut project = Project::starter("late", Mode::TwoD);
        project.actors = vec![actor, root];
        project.multiplayer.enabled = true;
        let (mut host, _, target) = open_host(&project);
        for _ in 0..8 {
            host.update();
        }
        let bonus = host
            .world()
            .non_send::<Engine>()
            .spawned
            .values()
            .find(|actor| actor.name == "Bonus")
            .unwrap()
            .id
            .clone();
        let remote = RemoteServer::connect(&target).unwrap();

        let (_e, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::TwoD);
        engine.project = project;
        let mut guest = crate::simulation::headless(engine, Mode::TwoD, true);
        crate::server::follow(&mut guest, remote);
        let count = |app: &mut App| {
            let mut q = app.world_mut().query::<&ActorId>();
            q.iter(app.world()).count()
        };
        let end = Instant::now() + Duration::from_secs(20);
        while count(&mut guest) < 4
            || !guest
                .world()
                .non_send::<Engine>()
                .attached
                .holds(&actor_id, "Emitter")
        {
            guest.update();
            for _ in 0..5 {
                host.update();
            }
            std::thread::sleep(Duration::from_millis(2));
            assert!(Instant::now() < end, "the late guest never caught up");
        }
        assert_eq!(count(&mut host), 4);
        for _ in 0..30 {
            guest.update();
            host.update();
        }
        assert_eq!(count(&mut guest), 4, "made once");
        let e = guest.world().non_send::<Engine>();
        assert_eq!(e.speech[&actor_id], "Ready");
        assert_eq!(e.speech[&root_id], "Playing");
        assert_eq!(
            guest
                .world()
                .get::<crate::server::roster::LiveColor>(e.entities[&actor_id]),
            Some(&crate::server::roster::LiveColor::parse("#19B46FAA"))
        );
        assert_eq!(e.parents[&actor_id], root_id);
        assert_eq!(e.spawned[&bonus].name, "Bonus");
        assert_eq!(
            guest
                .world()
                .get::<Transform>(e.entities[&bonus])
                .unwrap()
                .translation,
            Vec3::new(83.0, 27.0, 0.0)
        );
    }

    /// The LAN co-op template: a guest's Move drives Player 2 on the host,
    /// who appears when the guest joins. The host runs on its own thread, as
    /// it would on its own machine: motors live in thread-local state.
    #[test]
    fn the_co_op_template_gives_a_guest_player_two() {
        play_co_op(blockloom_core::scene::Mode::TwoD);
    }

    #[test]
    fn a_guest_plays_the_three_dimensional_co_op_sample() {
        play_co_op(blockloom_core::scene::Mode::ThreeD);
    }

    #[test]
    fn a_late_guest_receives_the_hud_and_painted_tiles_in_each_scene() {
        use crate::engine::Engine;
        use crate::simulation::SimStep;
        use blockloom_core::blocks::{Instruction, InstructionKind, Strand};
        use blockloom_core::project::{Actor, Project};
        use blockloom_core::scene::Mode;
        use blockloom_core::ui::UiAnchor;
        use blockloom_core::value::Value;
        use std::time::{Duration, Instant};

        let mut project = Project::starter("hud", Mode::TwoD);
        let first = project.active_scene.clone();
        let second = project.add_scene("Arena", Some(Mode::TwoD));
        for (scene, text, tile) in [(&first, "Welcome", 1), (&second, "Ready", 2)] {
            let mut hud = Actor::blank("HUD", Mode::TwoD);
            let mut map = blockloom_core::material::Tilemap {
                sheet_columns: 4,
                ..Default::default()
            };
            map.resize(1, 1);
            let wall = Actor::new(
                "Wall",
                blockloom_core::scene::Visual::Tilemap { tilemap: map },
            );
            hud.graph.push_strand(Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenSceneStarts),
                    Instruction::new(InstructionKind::PaintTile {
                        map: Value::text("Wall"),
                        tile: Value::number(f64::from(tile)),
                        x: Value::number(0.0),
                        y: Value::number(0.0),
                        z: Value::number(0.0),
                    }),
                    Instruction::new(InstructionKind::ShowLabel {
                        element: Value::text("status"),
                        text: Value::text(text),
                        anchor: UiAnchor::Center,
                        x: Value::number(0.0),
                        y: Value::number(0.0),
                        width: Value::number(200.0),
                        height: Value::number(40.0),
                        parent: Value::text(""),
                    }),
                ],
            ));
            project.scene_mut(scene).unwrap().actors = vec![hud, wall];
        }
        project.set_active_scene(&first).unwrap();
        project.multiplayer.enabled = true;
        let (mut host, _, target) = open_host_with(
            &project,
            blockloom_net::Impairment {
                delay: Duration::from_millis(15),
                jitter: Duration::from_millis(4),
                loss: 0.01,
                ..Default::default()
            },
        );
        for _ in 0..12 {
            host.update();
        }
        let (_editor, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::TwoD);
        engine.project = project;
        engine.vm.load(&engine.project);
        let mut guest = crate::simulation::headless(engine, Mode::TwoD, true);
        guest.add_systems(
            FixedUpdate,
            crate::overlay::apply_ui_effects
                .in_set(crate::simulation::EffectReaders)
                .after(SimStep::PluginFixed)
                .before(SimStep::SavedData),
        );
        crate::server::follow(&mut guest, RemoteServer::connect(&target).unwrap());
        for (scene, expected, tile) in [(&first, "Welcome", 1), (&second, "Ready", 2)] {
            let end = Instant::now() + Duration::from_secs(12);
            loop {
                host.update();
                guest.update();
                let hud = guest.world().resource::<crate::ui::UiManager>().senses();
                let painted = guest
                    .world()
                    .resource::<crate::tiles::Level>()
                    .maps
                    .values()
                    .any(|map| map.tile_at(0, 0) == Some(tile));
                if hud
                    .get("status")
                    .is_some_and(|s| s.text == expected && s.shown)
                    && painted
                {
                    assert_eq!(
                        &guest.world().non_send::<Engine>().project.active_scene,
                        scene
                    );
                    let source = host.world().resource::<crate::ui::UiManager>().senses();
                    assert_eq!(source["status"].text, expected);
                    break;
                }
                assert!(
                    Instant::now() < end,
                    "expected HUD {expected}, has label {}, painted {painted}",
                    hud.contains_key("status")
                );
                std::thread::sleep(Duration::from_millis(3));
            }
            if scene == &first {
                let mut e = host.world_mut().non_send_mut::<Engine>();
                crate::world::request_scene_switch(&mut e, "", "Arena", "none", &mut Vec::new());
            }
        }
    }

    #[test]
    fn guests_keep_their_seats_across_scenes_without_a_second_join() {
        use crate::engine::Engine;
        use blockloom_core::{physics::sample, scene::Mode};
        use blockloom_net::game::{Invite, LanClient};
        use std::time::{Duration, Instant};
        let mut project = sample::build("lan-co-op", "Rooms", Mode::TwoD).unwrap();
        project.multiplayer.announce = false;
        let first = project.active_scene.clone();
        let arena = project.duplicate_scene(&first).unwrap();
        project.active_scene_mut().name = "Arena".into();
        project.set_active_scene(&first).unwrap();
        let (mut host, _editor, target) = open_host(&project);
        let mut guest = LanClient::connect(
            Invite::decode(&target.invite).unwrap(),
            decode_hash(&target.trusted).unwrap(),
            Default::default(),
        )
        .unwrap();
        let end = Instant::now() + Duration::from_secs(15);
        let mut requested = false;
        loop {
            host.update();
            guest.poll().unwrap();
            assert!(Instant::now() < end, "guest did not reach the new scene");
            let Some(state) = guest.state() else { continue };
            if !requested {
                let mut e = host.world_mut().non_send_mut::<Engine>();
                crate::world::request_scene_switch(&mut e, "", "Arena", "none", &mut Vec::new());
                requested = true;
                continue;
            }
            if state.scene == "Arena" {
                assert_eq!(guest.seat(), Some(1));
                let e = host.world().non_send::<Engine>();
                assert_eq!(e.project.active_scene, arena);
                for (name, expected) in [("Player", true), ("Player 2", true), ("Player 3", false)]
                {
                    let actor = e.project.actors.iter().find(|a| a.name == name).unwrap();
                    assert_eq!(state.actors[&actor.id].visible, expected, "{name}");
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn generated_player_activates_and_releases_its_controller_with_the_seat() {
        use crate::engine::Engine;
        use blockloom_core::{multiplayer::players, physics::controller, scene::Mode};
        use blockloom_net::game::{Invite, LanClient};
        use std::time::{Duration, Instant};
        assert_eq!(players::MAX_ACTIONS, blockloom_net::game::MAX_INPUTS);
        assert_eq!(
            players::MAX_ACTION_NAME,
            blockloom_net::game::MAX_INPUT_NAME
        );
        let mut project =
            blockloom_core::physics::sample::build("top-down", "Two", Mode::TwoD).unwrap();
        project.multiplayer.enabled = true;
        let id = players::add_player(&mut project, 2).unwrap();
        let (mut host, editor, target) = open_host(&project);
        let active = |host: &App| {
            let e = host.world().non_send::<Engine>();
            let body = controller::spec_of(&id).unwrap().enabled;
            let shown =
                *host.world().get::<Visibility>(e.entities[&id]).unwrap() != Visibility::Hidden;
            (body, shown)
        };
        let end = Instant::now() + Duration::from_secs(15);
        while active(&host) != (false, false) {
            host.update();
            assert!(Instant::now() < end, "unused player stayed active");
            std::thread::sleep(Duration::from_millis(2));
        }
        let mut guest = LanClient::connect(
            Invite::decode(&target.invite).unwrap(),
            decode_hash(&target.trusted).unwrap(),
            Default::default(),
        )
        .unwrap();
        while active(&host) != (true, true) {
            host.update();
            guest.poll().unwrap();
            assert!(
                Instant::now() < end,
                "waiting for guest {:?}",
                active(&host)
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        let guest_id = crate::lan::status(host.world().non_send::<Engine>()).guests[0];
        editor
            .send(EditorMessage::KickGuest { id: guest_id })
            .unwrap();
        while active(&host) != (false, false) {
            host.update();
            let _ = guest.poll();
            assert!(Instant::now() < end, "guest did not release its seat");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn play_co_op(mode: blockloom_core::scene::Mode) {
        use crate::engine::{ActorId, Engine};
        use crate::server::Following;
        use std::time::{Duration, Instant};

        let project = blockloom_core::physics::sample::build("lan-co-op", "Co-op", mode).unwrap();
        let lobby = project
            .actors
            .iter()
            .find(|a| a.name == "Lobby")
            .unwrap()
            .id
            .clone();
        let two = project
            .actors
            .iter()
            .find(|a| a.name == "Player 2")
            .unwrap()
            .id
            .clone();
        let (_host, target) = host_thread(&project);
        let remote = RemoteServer::connect(&target).unwrap();
        let (_e, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, mode);
        engine.project = project;
        let mut guest = crate::simulation::headless(engine, mode, true);
        crate::server::follow(&mut guest, remote);
        let pose = |app: &mut App| {
            let mut q = app
                .world_mut()
                .query::<(&ActorId, &Transform, &Visibility)>();
            q.iter(app.world())
                .find(|(id, _, _)| id.0 == two)
                .map(|(_, t, v)| (t.translation.x, *v != Visibility::Hidden))
                .unwrap_or((f32::NAN, false))
        };
        let host_x = |app: &App| {
            app.world()
                .resource::<Following>()
                .poses
                .get(&two)
                .map_or(f32::NAN, |p| p.transform.translation.x)
        };
        let end = Instant::now() + Duration::from_secs(30);
        // Where player 2 shows up once the guest has joined.
        let start = loop {
            blockloom_core::sense::publish(blockloom_core::sense::Sensors::default());
            guest.update();
            std::thread::sleep(Duration::from_millis(2));
            let (x, shown) = pose(&mut guest);
            if shown && host_x(&guest).is_finite() {
                break x;
            }
            assert!(Instant::now() < end, "player 2 never showed");
        };
        let moved = |x: f32| x > start + 0.5 * mode.units_per_metre();
        loop {
            let mut sensors = blockloom_core::sense::Sensors::default();
            sensors.actions.insert(
                "Move".into(),
                blockloom_core::input::ActionSense {
                    held: true,
                    value: 1.0,
                    vector: [1.0, 0.0],
                    ..Default::default()
                },
            );
            blockloom_core::sense::publish(sensors);
            guest.update();
            std::thread::sleep(Duration::from_millis(2));
            let (x, shown) = pose(&mut guest);
            // The host's word on the player, as its snapshots bring it.
            if shown && moved(x) && moved(host_x(&guest)) {
                break;
            }
            assert!(
                Instant::now() < end,
                "player 2 never moved: drawn {:?}, host {} from {start}",
                pose(&mut guest),
                host_x(&guest)
            );
        }
        assert_eq!(
            guest.world().non_send::<Engine>().speech[&lobby],
            "Players: 2"
        );
    }

    /// A guest's input goes tick by tick, and the host's snapshots say
    /// which of those ticks it had applied, a few behind the newest sent.
    #[test]
    fn the_host_reports_the_guest_tick_it_applied() {
        use blockloom_core::scene::Mode;
        use std::time::{Duration, Instant};

        let project =
            blockloom_core::physics::sample::build("lan-co-op", "Co-op", Mode::TwoD).unwrap();
        let (mut host, mut remote) = host_with_lan(&project);
        let end = Instant::now() + Duration::from_secs(30);
        let sensors = blockloom_core::sense::Sensors::default();
        let mut lobby_updates = 0;
        while remote.acknowledged() < 30 {
            remote.sample_tick(&sensors, &SeatView::default());
            lobby_updates += remote.ticks().iter().flat_map(|t| &t.effects).filter(|e| {
                matches!(e, blockloom_core::vm::Effect::Say { text, .. } if text == "Players: 2")
            }).count();
            host.update();
            std::thread::sleep(Duration::from_millis(2));
            assert!(Instant::now() < end, "no tick came back");
        }
        let behind = remote.input_tick() - remote.acknowledged();
        assert!(behind < 20, "{behind} ticks behind");
        assert!(lobby_updates <= 1, "repeated the same lobby message");
    }

    /// Step 0 of study 092: frames from a key press to the first drawn
    /// motion, and how often a held move redraws, for each way of playing.
    mod hop {
        use crate::engine::{ActorId, Engine};
        use blockloom_core::project::Project;
        use blockloom_core::scene::Mode;
        use std::time::{Duration, Instant};

        const FRAME: Duration = Duration::from_micros(16_667);
        #[derive(Clone, Copy)]
        pub struct Timing {
            rest: u32,
            held: u32,
            phase_step: Duration,
        }

        pub const WALK: Timing = Timing {
            rest: 30,
            held: 24,
            phase_step: Duration::ZERO,
        };
        const PULSE: Timing = Timing {
            rest: 6,
            held: 5,
            phase_step: Duration::from_millis(1),
        };

        /// What one way of playing measured over a few presses.
        pub struct Hop {
            pub frames: Vec<u32>,
            pub redraws_per_second: f64,
        }

        impl Hop {
            pub fn median(&self) -> u32 {
                let mut f = self.frames.clone();
                f.sort_unstable();
                f[f.len() / 2]
            }
        }

        pub fn co_op() -> Project {
            blockloom_core::physics::sample::build("lan-co-op", "Co-op", Mode::TwoD).unwrap()
        }

        pub fn actor_id(project: &Project, name: &str) -> String {
            project
                .actors
                .iter()
                .find(|a| a.name == name)
                .unwrap()
                .id
                .clone()
        }

        /// Publishes player 1's `Move` held along `x` (-1 left, 1 right), or
        /// let go at 0.
        pub fn hold(x: f32) {
            let mut sensors = blockloom_core::sense::Sensors::default();
            if x != 0.0 {
                sensors.actions.insert(
                    "Move".into(),
                    blockloom_core::input::ActionSense {
                        held: true,
                        value: 1.0,
                        vector: [x, 0.0],
                        ..Default::default()
                    },
                );
            }
            blockloom_core::sense::publish(sensors);
        }

        /// Where `id` is drawn, and whether it shows.
        pub fn drawn(app: &mut bevy::prelude::App, id: &str) -> Option<(f32, bool)> {
            use bevy::prelude::*;
            let mut q = app
                .world_mut()
                .query::<(&ActorId, &Transform, &Visibility)>();
            q.iter(app.world())
                .find(|(a, _, _)| a.0 == id)
                .map(|(_, t, v)| (t.translation.x, *v != Visibility::Hidden))
        }

        /// Presses `trials` times, `first` way and back in turn, away from the
        /// other player. `frame` holds
        /// `Move` along x, runs one display frame and answers where the
        /// actor is drawn; `paced` keeps frames 1/60 s apart in real time.
        pub fn measure(
            trials: usize,
            first: f32,
            paced: bool,
            timing: Timing,
            mut frame: impl FnMut(f32) -> Option<(f32, bool)>,
        ) -> Hop {
            let mut next = Instant::now();
            let mut step = |held: f32, shift: bool| {
                if paced {
                    next += FRAME;
                    // Sweep the phase relative to the server while at rest.
                    if shift {
                        next += timing.phase_step;
                    }
                    let now = Instant::now();
                    if next > now {
                        std::thread::sleep(next - now);
                    } else {
                        next = now;
                    }
                }
                frame(held)
            };
            let mut frames = Vec::new();
            let mut redraws = 0u32;
            for trial in 0..trials {
                let way = if trial % 2 == 0 { first } else { -first };
                // Let go until the actor shows and has stood still a while.
                let mut still = 0;
                let mut last = f32::NAN;
                let mut waited = 0;
                while still < timing.rest {
                    let (x, shown) = step(0.0, waited == 0).unwrap_or((f32::NAN, false));
                    still = if shown && x == last { still + 1 } else { 0 };
                    last = x;
                    waited += 1;
                    assert!(waited < 3000, "the actor never settled: {x} {shown}");
                }
                let mut n = 0;
                loop {
                    n += 1;
                    let (x, _) = step(way, false).unwrap();
                    if (x - last).abs() > 1e-3 {
                        last = x;
                        break;
                    }
                    assert!(n < 600, "the press never moved the actor");
                }
                frames.push(n);
                for _ in 0..timing.held {
                    let (x, _) = step(way, false).unwrap();
                    if x != last {
                        redraws += 1;
                        last = x;
                    }
                }
            }
            Hop {
                frames,
                redraws_per_second: f64::from(redraws) * 60.0
                    / (f64::from(timing.held) * trials as f64),
            }
        }

        pub fn local(trials: usize, integrated: bool) -> Hop {
            let project = co_op();
            let id = actor_id(&project, "Player");
            run(project, id, trials, integrated, WALK)
        }

        pub fn pulses(integrated: bool) -> Hop {
            // Ground braking isolates each press without a wall stopping the player.
            let (project, id) = super::super::oracle::course(Mode::TwoD, 0);
            run(project, id, 200, integrated, PULSE)
        }

        fn run(
            project: Project,
            id: String,
            trials: usize,
            integrated: bool,
            timing: Timing,
        ) -> Hop {
            blockloom_core::value::register_blockloom_operators();
            let (_e, incoming) = std::sync::mpsc::channel();
            let mut engine = Engine::new(incoming, Mode::TwoD);
            let server = integrated
                .then(|| crate::server::IntegratedServer::start(project.clone(), Mode::TwoD));
            if !integrated {
                engine.vm.load(&project);
            }
            engine.project = project;
            let mut world = crate::simulation::headless(engine, Mode::TwoD, true);
            if let Some(server) = server {
                crate::server::follow(&mut world, server);
            }
            measure(trials, -1.0, integrated, timing, |x| {
                hold(x);
                world.update();
                drawn(&mut world, &id)
            })
        }

        /// A guest playing Player 2 through a host `rtt` away, losing `loss`
        /// of what it sends.
        pub fn guest(trials: usize, rtt: Duration, loss: f64) -> Hop {
            let project = co_op();
            let id = actor_id(&project, "Player 2");
            let (_host, target) = super::host_thread(&project);
            let options = blockloom_net::ClientOptions {
                impairment: blockloom_net::Impairment {
                    loss,
                    delay: rtt,
                    seed: 92,
                    ..Default::default()
                },
                ..Default::default()
            };
            let remote = super::RemoteServer::connect_with(&target, options).unwrap();
            let (_e, incoming) = std::sync::mpsc::channel();
            let mut engine = Engine::new(incoming, Mode::TwoD);
            engine.project = project;
            let mut world = crate::simulation::headless(engine, Mode::TwoD, true);
            crate::server::follow(&mut world, remote);
            measure(trials, 1.0, true, WALK, |x| {
                hold(x);
                world.update();
                drawn(&mut world, &id)
            })
        }
    }

    /// Simulating itself, a world moves its actor on the frame of the press:
    /// the reference every other way of playing is held to.
    #[test]
    fn a_direct_world_moves_on_the_frame_of_the_press() {
        let got = hop::local(3, false);
        assert_eq!(got.frames, vec![1, 1, 1]);
        assert!(got.redraws_per_second > 55.0, "{}", got.redraws_per_second);
    }

    /// A guest's own player moves on the frame of the press, and where it
    /// stops is where the host has it.
    #[test]
    fn a_guest_moves_its_own_player_at_once_and_ends_where_the_host_has_it() {
        use crate::server::Following;
        use std::time::Duration;
        let project = hop::co_op();
        let id = hop::actor_id(&project, "Player 2");
        let (_host, target) = host_thread(&project);
        let options = blockloom_net::ClientOptions {
            impairment: blockloom_net::Impairment {
                delay: Duration::from_millis(50),
                seed: 92,
                ..Default::default()
            },
            ..Default::default()
        };
        let remote = RemoteServer::connect_with(&target, options).unwrap();
        let (_e, incoming) = std::sync::mpsc::channel();
        let mut engine = crate::engine::Engine::new(incoming, blockloom_core::scene::Mode::TwoD);
        engine.project = project;
        let mut world =
            crate::simulation::headless(engine, blockloom_core::scene::Mode::TwoD, true);
        crate::server::follow(&mut world, remote);
        let got = hop::measure(3, 1.0, true, hop::WALK, |x| {
            hop::hold(x);
            world.update();
            hop::drawn(&mut world, &id)
        });
        assert!(got.median() <= 2, "{:?}", got.frames);
        // Let go and let the host catch up: the drawn place is the host's.
        let host_x = |world: &App| {
            world
                .world()
                .resource::<Following>()
                .poses
                .get(&id)
                .map(|p| p.transform.translation.x)
        };
        let mut settled = 0;
        for _ in 0..600 {
            hop::hold(0.0);
            world.update();
            std::thread::sleep(Duration::from_millis(16));
            let (x, _) = hop::drawn(&mut world, &id).unwrap();
            let host = host_x(&world).unwrap();
            settled = if (x - host).abs() < 1e-3 {
                settled + 1
            } else {
                0
            };
            if settled > 30 {
                break;
            }
        }
        assert!(settled > 30, "the guest never agreed with the host");
    }

    /// Replay a direct walk, stop and reversal through the same two impaired
    /// links as the transport matrix. Compare at the guest's playback time.
    #[test]
    #[ignore = "real-time loopback network matrix"]
    fn remote_motion_oracle_matrix() {
        use crate::engine::Engine;
        use blockloom_core::scene::Mode;
        use blockloom_net::Impairment;
        use std::time::{Duration, Instant};

        let project = hop::co_op();
        let id = hop::actor_id(&project, "Player");
        let inputs: Vec<_> = (0..214)
            .map(|n| match n {
                20..55 => -1.,
                68..100 => 1.,
                100..120 => -1.,
                // Exercise another start after braking to a complete stop.
                138..169 => 1.,
                _ => 0.,
            })
            .collect();
        blockloom_core::value::register_blockloom_operators();
        let (_editor, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::TwoD);
        engine.vm.load(&project);
        engine.project = project.clone();
        let mut direct = crate::simulation::headless(engine, Mode::TwoD, true);
        let oracle: Vec<_> = inputs
            .iter()
            .map(|&x| {
                hop::hold(x);
                direct.update();
                hop::drawn(&mut direct, &id).unwrap().0
            })
            .collect();
        drop(direct);
        let speed = oracle
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0., f32::max);
        assert!(speed > 1.);
        let moving = oracle
            .windows(2)
            .filter(|w| (w[1] - w[0]).abs() > 0.01)
            .count();
        assert!(
            moving >= 110,
            "the direct course needs at least 110 moving frames"
        );
        // Leave time for deceleration and the guest's playback delay.
        assert_eq!(oracle[oracle.len() - 20], *oracle.last().unwrap());
        for (rtt, loss) in Impairment::matrix() {
            let (mut host, _editor, target) =
                open_host_with(&project, Impairment::one_way(rtt, loss, 1));
            let mut remote = RemoteServer::connect_with(
                &target,
                ClientOptions {
                    impairment: Impairment::one_way(rtt, loss, 2),
                    ..Default::default()
                },
            )
            .unwrap();
            let end = Instant::now() + Duration::from_secs(15);
            while remote.client.state().is_none() {
                hop::hold(0.);
                host.update();
                remote.ticks();
                assert!(
                    remote.is_running() && Instant::now() < end,
                    "{:?}",
                    remote.failure()
                );
                std::thread::sleep(Duration::from_secs_f64(1. / 60.));
            }
            let start = host.world().non_send::<Engine>().lan.tick + 1;
            let mut last = oracle[0];
            let mut redraws = 0;
            let mut worst = 0f32;
            let mut jump = 0f32;
            for (i, &x) in inputs.iter().enumerate() {
                let frame = Instant::now();
                hop::hold(x);
                host.update();
                assert_eq!(
                    hop::drawn(&mut host, &id).unwrap().0,
                    oracle[i],
                    "host tick {i}"
                );
                remote.ticks();
                assert!(remote.is_running(), "{:?}", remote.failure());
                let at = (remote.motion.draw - start as f64).max(0.);
                let left = at.floor() as usize;
                let expected = oracle[left].lerp(oracle[(left + 1).min(i)], at.fract() as f32);
                let got = remote.remote_pose(&id, 1. / 60.).unwrap().translation.x;
                assert!(got.is_finite());
                worst = worst.max((got - expected).abs());
                jump = jump.max((got - last).abs());
                redraws += usize::from((got - last).abs() > 0.01);
                last = got;
                std::thread::sleep(
                    Duration::from_secs_f64(1. / 60.).saturating_sub(frame.elapsed()),
                );
            }
            eprintln!(
                "{rtt} ms, {loss} loss: {redraws} redraws, max error {worst:.3} px, max step {jump:.3} px"
            );
            assert!(worst < speed, "off by more than a full step");
            assert!(jump < speed * 1.5, "a visible skip");
            assert!(redraws >= 110, "motion stalled");
            assert!(
                redraws * 100 >= moving * 95,
                "remote movement lagged the direct course"
            );
            assert!(
                (last - oracle.last().unwrap()).abs() < 0.01,
                "did not settle"
            );
        }
    }

    #[test]
    #[ignore = "real-time integrated server"]
    fn integrated_solo_latency() {
        let measure = |label: &str, mut hop: hop::Hop| {
            hop.frames.sort_unstable();
            let p95 = hop.frames[(hop.frames.len() * 95).div_ceil(100) - 1];
            eprintln!(
                "{label}: median={} p95={p95} redraws/s={:.1}",
                hop.median(),
                hop.redraws_per_second
            );
            assert!(hop.redraws_per_second >= 55.);
            p95
        };
        let direct = measure("direct", hop::pulses(false));
        let solo = measure("integrated", hop::pulses(true));
        assert_eq!(direct, 1);
        assert_eq!(solo, direct);
    }

    /// The table step 0 of study 092 asks for. Real time and loopback, so
    /// slow and noisy:
    /// `cargo test -p blockloom-runtime --lib -- --ignored --nocapture key_to_motion`
    #[test]
    #[ignore]
    fn key_to_motion() {
        use std::time::Duration;
        let trials = 7;
        let row = |name: &str, h: hop::Hop| {
            eprintln!(
                "{name:<22} {:>6} {:>4} {:>4} {:>12.1}",
                h.median(),
                h.frames.iter().min().unwrap(),
                h.frames.iter().max().unwrap(),
                h.redraws_per_second
            );
        };
        eprintln!("way of playing         median  min  max  redraws/s  (frames at 60 Hz)");
        row("direct", hop::local(trials, false));
        row("integrated solo", hop::local(trials, true));
        for (rtt, loss) in [(0, 0.0), (50, 0.0), (100, 0.0), (100, 0.01)] {
            row(
                &format!("guest {rtt} ms {:.0}% loss", loss * 100.0),
                hop::guest(trials, Duration::from_millis(rtt), loss),
            );
        }
    }
}

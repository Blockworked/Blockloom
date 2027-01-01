#[cfg(not(target_os = "android"))]
pub(crate) mod plugin_server;
mod regions;
#[cfg(feature = "plugins")]
pub(crate) use regions::sync_apply_calls;

use super::*;
use crate::engine::{ActorId, Dimension, PhysicsPose};
use crate::server::roster::LiveColor;
use bevy::prelude::*;
use blockloom_net::ServerOptions;
use blockloom_net::announce::{Announcer, Heard, Listener};
use blockloom_net::game::{
    ActorState, InputContinuity, LanHost, Region, SeatChange, Snapshot, build_hash,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod interface;

enum HostEndpoint {
    Local(std::net::SocketAddr),
    Relay(blockloom_net::relay::HostPass),
}

/// Local presentation only. Invites never go into snapshots or diagnostics.
#[derive(Default, Clone)]
pub struct Lobby {
    pub games: Vec<Heard>,
    pub hosted: Option<blockloom_net::game::Invite>,
    pub connecting: bool,
    pub locked: bool,
    pub seats: Vec<(u64, u8)>,
    pub error: Option<String>,
}

impl std::fmt::Debug for Lobby {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lobby")
            .field("games", &self.games.len())
            .field("seats", &self.seats)
            .finish_non_exhaustive()
    }
}

type Assignments = [u64; blockloom_net::game::MAX_SEAT as usize + 1];

#[cfg(feature = "plugins")]
thread_local! {
    static ASSIGNMENTS: std::cell::Cell<Option<Assignments>> = const { std::cell::Cell::new(None) };
}

#[cfg(feature = "plugins")]
pub(crate) fn guest_epoch(player: u8) -> Option<u64> {
    let seats = ASSIGNMENTS.get()?;
    (player > 0).then(|| seats.get(usize::from(player)).copied().unwrap_or_default())
}

#[derive(Default)]
pub struct Session {
    #[cfg(target_os = "android")]
    pub copied: Option<([u8; 32], Instant)>,
    #[cfg(any(target_os = "android", test))]
    held_until: Option<Instant>,
    /// Dedicated operators choose visibility and own the listening socket.
    pub(super) dedicated: Option<bool>,
    // The linked game server reserves seat zero. The standalone server lends it to a guest.
    plugin_server: bool,
    failure: Option<String>,
    settings: blockloom_core::multiplayer::MultiplayerSettings,
    pub(super) host: Option<LanHost>,
    draining: Vec<(LanHost, Instant)>,
    requested: Option<(HostEndpoint, [u8; 32], usize)>,
    scene: String,
    epoch: u64,
    pub(super) tick: u64,
    #[cfg(test)]
    pub(super) impairment: blockloom_net::Impairment,
    #[cfg(test)]
    pub(super) applied_at: Option<Instant>,
    #[cfg(test)]
    pub(super) captured_at: Option<Instant>,
    last_guests: Vec<u64>,
    /// Plugin state records (voxel sections) guests hold, keyed `plugin/key`.
    regions: BTreeMap<String, Region>,
    tile_versions: BTreeMap<String, u64>,
    received: crate::tiles::replica::Received,
    /// Each plugin's last `sync.sections` generation and revision.
    synced: BTreeMap<String, (u64, u64)>,
    unsynced: BTreeSet<String>,
    /// This tick's effects, for guests that follow the host as clients.
    effects: Vec<blockloom_core::vm::Effect>,
    interface: interface::Interface,
    /// Seat actions held last tick, for their pressed and released edges.
    seat_held: BTreeMap<String, (u64, bool)>,
    grips: [[RemoteGrip; 2]; blockloom_net::game::MAX_SEAT as usize + 1],
    // Each assignment gets a new generation, even if a seat is reused between ticks.
    assignments: Assignments,
    last_assignment: u64,
    /// This run's content hash: what a host's invite carries and a guest
    /// must match.
    build: [u8; 32],
    announcer: Option<Announcer>,
    listener: Option<Listener>,
    heard: Vec<Heard>,
    pub lobby: Arc<Lobby>,
    pub notice: Option<String>,
}

/// Keep the reset on the entity so a replacement with the same id starts fresh.
#[derive(Component)]
struct LastReset(u64);

impl Session {
    pub fn is_dedicated(&self) -> bool {
        self.dedicated.is_some()
    }

    #[cfg(feature = "plugins")]
    pub(crate) fn is_plugin_server(&self) -> bool {
        self.plugin_server
    }

    #[cfg(feature = "plugins")]
    pub(crate) fn stop_error(&mut self, reason: String) {
        if self.plugin_server {
            self.failure.get_or_insert(reason);
        }
    }

    pub fn reset_pose(&self, commands: &mut Commands, entity: Entity) {
        if self.host.is_some() {
            commands.entity(entity).remove::<LastReset>();
        }
    }
}

/// How often, in fixed ticks, plugins are asked what changed.
const SYNC_EVERY: u64 = 6;

/// Folds plugins' `sync.sections` answers into the records guests get.
fn gather_regions(e: &mut Engine) {
    let mut unsynced = std::mem::take(&mut e.lan.unsynced);
    let answers = crate::plugins::sync_sections(e, &e.lan.synced, &mut unsynced);
    let lan = &mut e.lan;
    lan.unsynced = unsynced;
    if lan.plugin_server
        && let Some(plugin) = lan.unsynced.first()
    {
        lan.failure = Some(format!(
            "{plugin} stopped syncing: use a package with working section replication"
        ));
        return;
    }
    for (plugin, answer) in answers {
        if lan.plugin_server && !regions::valid_batch(&answer, lan.synced.get(&plugin).copied()) {
            lan.failure = Some(format!(
                "{plugin} returned an invalid update: send atomic sections with a current generation and revision"
            ));
            return;
        }
        let generation = answer["generation"].as_u64().unwrap_or(0);
        let revision = answer["revision"].as_u64().unwrap_or(0);
        let reset = lan.synced.get(&plugin).map(|s| s.0) != Some(generation);
        if answer["atomic"] == true {
            if !reset && lan.synced.get(&plugin) == Some(&(generation, revision)) {
                continue;
            }
            match regions::publish(&mut lan.regions, &plugin, &answer, reset) {
                Ok(()) => {
                    lan.synced.insert(plugin, (generation, revision));
                }
                Err(why) if lan.plugin_server => {
                    lan.failure = Some(format!("{plugin}: {why}"));
                    return;
                }
                Err(why) => {
                    warn!("{plugin}: {why}");
                }
            }
            continue;
        }
        if reset {
            let prefix = format!("{plugin}/");
            lan.regions.retain(|k, _| !k.starts_with(&prefix));
        }
        let identity = serde_json::to_vec(&answer["identity"]).unwrap_or_default();
        lan.regions.insert(
            format!("{plugin}/identity"),
            Region {
                revision: generation,
                data: identity.into(),
            },
        );
        for section in answer["sections"].as_array().into_iter().flatten() {
            let Some(key) = section["key"].as_str() else {
                continue;
            };
            let data = serde_json::to_vec(&section["data"]).unwrap_or_default();
            lan.regions.insert(
                format!("{plugin}/{key}"),
                Region {
                    revision: section["revision"].as_u64().unwrap_or(0),
                    data: data.into(),
                },
            );
        }
        lan.synced.insert(plugin, (generation, revision));
    }
}

pub fn status(e: &Engine) -> LanSessionStatus {
    match &e.lan.host {
        Some(h) => LanSessionStatus {
            enabled: e.lan.settings.enabled,
            max_guests: e.lan.settings.max_guests,
            open: true,
            locked: h.locked(),
            address: Some(h.invite().address.to_string()),
            invite: h.ready().then(|| h.invite().encode()),
            guests: h.guests(),
            guest_player: None,
            error: None,
        },
        None => LanSessionStatus {
            enabled: e.lan.settings.enabled,
            max_guests: e.lan.settings.max_guests,
            ..Default::default()
        },
    }
}

/// The one-based player numbers seated guests hold.
pub fn guest_players(e: &Engine) -> Vec<u8> {
    let mut players: Vec<u8> = e
        .lan
        .host
        .as_ref()
        .map(|h| h.seats().iter().map(|(_, seat)| seat + 1).collect())
        .unwrap_or_default();
    players.sort_unstable();
    players
}

/// What `input` holds on the action `name` of seat `player` (`Jump P2`
/// reads its `Jump`).
fn remote_action(
    input: &BTreeMap<String, blockloom_net::game::ActionInput>,
    player: u8,
    name: &str,
) -> super::RemoteAction {
    let base = blockloom_core::multiplayer::players::base_action(name, player);
    let got = input
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(base))
        .map(|(_, a)| *a)
        .unwrap_or_default();
    super::RemoteAction {
        held: got.held,
        value: got.value,
        vector: got.vector,
    }
}

/// The seat's first player motor by id, if it fits the snapshot.
fn seat_motor(seat: u8, input_tick: u64) -> blockloom_net::game::SeatState {
    let mut state = blockloom_net::game::SeatState {
        input_tick,
        ..Default::default()
    };
    // A headset player stands where the simulation has them (`VrStand`), and
    // walks around their room besides: there is nothing for them to predict.
    if blockloom_core::sense::vr(seat).on {
        return state;
    }
    if let Some(actor) = crate::predict::own_motor(seat)
        && let Some(bytes) = blockloom_core::physics::motor::save_state(&actor)
        && bytes.len() <= blockloom_net::game::MAX_SEAT_MOTOR
    {
        state.actor = actor;
        state.motor = bytes;
    }
    state
}

/// The same game can ship with different application IDs and signing keys.
#[cfg(any(test, not(target_os = "android")))]
pub fn content_hash(project: &blockloom_core::project::Project) -> [u8; 32] {
    hash_with_sources(project, project.multiplayer.packed_content.as_deref())
}

fn hash_with_sources(
    project: &blockloom_core::project::Project,
    sources: Option<&str>,
) -> [u8; 32] {
    let mut content = format!(
        "blockloom-{}-lan-{}\n",
        env!("CARGO_PKG_VERSION"),
        blockloom_net::game::SCHEMA
    )
    .into_bytes();
    if let Some(digest) = sources {
        content.extend_from_slice(digest.as_bytes());
    }
    // A live editor document has not gone through GamePack::from_json.
    // Apply the same migrations (including saved reporter slot defaults).
    let mut editor;
    let project = if project.multiplayer.packed_content.is_some() {
        project
    } else {
        editor = project.clone();
        editor.normalize();
        &editor
    };
    let mut document = serde_json::to_value(project).expect("a project serializes");
    if let Some(fields) = document.as_object_mut() {
        // The selected scene and its legacy mirrors are local to each editor.
        for key in ["android", "active_scene", "world", "actors"] {
            fields.remove(key);
        }
    }
    document.sort_all_objects();
    content.extend(serde_json::to_vec(&document).expect("a project serializes"));
    build_hash(&content)
}

/// This run's content hash as hex, the trusted build a guest joins with.
pub fn own_build(e: &Engine) -> String {
    e.lan.build.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn prepare(e: &mut Engine) {
    e.lan.received = Default::default();
    #[cfg(feature = "plugins")]
    ASSIGNMENTS.set(None);
    e.lan.settings = e.project.multiplayer.clone();
    if let Some(announce) = e.lan.dedicated {
        e.lan.settings.announce &= announce;
    }
    e.lan.lobby = Arc::default();
    e.lan.build = [0; 32];
    if e.lan.settings.enabled {
        // Editor Play uses the original files. A player has the export's digest.
        if e.lan.settings.packed_content.is_none()
            && let Some(dir) = e
                .project_dir
                .as_ref()
                .filter(|dir| !dir.as_os_str().is_empty())
        {
            match blockloom_core::multiplayer::source_digest(dir) {
                Ok(hash) => e.lan.settings.packed_content = Some(hash),
                Err(why) => {
                    e.lan.settings.enabled = false;
                    Arc::make_mut(&mut e.lan.lobby).error = Some(why);
                    return;
                }
            }
        }
        e.lan.build = hash_with_sources(&e.project, e.lan.settings.packed_content.as_deref());
    }
}

pub fn begin(e: &mut Engine) {
    prepare(e);
    e.lan.interface = Default::default();
    e.lan.effects.clear();
    e.lan.heard.clear();
    // Listening is quiet when the port can't be shared: no games are found.
    e.lan.listener = (e.lan.settings.enabled && e.lan.dedicated.is_none() && !e.lan.plugin_server)
        .then(|| Listener::new(e.lan.build).ok())
        .flatten();
    e.lan.regions.clear();
    e.lan.tile_versions.clear();
    e.lan.synced.clear();
    e.lan.unsynced.clear();
    super::report(e, e.lan.lobby.error.clone());
}

pub fn open(e: &mut Engine, bind: &str, max_guests: usize) {
    let endpoint = bind
        .parse::<std::net::SocketAddr>()
        .ok()
        .filter(|addr| !addr.ip().is_unspecified() && !addr.ip().is_multicast())
        .map(HostEndpoint::Local)
        .ok_or_else(|| {
            "Select a specific interface: use an IP and port such as 192.168.1.5:7777".into()
        });
    open_room(e, endpoint, max_guests);
}

pub fn open_relay(e: &mut Engine, pass: &str, max_guests: usize) {
    let endpoint = blockloom_net::relay::HostPass::decode(pass).map(HostEndpoint::Relay);
    open_room(e, endpoint, max_guests);
}

fn open_room(e: &mut Engine, endpoint: Result<HostEndpoint, String>, max_guests: usize) {
    let result = (|| {
        if !e.running {
            return Err("Start the game before opening LAN".into());
        }
        if !e.lan.settings.enabled {
            return Err(e.lan.lobby.error.clone().unwrap_or_else(|| {
                "Enable multiplayer in Project settings, then start a new run".into()
            }));
        }
        blockloom_core::multiplayer::players::check_inputs(&e.project.settings.input)?;
        if max_guests > e.lan.settings.max_guests {
            return Err(format!(
                "This run allows at most {} guests",
                e.lan.settings.max_guests
            ));
        }
        if e.lan.host.is_some() || e.lan.requested.is_some() {
            return Err("LAN is already open".into());
        }
        let build = e.lan.build;
        if !(1..=16).contains(&max_guests) {
            return Err("Invalid guest limit: choose 1 to 16".into());
        }
        e.lan.requested = Some((endpoint?, build, max_guests));
        Ok(())
    })();
    Arc::make_mut(&mut e.lan.lobby).error = result.err();
    super::report(e, e.lan.lobby.error.clone());
}

pub fn close(e: &mut Engine) {
    #[cfg(any(target_os = "android", test))]
    {
        e.lan.held_until = None;
    }
    #[cfg(target_os = "android")]
    {
        e.lan.copied = None;
    }
    e.lan.requested = None;
    e.lan.effects.clear();
    e.lan.announcer = None;
    if e.lan.lobby.hosted.is_some() || e.lan.lobby.error.is_some() || e.lan.lobby.connecting {
        let lobby = Arc::make_mut(&mut e.lan.lobby);
        lobby.hosted = None;
        lobby.connecting = false;
        lobby.seats.clear();
        lobby.error = None;
    }
    if let Some(mut host) = e.lan.host.take() {
        publish_headsets(e.lan.is_dedicated(), Vec::new());
        if e.running {
            for (_, seat) in host.seats() {
                e.fire(blockloom_core::vm::Event::PlayerLeft(seat + 1));
            }
        }
        host.close();
        apply_joins(e, host.take_seat_changes());
        e.lan.assignments.fill(0);
        #[cfg(feature = "plugins")]
        ASSIGNMENTS.set(None);
        // Keep close retransmission bounded even under repeated toggles.
        if e.lan.draining.len() == 4 {
            e.lan.draining.remove(0);
        }
        e.lan.draining.push((host, Instant::now()));
        e.lan.last_guests.clear();
        super::report(e, None);
    }
}
pub fn kick(e: &mut Engine, id: u64) {
    if let Some(host) = &mut e.lan.host {
        host.kick(id);
    }
    super::report(e, None);
}

pub fn lock(e: &mut Engine, locked: bool) {
    if let Some(host) = &mut e.lan.host {
        host.set_locked(locked);
        if locked {
            e.lan.announcer = None;
        }
        super::report(e, None);
    } else {
        super::report(e, Some("No room is open: start hosting first".into()));
    }
}

/// Recheck the actual host here. A guest may have joined since the copy.
#[cfg(any(target_os = "android", test))]
pub fn foreground(e: &mut Engine, active: bool, copied: Option<([u8; 32], Instant)>) {
    let now = Instant::now();
    if active {
        if let Some(until) = e.lan.held_until.take() {
            if now < until {
                lock(e, false);
            } else {
                close(e);
            }
        }
    } else if e.lan.held_until.is_none() {
        if let Some((fingerprint, until)) = copied
            && now < until
            && let Some(host) = &e.lan.host
            && host.ready()
            && !host.locked()
            && host.invite().fingerprint.0 == fingerprint
            && host.guests().is_empty()
        {
            e.lan.held_until = Some(until);
            lock(e, true);
        } else {
            close(e);
        }
    }
    if !active {
        // The server sleeps after this poll. Release the relay tunnel now.
        e.lan.draining.clear();
    }
}

pub fn register(app: &mut App) {
    app.add_systems(FixedPostUpdate, receive_regions);
    app.add_systems(
        FixedPostUpdate,
        capture
            .after(crate::dim2::record_poses)
            .after(crate::dim3::record_poses)
            .after(crate::dim2::track_contacts)
            .after(crate::dim3::track_contacts),
    );
    app.add_systems(Update, poll.after(crate::world::pump_editor));
    app.init_resource::<crate::motor::SeatSteps>();
    app.add_systems(
        FixedUpdate,
        apply_seat_input
            .after(crate::simulation::SimStep::Sample)
            .before(crate::vr_player::Rebased)
            .before(crate::simulation::SimStep::PluginInput)
            .in_set(crate::world::SimulationSet),
    );
    app.add_systems(
        FixedUpdate,
        publish_lan
            .after(crate::simulation::SimStep::Sample)
            .before(crate::simulation::SimStep::PluginInput)
            .in_set(crate::world::SimulationSet),
    );
    app.add_systems(
        FixedUpdate,
        lan_verbs.in_set(crate::simulation::SimStep::Verbs),
    );
    app.add_systems(
        FixedUpdate,
        keep_effects
            .after(crate::simulation::SimStep::Animation)
            .before(crate::simulation::SimStep::ClearEffects)
            .in_set(crate::world::SimulationSet),
    );
}

fn publish_headsets(dedicated: bool, mut headsets: Vec<(u8, blockloom_core::sense::VrSense)>) {
    // Seat zero is stored separately. Only a dedicated server lends it to a guest.
    if dedicated {
        let first = headsets
            .iter()
            .position(|(seat, _)| *seat == 0)
            .map(|index| headsets.remove(index).1)
            .unwrap_or_default();
        blockloom_core::sense::publish_vr(0, first);
    }
    blockloom_core::sense::publish_vr_seats(headsets);
}

// A squeezed hand cannot pick something up again just because input resumed.
#[derive(Default, Clone, Copy)]
enum RemoteGrip {
    #[default]
    Open,
    Closed,
    Waiting,
}

impl RemoteGrip {
    fn expire(&mut self) {
        if matches!(self, Self::Closed) {
            *self = Self::Waiting;
        }
    }

    fn sample(&mut self, hand: &mut blockloom_core::sense::VrPoseSense) {
        if hand.tracked && hand.grip <= crate::grab::OPEN {
            *self = Self::Open;
        } else if matches!(self, Self::Waiting) {
            hand.grip = 0.;
        } else if hand.tracked && hand.grip >= crate::grab::CLOSE {
            *self = Self::Closed;
        }
    }
}

/// Seated guests' actions as their players' copies, with edges, once a
/// tick on the server, so blocks and motors read them like a local pad.
fn apply_seat_input(
    mut e: NonSendMut<Engine>,
    mut views: ResMut<crate::server::SeatViews>,
    mut motor_steps: ResMut<crate::motor::SeatSteps>,
) {
    motor_steps.0.clear();
    let mut headsets = Vec::new();
    let dedicated = e.lan.is_dedicated();
    if !e.running || e.lan.host.is_none() || e.lan.scene != e.project.active_scene().name {
        if e.lan.host.is_some() {
            publish_headsets(dedicated, Vec::new());
        }
        if e.running && e.lan.settings.enabled {
            // Preserve connected seats in the new scene without replaying
            // the old scene's actions or leaving input held after close.
            let reset = std::mem::take(&mut e.lan.seat_held)
                .into_keys()
                .map(|name| (name, Default::default()))
                .collect();
            blockloom_core::sense::publish_seats(guest_players(&e), reset);
        } else {
            e.lan.seat_held.clear();
        }
        views.0.retain(|seat, _| !dedicated && *seat == 0);
        return;
    }
    #[cfg(test)]
    {
        e.lan.applied_at = Some(Instant::now());
    }
    // Each seat's guest ticks for this host tick, in order, or the last one
    // again when the next hasn't come.
    let mut stepped = BTreeMap::new();
    let lan = &mut e.lan;
    if let Some(host) = &mut lan.host {
        for (_, seat) in host.seats() {
            let taken = host.step_input(seat);
            // The seat's motor runs each guest tick that came, as the guest did.
            motor_steps.0.insert(
                seat,
                taken
                    .iter()
                    .map(|s| {
                        let find = |base: &str| {
                            s.actions
                                .iter()
                                .find(|(name, _)| name.eq_ignore_ascii_case(base))
                                .map(|(_, a)| (a.held, a.vector))
                        };
                        crate::motor::SeatStep::read(find, s.view.yaw)
                    })
                    .collect(),
            );
            let mut samples: Vec<_> = taken.into_iter().map(|s| s.actions).collect();
            let grips = &mut lan.grips[usize::from(seat)];
            if host.input_continuity(seat) == Some(InputContinuity::Expired) {
                // No synthetic release edge for a charged action.
                for grip in &mut *grips {
                    grip.expire();
                }
            } else if samples.is_empty() {
                samples.extend(host.input(seat).cloned());
            }
            if let Some(mut vr) = super::headset::decode(host.headset(seat)).filter(|vr| vr.on) {
                grips[0].sample(&mut vr.left);
                grips[1].sample(&mut vr.right);
                headsets.push((seat, vr));
            }
            stepped.insert(seat, samples);
        }
    }
    publish_headsets(dedicated, headsets);
    if let Some(host) = &e.lan.host {
        views.0.retain(|seat, _| !dedicated && *seat == 0);
        for (_, seat) in host.seats() {
            if let Some(view) = host.view(seat) {
                views.0.insert(
                    seat,
                    crate::server::SeatView {
                        yaw: view.yaw,
                        facing: view.facing.map(|yaw| (None, yaw)),
                    },
                );
            }
        }
    }
    let mut actions = Vec::new();
    let mut fired = Vec::new();
    let defs: Vec<_> = e
        .project
        .settings
        .input
        .actions
        .iter()
        .filter(|a| dedicated || a.player > 0)
        .map(|a| (a.name.clone(), a.player))
        .collect();
    for (name, player) in defs {
        let Some(samples) = stepped.get(&player) else {
            let was_held = e.lan.seat_held.remove(&name);
            if dedicated || was_held.is_some() {
                actions.push((
                    name,
                    blockloom_core::input::ActionSense {
                        released: was_held.is_some_and(|(_, held)| held),
                        ..Default::default()
                    },
                ));
            }
            continue;
        };
        let generation = e.lan.assignments[usize::from(player)];
        let mut was = e.lan.seat_held.get(&name) == Some(&(generation, true));
        let (mut pressed, mut released) = (false, false);
        let mut r = super::RemoteAction::default();
        // A tap between two host ticks still presses and lets go.
        for input in samples {
            r = remote_action(input, player, &name);
            pressed |= r.held && !was;
            released |= !r.held && was;
            was = r.held;
        }
        e.lan.seat_held.insert(name.clone(), (generation, r.held));
        if pressed {
            fired.push(name.to_lowercase());
        }
        actions.push((
            name,
            blockloom_core::input::ActionSense {
                held: r.held,
                pressed,
                released,
                value: r.value,
                vector: r.vector,
            },
        ));
    }
    blockloom_core::sense::publish_seats(guest_players(&e), actions);
    if !e.paused {
        for action in fired {
            e.fire(blockloom_core::vm::Event::Action(action));
        }
    }
}

fn keep_effects(
    mut commands: Commands,
    mut e: NonSendMut<Engine>,
    effects: Res<crate::engine::PendingEffects>,
) {
    use blockloom_core::vm::Effect;
    if !e.lan.settings.enabled || !e.running || e.scene_start_pending {
        return;
    }
    let e = &mut *e;
    e.lan.interface.scene(&e.project.active_scene);
    for effect in &effects.0 {
        e.lan.interface.remember(effect);
        if !e.paused {
            match effect {
                Effect::SetColor { actor, color } => {
                    if let Some(&entity) = e.entities.get(actor) {
                        commands.entity(entity).insert(LiveColor::parse(color));
                    }
                }
                Effect::AttachComponent { actor, component }
                | Effect::DetachComponent { actor, component }
                    if matches!(component.as_str(), "Look" | "Material") =>
                {
                    if let Some(&entity) = e.entities.get(actor) {
                        commands.entity(entity).remove::<LiveColor>();
                    }
                }
                _ => {}
            }
        }
        if e.lan.host.is_some() && crate::server::for_guests(effect) {
            e.lan.effects.push(effect.clone());
        }
    }
}

fn apply_joins(e: &mut Engine, changes: Vec<SeatChange>) {
    use blockloom_core::vm::Event;
    for change in changes {
        match change {
            SeatChange::Joined(seat) => {
                e.lan.grips[usize::from(seat)] = default();
                e.lan.last_assignment = e.lan.last_assignment.wrapping_add(1).max(1);
                e.lan.assignments[usize::from(seat)] = e.lan.last_assignment;
                e.fire(Event::PlayerJoined(seat + 1));
            }
            SeatChange::Left(seat) => {
                e.lan.assignments[usize::from(seat)] = 0;
                e.fire(Event::PlayerLeft(seat + 1));
            }
        }
    }
}

fn poll(mut e: NonSendMut<Engine>) {
    #[cfg(any(target_os = "android", test))]
    if e.lan
        .held_until
        .is_some_and(|until| Instant::now() >= until)
    {
        close(&mut e);
        e.lan.draining.clear();
    }
    for (h, _) in &mut e.lan.draining {
        h.poll();
    }
    e.lan
        .draining
        .retain(|(h, start)| !h.is_drained() && start.elapsed() < Duration::from_secs(1));
    if let Some(h) = &mut e.lan.host {
        let waiting = !h.ready();
        h.poll();
        if let Some(error) = h.relay_error() {
            close(&mut e);
            Arc::make_mut(&mut e.lan.lobby).error = Some(error.into());
            super::report(&e, Some(error.into()));
            return;
        }
        let connected = waiting && h.ready();
        let changes = h.take_seat_changes();
        for change in changes.iter().copied() {
            if let SeatChange::Joined(seat) = change
                && let Some(bytes) = e.lan.interface.baseline()
                && let Some(host) = &mut e.lan.host
                && let Err(error) = host.catch_up_seat(seat, &bytes)
            {
                close(&mut e);
                Arc::make_mut(&mut e.lan.lobby).error = Some(error.clone());
                super::report(&e, Some(error));
                return;
            }
        }
        apply_joins(&mut e, changes);
        let Some(h) = &mut e.lan.host else { return };
        let guests = h.guests();
        if connected || guests != e.lan.last_guests {
            e.lan.last_guests = guests;
            super::report(&e, None);
        }
        if e.lan
            .host
            .as_ref()
            .is_some_and(|h| !h.locked() && h.invite().relay.is_none())
            && !e.lan.plugin_server
            && e.lan.settings.announce
            && e.lan.announcer.is_none()
        {
            let invite = e.lan.host.as_ref().expect("checked above").invite().clone();
            let name = format!("{} on {}", e.project.name, invite.address.ip());
            e.lan.announcer = Announcer::new(&name, &invite).ok();
        }
        if let Some(a) = &mut e.lan.announcer {
            a.tick();
        }
    }
    if let Some(listener) = &mut e.lan.listener {
        listener.poll();
        let games = listener.games();
        e.lan.heard = games;
    }
    if e.authority && e.lan.settings.enabled {
        let lan = &mut e.lan;
        let hosted = lan.host.as_ref().filter(|h| h.ready()).map(LanHost::invite);
        let connecting = lan.host.as_ref().is_some_and(|h| !h.ready());
        let locked = lan.host.as_ref().is_some_and(LanHost::locked);
        let seats = lan.host.as_ref().map(LanHost::seats).unwrap_or_default();
        if lan.lobby.hosted.as_ref() != hosted
            || lan.lobby.connecting != connecting
            || lan.lobby.locked != locked
            || lan.lobby.seats != seats
            || lan.lobby.games != lan.heard
        {
            lan.lobby = Arc::new(Lobby {
                hosted: hosted.cloned(),
                connecting,
                locked,
                seats,
                games: lan.heard.clone(),
                error: lan.lobby.error.clone(),
            });
        }
    }
}

/// The address `open game to LAN` binds: this machine's LAN address, or
/// loopback with no network, on the project's port.
pub fn host_address(e: &Engine) -> String {
    let ip = blockloom_net::announce::lan_address()
        .unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
    std::net::SocketAddr::new(ip, e.lan.settings.port).to_string()
}

/// A `join LAN game` target as an invite: a number from the games found,
/// a game's name, or an invite already.
fn resolve_join(e: &Engine, target: &str) -> Result<String, String> {
    let target = target.trim();
    if target.starts_with("blockloom-lan/") || target.starts_with("blockloom-relay/") {
        return Ok(target.to_string());
    }
    let heard = &e.lan.heard;
    let found = match target.parse::<f64>() {
        Ok(n) if n >= 1.0 => heard.get(n as usize - 1),
        _ => heard.iter().find(|h| h.name.eq_ignore_ascii_case(target)),
    };
    found.map(|h| h.invite.encode()).ok_or_else(|| {
        format!(
            "No LAN game \"{target}\" was found: pick one from LAN games found, and turn on Announce on the host"
        )
    })
}

/// `open game to LAN`, `close LAN game`, and `join LAN game` turned into an
/// invite, where the blocks run. Joining itself is the playing world's.
fn lan_verbs(mut e: NonSendMut<Engine>, mut effects: ResMut<crate::engine::PendingEffects>) {
    if !e.authority || e.lan.dedicated.is_some() || e.lan.plugin_server {
        return;
    }
    let mut errors = Vec::new();
    for effect in effects.0.iter_mut() {
        let blockloom_core::vm::Effect::Verb { actor, verb, args } = effect else {
            continue;
        };
        match verb.as_str() {
            "host_lan" => {
                let bind = host_address(&e);
                let max = e.lan.settings.max_guests;
                open(&mut e, &bind, max);
                if let Some(error) = e.lan.lobby.error.clone() {
                    errors.push((actor.clone(), error));
                }
            }
            "close_lan" => close(&mut e),
            "join_lan" => {
                let target = args.first().and_then(|a| a.as_str()).unwrap_or("");
                match resolve_join(&e, target) {
                    Ok(invite) => *args = vec![serde_json::Value::String(invite)],
                    Err(error) => {
                        errors.push((actor.clone(), error));
                        *verb = String::new();
                    }
                }
            }
            _ => {}
        }
    }
    // Reported where the run is shown, as a block's error.
    for (actor, message) in errors {
        effects
            .0
            .push(blockloom_core::vm::Effect::Error { actor, message });
    }
}

/// What the LAN reporters read, once a tick where the blocks run.
fn publish_lan(e: NonSend<Engine>) {
    if !e.running {
        return;
    }
    let games = e.lan.heard.iter().map(|h| h.name.clone()).collect();
    let hosting = e.lan.host.is_some() || e.lan.requested.is_some();
    #[cfg(feature = "plugins")]
    ASSIGNMENTS.set(hosting.then_some(e.lan.assignments));
    blockloom_core::sense::publish_lan(games, hosting, e.lan.is_dedicated());
}

fn receive_regions(
    mut e: NonSendMut<Engine>,
    following: Option<Res<crate::server::Following>>,
    mut level: ResMut<crate::tiles::Level>,
) {
    let Some(following) = following else { return };
    if !e.running || e.rebuild {
        return;
    }
    let link = following.server.lock().expect("server link");
    let Some(state) = link.snapshot() else { return };
    if state.scene != e.project.active_scene().name {
        return;
    }
    let mut received = std::mem::take(&mut e.lan.received);
    received.apply(&mut level, &e, state);
    e.lan.received = received;
}

fn capture(
    mut commands: Commands,
    mut e: NonSendMut<Engine>,
    level: Res<crate::tiles::Level>,
    dimension: Res<Dimension>,
    time: Res<Time<Fixed>>,
    held: Option<Res<crate::grab::HeldNow>>,
    stands: Option<Res<crate::vr_player::VrStands>>,
    planets: Option<Res<crate::planet::Planets>>,
    actors: Query<(
        Entity,
        Option<&LastReset>,
        &ActorId,
        &Transform,
        Option<&PhysicsPose>,
        &Visibility,
        Option<&bevy_rapier2d::prelude::Velocity>,
        Option<&bevy_rapier3d::prelude::Velocity>,
        Option<&LiveColor>,
    )>,
) {
    if !e.running {
        close(&mut e);
        e.lan.requested = None;
        return;
    }
    if e.rebuild || e.starting || e.scene_start_pending {
        return;
    }
    if e.lan.host.is_none() && e.lan.requested.is_none() {
        return;
    }
    if let Err(error) = e.lan.interface.check() {
        close(&mut e);
        Arc::make_mut(&mut e.lan.lobby).error = Some(error.clone());
        super::report(&e, Some(error));
        return;
    }
    let scene = e.project.active_scene().name.clone();
    let changed_scene = e.lan.scene != scene;
    if changed_scene {
        e.lan.epoch += 1;
        e.lan.scene = scene.clone();
        e.lan.seat_held.clear();
        // A new scene starts its plugins' worlds over.
        e.lan.regions.clear();
        e.lan.tile_versions.clear();
        e.lan.synced.clear();
    }
    e.lan.tick += 1;
    if e.lan.requested.is_some() || e.lan.tick.is_multiple_of(SYNC_EVERY) {
        gather_regions(&mut e);
        if e.lan.failure.is_some() {
            close(&mut e);
            return;
        }
    }
    let lan = &mut e.lan;
    level.share_tiles(&mut lan.tile_versions, &mut lan.regions);
    if let Some(planets) = &planets {
        crate::planet::share::share(planets, &mut lan.regions);
    }
    let mut state = Snapshot {
        epoch: e.lan.epoch,
        tick: e.lan.tick,
        game_ns: (e.run_time(time.elapsed_secs_f64()) * 1e9).max(0.) as u64,
        paused: e.paused,
        dimension: u8::from(dimension.0 == blockloom_core::scene::Mode::ThreeD),
        scene,
        regions: e.lan.regions.clone(),
        seats: e
            .lan
            .host
            .as_ref()
            .map(|host| {
                host.seats()
                    .into_iter()
                    .map(|(_, seat)| {
                        let applied = if changed_scene {
                            0
                        } else {
                            host.input_tick(seat)
                        };
                        let state = if changed_scene
                            || host.input_continuity(seat) == Some(InputContinuity::Live)
                        {
                            seat_motor(seat, applied)
                        } else {
                            // No guest replay against an expired or filtered baseline.
                            blockloom_net::game::SeatState {
                                input_tick: applied,
                                ..default()
                            }
                        };
                        (seat, state)
                    })
                    .collect()
            })
            .unwrap_or_default(),
        held: held
            .filter(|held| !held.0.is_empty())
            .and_then(|held| serde_json::to_vec(&*held).ok())
            .filter(|held| held.len() <= blockloom_net::game::MAX_HELD)
            .unwrap_or_default(),
        sky: planets.map_or_else(Vec::new, |p| crate::planet::share::sky(&p)),
        headsets: crate::vr_player::everybody()
            .into_iter()
            .map(|seen| {
                let stand = stands.as_ref().and_then(|s| s.0.get(&seen.seat));
                let stand = stand.filter(|stand| stand.on);
                (seen.seat, super::headset::encode_player(stand, &seen))
            })
            .collect(),
        ..Default::default()
    };
    let dt = time.timestep().as_secs_f32();
    for (entity, reset, id, t, pose, visible, v2, v3, tint) in &actors {
        let Some(actor) = e.actor(&id.0) else {
            continue;
        };
        let reset_tick = reset.map_or_else(
            || {
                commands.entity(entity).insert(LastReset(state.tick));
                state.tick
            },
            |r| r.0,
        );
        let t = pose.map_or(t, |p| &p.0);
        let mut data = [0.; 16];
        data[..3].copy_from_slice(&t.translation.to_array());
        data[3..7].copy_from_slice(&t.rotation.to_array());
        data[7..10].copy_from_slice(&t.scale.to_array());
        if let Some(v) = v3 {
            data[10..13].copy_from_slice(&v.linear.to_array());
            data[13..16].copy_from_slice(&v.angular.to_array());
        }
        if let Some(v) = v2 {
            data[10..12].copy_from_slice(&v.linear.to_array());
            data[15] = v.angular;
        }
        // Motors and blocks can move an actor without setting Rapier velocity.
        if let Some(prev) = e.lan.host.as_ref().and_then(|host| host.last_actor(&id.0))
            && prev.reset_tick == reset_tick
        {
            let delta = t.translation - Vec3::from_slice(&prev.pose[..3]);
            if data[10..13] == [0.; 3] && delta.length() <= super::snap_distance(dimension.0) {
                data[10..13].copy_from_slice(&(delta / dt).to_array());
            }
            let rotation = Quat::from_slice(&prev.pose[3..7]);
            if data[13..16] == [0.; 3] && t.rotation != rotation {
                let turn = (t.rotation * rotation.inverse()).to_scaled_axis();
                data[13..16].copy_from_slice(&(turn / dt).to_array());
            }
        }
        if e.paused || reset_tick == state.tick {
            data[10..].fill(0.);
        }
        let mut presentation = serde_json::json!({
            "name": actor.name, "visual": actor.visual(), "parent": e.parents.get(&id.0),
            "created": e.spawned.contains_key(&id.0) && !e.clones.contains_key(&id.0),
            "arrived": e.arrived.get(&id.0),
            "speech": e.speech.get(&id.0),
            "controller": blockloom_core::physics::controller::spec_of(&id.0).map(|s|s.enabled),
            "parts": crate::server::roster::parts(&e, &id.0),
        });
        if let Some(tint) = tint {
            presentation["tint"] = serde_json::json!(tint);
        }
        let appearance = serde_json::to_vec(&presentation).expect("actor presentation serializes");
        state.actors.insert(
            id.0.clone(),
            ActorState {
                id: id.0.clone(),
                template: e.clones.get(&id.0).cloned().unwrap_or_else(|| id.0.clone()),
                pose: data,
                reset_tick,
                visible: *visible != Visibility::Hidden,
                appearance,
            },
        );
    }
    if let Some((endpoint, build, max_peers)) = e.lan.requested.take() {
        let opts = ServerOptions {
            max_peers,
            #[cfg(test)]
            impairment: e.lan.impairment,
            ..Default::default()
        };
        let opened = match (endpoint, e.lan.is_dedicated()) {
            (HostEndpoint::Local(bind), true) => LanHost::dedicated(bind, build, state, opts),
            (HostEndpoint::Local(bind), false) => LanHost::open(bind, build, state, opts),
            (HostEndpoint::Relay(pass), true) => {
                LanHost::dedicated_relay(&pass, build, state, opts)
            }
            (HostEndpoint::Relay(pass), false) => LanHost::relayed(&pass, build, state, opts),
        };
        match opened {
            Ok(host) => {
                e.lan.host = Some(host);
                super::report(&e, None);
            }
            Err(error) => report_failure(&mut e, error),
        }
    } else if e.lan.host.is_some() {
        #[cfg(test)]
        {
            e.lan.captured_at = Some(Instant::now());
        }
        let effects = std::mem::take(&mut e.lan.effects);
        let tick = e.lan.tick;
        let h = e.lan.host.as_mut().expect("checked above");
        let mut result = h.publish(state);
        if result.is_ok() && !effects.is_empty() {
            result = serde_json::to_vec(&effects)
                .map_err(|err| err.to_string())
                .and_then(|bytes| h.publish_effects(tick, &bytes));
        }
        if let Err(error) = result {
            close(&mut e);
            report_failure(&mut e, error);
        }
    }
}

fn report_failure(e: &mut Engine, error: String) {
    Arc::make_mut(&mut e.lan.lobby).error = Some(error.clone());
    if e.lan.plugin_server {
        e.lan.failure = Some(error.clone());
    }
    super::report(e, Some(error));
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_net::game::Invite;

    fn host_for_copy(e: &mut Engine) -> ([u8; 32], Instant) {
        let host = LanHost::open(
            "127.0.0.1:0".parse().unwrap(),
            [1; 32],
            Snapshot::default(),
            ServerOptions::default(),
        )
        .unwrap();
        let fingerprint = host.invite().fingerprint.0;
        e.lan.host = Some(host);
        (fingerprint, Instant::now() + Duration::from_secs(60))
    }

    #[test]
    fn expired_grips_wait_for_tracked_neutral() {
        use blockloom_core::sense::VrPoseSense;
        let mut grip = RemoteGrip::default();
        let closed = VrPoseSense {
            tracked: true,
            grip: 1.,
            trigger: 0.8,
            ..default()
        };
        let mut hand = closed;
        grip.expire();
        grip.sample(&mut hand);
        assert_eq!(hand, closed);
        grip.expire();
        grip.expire();
        grip.sample(&mut VrPoseSense::default());
        grip.sample(&mut hand);
        assert_eq!(hand, VrPoseSense { grip: 0., ..closed });
        hand.grip = crate::grab::OPEN;
        grip.sample(&mut hand);
        hand = closed;
        grip.sample(&mut hand);
        assert_eq!(hand, closed);
    }

    #[test]
    fn dedicated_headsets_include_the_first_guest_and_drop_disconnected_players() {
        use blockloom_core::sense::{VrSense, vr, vr_seats};
        let headset = |height| VrSense {
            on: true,
            height,
            ..default()
        };
        publish_headsets(true, vec![(0, headset(1.5)), (16, headset(1.8))]);
        assert_eq!(vr_seats(), [0, 16]);
        assert_eq!(vr(0).height, 1.5);
        assert_eq!(vr(16).height, 1.8);
        publish_headsets(true, vec![(16, headset(1.8))]);
        assert!(!vr(0).on);
        assert!(vr(16).on);
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut e = Engine::new(rx, blockloom_core::scene::Mode::ThreeD);
        host_for_copy(&mut e);
        blockloom_core::sense::publish_vr(0, headset(1.6));
        close(&mut e);
        assert!(vr(0).on);
        assert!(!vr(16).on);
        assert_eq!(vr_seats(), [0]);
        publish_headsets(true, vec![]);
        assert!(!vr(0).on);
    }

    #[test]
    fn android_share_holds_only_the_copied_empty_room_once() {
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut e = Engine::new(rx, blockloom_core::scene::Mode::TwoD);
        let copy = host_for_copy(&mut e);
        foreground(&mut e, false, Some(copy));
        foreground(&mut e, false, None);
        assert!(status(&e).locked);
        foreground(&mut e, true, None);
        assert!(status(&e).open && !status(&e).locked);
        foreground(&mut e, false, None);
        assert!(!status(&e).open);
        assert!(e.lan.draining.is_empty());

        host_for_copy(&mut e);
        foreground(&mut e, false, Some(copy));
        assert!(!status(&e).open);
        let copy = host_for_copy(&mut e);
        lock(&mut e, true);
        foreground(&mut e, false, Some(copy));
        foreground(&mut e, true, None);
        assert!(!status(&e).open);
        let copy = host_for_copy(&mut e);
        foreground(&mut e, false, Some(copy));
        e.lan.held_until = Some(Instant::now());
        foreground(&mut e, true, None);
        assert!(!status(&e).open);
    }

    #[test]
    fn android_suspend_closes_a_room_if_a_guest_just_joined() {
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut e = Engine::new(rx, blockloom_core::scene::Mode::TwoD);
        let copy = host_for_copy(&mut e);
        let host = e.lan.host.as_mut().unwrap();
        let mut guest = blockloom_net::game::LanClient::connect(
            host.invite().clone(),
            [1; 32],
            Default::default(),
        )
        .unwrap();
        let end = Instant::now() + Duration::from_secs(8);
        while host.guests().is_empty() {
            host.poll();
            guest.poll().unwrap();
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(1));
        }
        foreground(&mut e, false, Some(copy));
        assert!(!status(&e).open);
        assert!(e.lan.draining.is_empty());
    }

    #[test]
    fn private_commands_are_filtered_before_encoding_and_on_receipt() {
        use crate::server::for_guests;
        use blockloom_core::vm::Effect;
        for effect in [
            Effect::SaveVariable {
                actor: "me".into(),
                name: "key".into(),
                clear: false,
            },
            Effect::SwitchSaveSlot {
                actor: "me".into(),
                slot: "my saves".into(),
            },
            Effect::DeleteSaveSlot {
                actor: "me".into(),
                slot: "slot".into(),
            },
            Effect::PluginCall {
                actor: "me".into(),
                plugin: "local".into(),
                block: "write".into(),
                args: vec![],
            },
            Effect::Error {
                actor: "me".into(),
                message: "private path".into(),
            },
        ] {
            assert!(!for_guests(&effect));
        }
        for verb in crate::server::LAN_VERBS {
            assert!(!for_guests(&Effect::Verb {
                actor: "me".into(),
                verb: verb.to_string(),
                args: vec![]
            }));
        }
        assert!(for_guests(&Effect::Say {
            actor: "me".into(),
            text: "hello".into()
        }));
    }

    #[test]
    fn co_op_editor_and_export_can_join_each_other() {
        use blockloom_core::{pack::GamePack, physics::sample, scene::Mode};
        use blockloom_protocol::{EditorMessage, decode, encode};
        for mode in [Mode::TwoD, Mode::ThreeD] {
            let mut project = sample::build("lan-co-op", "Players", mode).unwrap();
            let first = project.active_scene.clone();
            project.add_scene("Lobby", Some(mode));
            project.default_scene = first;
            let root = std::env::temp_dir().join(format!("loom-join-{}", project.id));
            std::fs::create_dir_all(&root).unwrap();
            let mut pack = GamePack::new(project.clone());
            pack.bind_multiplayer(&root).unwrap();
            let mut player =
                GamePack::from_json(&serde_json::to_string(&pack).unwrap(), "game.pack")
                    .unwrap()
                    .project;
            player.active_scene = player.boot_scene_id();
            let message = encode(&EditorMessage::Load {
                project: Box::new(project),
                dir: Some(root.display().to_string()),
            });
            let EditorMessage::Load { project, dir } =
                decode::<EditorMessage>(&message).unwrap().unwrap()
            else {
                unreachable!()
            };
            let (_tx, rx) = std::sync::mpsc::channel();
            let mut engine = Engine::new(rx, mode);
            engine.project = *project;
            engine.project_dir = dir.map(Into::into);
            prepare(&mut engine);
            std::fs::remove_dir_all(root).unwrap();
            assert_eq!(
                engine.lan.settings.packed_content,
                player.multiplayer.packed_content
            );
            assert_eq!(engine.lan.build, content_hash(&player), "{mode:?}");
            player.scenes[0].actors[0].name.push('!');
            assert_ne!(engine.lan.build, content_hash(&player));
        }
    }

    #[test]
    fn a_following_player_uses_the_servers_build_without_local_signing_details() {
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut e = Engine::new(rx, blockloom_core::scene::Mode::TwoD);
        e.project.multiplayer.enabled = true;
        let packaged = content_hash(&e.project);
        e.authority = false;
        e.project.android.key_alias = "test".to_string();
        e.project.android.keystore = "/local/upload.jks".to_string();
        e.project.android.version_code = 42;
        prepare(&mut e);
        assert_ne!(e.lan.build, [0; 32]);
        assert_eq!(packaged, e.lan.build);
        e.project.multiplayer.packed_content = Some("aa".repeat(32));
        assert_ne!(content_hash(&e.project), packaged);
        e.project.multiplayer.packed_content = None;
        e.project.name.push('!');
        assert_ne!(content_hash(&e.project), packaged);
    }

    #[test]
    fn a_join_target_is_a_number_a_name_or_an_invite() {
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut e = Engine::new(rx, blockloom_core::scene::Mode::TwoD);
        let invite = |port: u16| {
            Invite::decode(&format!(
                "blockloom-lan/1|127.0.0.1:{port}|{}|{}|{}",
                "ab".repeat(32),
                "cd".repeat(32),
                "ef".repeat(32)
            ))
            .unwrap()
        };
        e.lan.heard = vec![
            Heard {
                name: "Pond on 10.0.0.2".into(),
                invite: invite(7001),
            },
            Heard {
                name: "Pond on 10.0.0.3".into(),
                invite: invite(7002),
            },
        ];
        assert!(resolve_join(&e, "2").unwrap().contains(":7002|"));
        assert!(
            resolve_join(&e, "pond on 10.0.0.2")
                .unwrap()
                .contains(":7001|")
        );
        let typed = invite(9).encode();
        assert_eq!(resolve_join(&e, &format!(" {typed} ")).unwrap(), typed);
        let missing = resolve_join(&e, "3").unwrap_err();
        assert!(missing.contains(": "), "names the fix: {missing}");
    }
}

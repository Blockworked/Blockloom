pub(crate) mod dedicated;
mod regions;
#[cfg(feature = "plugins")]
pub(crate) use regions::sync_apply_calls;

use super::*;
use crate::engine::{ActorId, Dimension, PhysicsPose};
use bevy::prelude::*;
use blockloom_net::ServerOptions;
use blockloom_net::announce::{Announcer, Heard, Listener};
use blockloom_net::game::{ActorState, LanHost, Region, SeatChange, Snapshot, build_hash};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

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
    dedicated: bool,
    failure: Option<String>,
    settings: blockloom_core::multiplayer::MultiplayerSettings,
    pub(super) host: Option<LanHost>,
    draining: Vec<(LanHost, Instant)>,
    requested: Option<(std::net::SocketAddr, [u8; 32], usize)>,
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
    /// Each plugin's last `sync.sections` generation and revision.
    synced: BTreeMap<String, (u64, u64)>,
    unsynced: BTreeSet<String>,
    /// This tick's effects, for guests that follow the host as clients.
    effects: Vec<blockloom_core::vm::Effect>,
    /// Seat actions held last tick, for their pressed and released edges.
    seat_held: BTreeMap<String, (u64, bool)>,
    // Each assignment gets a new generation, even if a seat is reused between ticks.
    assignments: Assignments,
    last_assignment: u64,
    /// This run's content hash: what a host's invite carries and a guest
    /// must match.
    build: [u8; 32],
    announcer: Option<Announcer>,
    listener: Option<Listener>,
    heard: Vec<Heard>,
}

/// Keep the reset on the entity so a replacement with the same id starts fresh.
#[derive(Component)]
struct LastReset(u64);

impl Session {
    #[cfg(feature = "plugins")]
    pub(crate) fn dedicated(&self) -> bool {
        self.dedicated
    }

    #[cfg(feature = "plugins")]
    pub(crate) fn stop_error(&mut self, reason: String) {
        if self.dedicated {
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
    if lan.dedicated
        && let Some(plugin) = lan.unsynced.first()
    {
        lan.failure = Some(format!(
            "{plugin} stopped syncing: use a package with working section replication"
        ));
        return;
    }
    for (plugin, answer) in answers {
        if lan.dedicated && !dedicated::valid_batch(&answer, lan.synced.get(&plugin).copied()) {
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
                Err(why) if lan.dedicated => {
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
            address: Some(h.invite().address.to_string()),
            invite: Some(h.invite().encode()),
            guests: h.guests(),
            error: None,
        },
        None => LanSessionStatus {
            enabled: e.lan.settings.enabled,
            max_guests: e.lan.settings.max_guests,
            ..Default::default()
        },
    }
}

/// The player numbers seated guests hold (2 and up).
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
    let base = super::base_action(name, player);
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

/// What a host and its guests must agree on: the engine and the document.
pub fn content_hash(project: &blockloom_core::project::Project) -> [u8; 32] {
    let mut content =
        format!("blockloom-{}-lan-spectator-1\n", env!("CARGO_PKG_VERSION")).into_bytes();
    content.extend(serde_json::to_vec(project).expect("a project serializes"));
    build_hash(&content)
}

/// This run's content hash as hex, the trusted build a guest joins with.
pub fn own_build(e: &Engine) -> String {
    e.lan.build.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn begin(e: &mut Engine) {
    #[cfg(feature = "plugins")]
    ASSIGNMENTS.set(None);
    e.lan.settings = e.project.multiplayer.clone();
    e.lan.build = content_hash(&e.project);
    e.lan.heard.clear();
    // Listening is quiet when the port can't be shared: no games are found.
    e.lan.listener = (e.lan.settings.enabled && !e.lan.dedicated)
        .then(|| Listener::new(e.lan.build).ok())
        .flatten();
    e.lan.regions.clear();
    e.lan.synced.clear();
    e.lan.unsynced.clear();
    super::report(e, None);
}

pub fn open(e: &mut Engine, bind: &str, max_guests: usize) {
    let result = (|| {
        if !e.running {
            return Err("Start the game before opening LAN".into());
        }
        if !e.lan.settings.enabled {
            return Err("Enable multiplayer in Project settings, then start a new run".into());
        }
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
        let bind: std::net::SocketAddr = bind
            .parse()
            .map_err(|_| "Use a numeric interface IP and port, such as 192.168.1.5:7777")?;
        if bind.ip().is_unspecified() || bind.ip().is_multicast() || !(1..=16).contains(&max_guests)
        {
            return Err("Select a specific interface and 1 to 16 guests".into());
        }
        e.lan.requested = Some((bind, build, max_guests));
        Ok(())
    })();
    super::report(e, result.err());
}

pub fn close(e: &mut Engine) {
    e.lan.requested = None;
    e.lan.announcer = None;
    if let Some(mut host) = e.lan.host.take() {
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

pub fn register(app: &mut App) {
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

/// Seated guests' actions as their players' copies, with edges, once a
/// tick on the server, so blocks and motors read them like a local pad.
fn apply_seat_input(
    mut e: NonSendMut<Engine>,
    mut views: ResMut<crate::server::SeatViews>,
    mut motor_steps: ResMut<crate::motor::SeatSteps>,
) {
    motor_steps.0.clear();
    let mut headsets = Vec::new();
    if !e.running || e.lan.host.is_none() {
        if !e.lan.seat_held.is_empty() {
            let cleared = std::mem::take(&mut e.lan.seat_held)
                .into_keys()
                .map(|name| (name, Default::default()))
                .collect();
            blockloom_core::sense::publish_seats(Vec::new(), cleared);
        }
        views.0.retain(|seat, _| *seat == 0);
        return;
    }
    #[cfg(test)]
    {
        e.lan.applied_at = Some(Instant::now());
    }
    // Each seat's guest ticks for this host tick, in order, or the last one
    // again when the next hasn't come.
    let mut stepped = BTreeMap::new();
    if let Some(host) = &mut e.lan.host {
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
            if samples.is_empty() {
                samples.extend(host.input(seat).cloned());
            }
            let vr = super::headset::decode(host.headset(seat));
            headsets.extend(vr.filter(|vr| vr.on).map(|vr| (seat, vr)));
            stepped.insert(seat, samples);
        }
    }
    blockloom_core::sense::publish_vr_seats(headsets);
    if let Some(host) = &e.lan.host {
        views.0.retain(|seat, _| *seat == 0);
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
        .filter(|a| a.player > 0)
        .map(|a| (a.name.clone(), a.player))
        .collect();
    for (name, player) in defs {
        let Some(samples) = stepped.get(&player) else {
            if e.lan.seat_held.remove(&name).is_some() {
                actions.push((name, Default::default()));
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

fn keep_effects(mut e: NonSendMut<Engine>, effects: Res<crate::engine::PendingEffects>) {
    if e.lan.host.is_some() {
        // A late go-to would move a guest twice. The pose carries the reset.
        let shared = effects.0.iter().filter(|effect| {
            !matches!(effect, blockloom_core::vm::Effect::GoTo { .. })
            && !matches!(effect, blockloom_core::vm::Effect::Verb { verb, .. } if crate::server::LAN_VERBS.contains(&verb.as_str()))
        });
        e.lan.effects.extend(shared.cloned());
    }
}

fn apply_joins(e: &mut Engine, changes: Vec<SeatChange>) {
    use blockloom_core::vm::Event;
    for change in changes {
        match change {
            SeatChange::Joined(seat) => {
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
    for (h, _) in &mut e.lan.draining {
        h.poll();
    }
    e.lan
        .draining
        .retain(|(h, start)| !h.is_drained() && start.elapsed() < Duration::from_secs(1));
    if let Some(h) = &mut e.lan.host {
        h.poll();
        let changes = h.take_seat_changes();
        apply_joins(&mut e, changes);
        let Some(h) = &mut e.lan.host else { return };
        let guests = h.guests();
        if guests != e.lan.last_guests {
            e.lan.last_guests = guests;
            super::report(&e, None);
        }
        if !e.lan.dedicated && e.lan.settings.announce && e.lan.announcer.is_none() {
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
}

/// The address `open game to LAN` binds: this machine's LAN address, or
/// loopback with no network, on the project's port.
fn host_address(e: &Engine) -> String {
    let ip = blockloom_net::announce::lan_address()
        .unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
    std::net::SocketAddr::new(ip, e.lan.settings.port).to_string()
}

/// A `join LAN game` target as an invite: a number from the games found,
/// a game's name, or an invite already.
fn resolve_join(e: &Engine, target: &str) -> Result<String, String> {
    let target = target.trim();
    if target.starts_with("blockloom-lan/") {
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
    if !e.authority || e.lan.dedicated {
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
                if let Some(error) = status(&e).error {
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
    blockloom_core::sense::publish_lan(games, hosting);
}

fn capture(
    mut commands: Commands,
    mut e: NonSendMut<Engine>,
    dimension: Res<Dimension>,
    time: Res<Time<Fixed>>,
    held: Option<Res<crate::grab::HeldNow>>,
    stands: Option<Res<crate::vr_player::VrStands>>,
    actors: Query<(
        Entity,
        Option<&LastReset>,
        &ActorId,
        &Transform,
        Option<&PhysicsPose>,
        &Visibility,
        Option<&bevy_rapier2d::prelude::Velocity>,
        Option<&bevy_rapier3d::prelude::Velocity>,
    )>,
) {
    if !e.running {
        close(&mut e);
        e.lan.requested = None;
        return;
    }
    if e.rebuild || e.starting {
        return;
    }
    if e.lan.host.is_none() && e.lan.requested.is_none() {
        return;
    }
    let scene = e.project.active_scene().name.clone();
    if e.lan.scene != scene {
        e.lan.epoch += 1;
        e.lan.scene = scene.clone();
        // A new scene starts its plugins' worlds over.
        e.lan.regions.clear();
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
                    .map(|(_, seat)| (seat, seat_motor(seat, host.input_tick(seat))))
                    .collect()
            })
            .unwrap_or_default(),
        held: held
            .filter(|held| !held.0.is_empty())
            .and_then(|held| serde_json::to_vec(&*held).ok())
            .filter(|held| held.len() <= blockloom_net::game::MAX_HELD)
            .unwrap_or_default(),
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
    for (entity, reset, id, t, pose, visible, v2, v3) in &actors {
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
        let appearance=serde_json::to_vec(&serde_json::json!({"name":actor.name,"visual":actor.visual(),"parent":e.parents.get(&id.0)})).expect("actor presentation serializes");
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
    if let Some((bind, build, max_peers)) = e.lan.requested.take() {
        match LanHost::open(
            bind,
            build,
            state,
            ServerOptions {
                max_peers,
                #[cfg(test)]
                impairment: e.lan.impairment,
                ..Default::default()
            },
        ) {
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
    if e.lan.dedicated {
        e.lan.failure = Some(error.clone());
    }
    super::report(e, Some(error));
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_net::game::Invite;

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

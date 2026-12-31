//! A headset player standing in the game as an actor with a `VrPlayer`.
//!
//! The simulation walks the actor's body around under their head and says
//! where that leaves their room (`VrStand`); the headset's client plays that
//! back smoothly (`VrTrack`) and stands the player's space there. A step the
//! player takes themselves never moves the room, so it shows with no delay
//! whatever the simulation is doing.

use crate::engine::{ActorId, Engine, PendingEffects};
use crate::grab::HeldNow;
use crate::motor::Teleported;
use crate::queries::QueryAccess;
use crate::verbs::calls;
use bevy::prelude::*;
use blockloom_core::grab::{Hand, HandPath, Pose};
use blockloom_core::physics::controller::{self, CharacterControllerSpec, MoveMode};
use blockloom_core::physics::motor::{self, Stature};
use blockloom_core::physics::query::{self, QueryFilter, QueryRequest, QueryShape, TriggerPolicy};
use blockloom_core::sense::{self, VrPoseSense, VrSense};
use blockloom_core::vm::Effect;
use blockloom_core::vr_player::{
    self as core, Aim, Aimer, Arc, Play, Room, Teleport, VrSticksSpec,
};
use std::collections::{BTreeMap, HashMap, VecDeque};

/// Where the simulation has a headset player, one fixed tick.
#[derive(
    Resource, Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize,
)]
pub struct VrStand {
    pub on: bool,
    /// The simulation's own count, so a client can play it back evenly.
    pub tick: u64,
    /// Bumped when the player starts out as an actor: a run, a scene, a
    /// respawned body.
    pub epoch: u32,
    /// Bumped when the game puts them somewhere else at once.
    pub jumps: u32,
    /// Which way the body faced when they started out.
    pub yaw: f32,
    /// Their floor, under where their walk around the room began. Only the
    /// game moves it.
    pub origin: [f32; 3],
    pub body: [f32; 3],
}

/// Where every headset player stands, by seat.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct VrStands(pub BTreeMap<u8, VrStand>);

/// The seat this world's own player has: 0, or a LAN guest's.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OwnSeat(pub u8);

/// Where a headset player's head, left and right hand are, for everybody
/// else to see: translation then rotation (x, y, z, w), and `None` for what
/// their headset doesn't see.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Seen {
    pub seat: u8,
    pub parts: [Option<[f32; 7]>; 3],
}

/// Every player in a headset now.
pub fn everybody() -> Vec<Seen> {
    let part = |pose: &VrPoseSense| {
        let ([x, y, z], [a, b, c, d]) = (pose.position, pose.rotation);
        pose.tracked.then_some([x, y, z, a, b, c, d])
    };
    let seen = |seat| {
        let vr = sense::vr(seat);
        let parts = [&vr.head, &vr.left, &vr.right].map(part);
        vr.on.then_some(Seen { seat, parts })
    };
    sense::vr_seats().into_iter().filter_map(seen).collect()
}

/// The player as the simulation follows them.
#[derive(Default)]
struct Walker {
    actor: String,
    entity: Option<Entity>,
    scene: u64,
    room: Room,
    aimer: Aimer,
    aim: Option<Aim>,
    /// How far a crouch on the stick has lowered their view.
    drop: f32,
}

#[derive(Resource, Default)]
pub(crate) struct Walkers(BTreeMap<u8, Walker>);

/// The only pairs that lose contact: what a closed hand holds, and the parts
/// of one creature's body.
#[derive(Resource, Default)]
pub(crate) struct HeldPairs(
    Vec<(String, String)>,
    /// Every actor of one body, by each of them.
    pub HashMap<String, std::sync::Arc<Vec<String>>>,
);

impl HeldPairs {
    pub fn items<'a>(&'a self, player: &'a str) -> impl Iterator<Item = &'a String> {
        self.0
            .iter()
            .filter(move |(p, _)| p == player)
            .map(|(_, i)| i)
            .chain(self.own(player))
    }

    /// The rest of the body an actor is part of.
    pub fn own<'a>(&'a self, actor: &str) -> impl Iterator<Item = &'a String> + use<'a> {
        self.1.get(actor).into_iter().flat_map(|body| body.iter())
    }

    pub fn holds(&self, player: &str, item: &str) -> bool {
        self.0.iter().any(|(p, i)| p == player && i == item)
            || match (self.1.get(player), self.1.get(item)) {
                (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                _ => false,
            }
    }
}

pub(crate) fn held_pairs(
    walkers: Res<Walkers>,
    held: Res<HeldNow>,
    carrying: Option<Res<crate::holds::Carrying>>,
    mut pairs: ResMut<HeldPairs>,
) {
    pairs.0.clear();
    // What a model carries in its own hand is no more in its way.
    let carried = carrying.iter().flat_map(|carrying| carrying.pairs());
    pairs
        .0
        .extend(carried.map(|(holder, prop)| (holder.to_owned(), prop.to_owned())));
    for item in &held.0 {
        // Both hands on one object always belong to the same seat.
        if let Some(((seat, _), _)) = item.hands.first()
            && let Some(player) = walkers.0.get(seat)
        {
            pairs.0.push((player.actor.clone(), item.actor.clone()));
        }
    }
}

/// The actors headsets play now, and how the sticks drive each one's motor.
#[derive(Resource, Default)]
pub struct Drives(HashMap<String, Option<bool>>);

/// What a player-owned motor may read of the project's actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reads {
    All,
    /// Jump, sprint and crouch, but no direction.
    Buttons,
    /// Nothing: the game moves this player its own way.
    Nothing,
}

impl Drives {
    /// The project's actions drive a headset player's motor only through the
    /// VR sticks. Without them it is the game's to drive.
    pub fn reads(&self, actor: &str) -> Reads {
        match self.0.get(actor) {
            None | Some(Some(true)) => Reads::All,
            Some(Some(false)) => Reads::Buttons,
            Some(None) => Reads::Nothing,
        }
    }
}

pub(crate) fn register_simulation(app: &mut App) {
    app.init_resource::<VrStands>()
        .init_resource::<Walkers>()
        .init_resource::<HeldPairs>()
        .init_resource::<Drives>()
        .add_systems(
            FixedUpdate,
            (
                whose.in_set(crate::simulation::SimStep::Sample),
                // Once LAN guests' poses are in.
                rebase
                    .in_set(Rebased)
                    .after(crate::simulation::SimStep::Sample)
                    .before(crate::simulation::SimStep::PluginInput)
                    .in_set(crate::world::SimulationSet)
                    .run_if(crate::simulation::is_authority),
                choose.in_set(crate::simulation::SimStep::Verbs),
                follow
                    .in_set(crate::simulation::SimStep::Common)
                    .after(crate::motor::latch_tick_input)
                    .before(crate::motor::drive_motors)
                    .run_if(crate::is_3d)
                    .run_if(crate::simulation::is_authority),
            ),
        )
        .add_systems(
            FixedPostUpdate,
            stand
                .after(crate::dim3::record_poses)
                .run_if(crate::simulation::is_authority),
        );
}

/// Where the hands were around the player's room lately, for how fast they
/// move them.
#[derive(Default)]
struct Paths {
    parts: [HandPath; 3],
    jumps: u32,
}

/// Where the headsets' poses are put where the simulation has their players.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rebased;

/// Notes whose headset each actor's blocks mean.
fn whose(engine: NonSend<Engine>) {
    core::publish_seats(seats_of(&engine));
}

/// The actors that are some player's own, with what hangs off them.
fn seats_of(engine: &Engine) -> HashMap<String, u8> {
    let mut seats = HashMap::new();
    let mut vr = ["VrPlayer", "VrWorn"].map(|kind| engine.attached.carriers(kind).peekable());
    if vr.iter_mut().all(|carriers| carriers.peek().is_none()) {
        return seats;
    }
    let kinds = ["VrPlayer", "CharacterMotor", "PlayerCamera", "VrWorn"];
    for id in kinds.into_iter().flat_map(|k| engine.attached.carriers(k)) {
        let Some(parts) = engine.actor(id).map(|actor| &actor.components) else {
            continue;
        };
        let seat = parts
            .vr_worn()
            .map(|worn| worn.player)
            .or_else(|| parts.character_motor().map(|motor| motor.player))
            .or_else(|| parts.vr_player().map(|player| player.player))
            .or_else(|| parts.player_camera().map(|camera| camera.player));
        seats.insert(id.clone(), seat.unwrap_or(0));
    }
    let hanging: Vec<(String, u8)> = engine
        .parents
        .keys()
        .filter(|id| !seats.contains_key(*id))
        .filter_map(|id| {
            let seat = engine.parents_of(id).find_map(|parent| seats.get(parent))?;
            Some((id.clone(), *seat))
        })
        .collect();
    seats.extend(hanging);
    seats
}

/// Puts each player's head and hands where the simulation has them now,
/// before any block reads them. Their client worked them out from where it
/// drew the player, a few ticks ago, and a game that pulls the player along
/// by a hand would chase its own tail through that delay.
fn rebase(
    // The snapshot is this thread's.
    _main: NonSend<Engine>,
    now: Res<VrStands>,
    time: Res<Time<Fixed>>,
    mut all: Local<BTreeMap<u8, Paths>>,
) {
    let seats = sense::vr_seats();
    all.retain(|seat, _| seats.contains(seat));
    for seat in seats {
        let mut vr = sense::vr(seat);
        if !vr.on {
            all.remove(&seat);
            continue;
        }
        let paths = all.entry(seat).or_default();
        let stand = now.0.get(&seat).filter(|stand| stand.on);
        if let Some(stand) = stand
            && let Some(sent) = vr.origin.replace(stand.origin)
        {
            let shift = Vec3::from(stand.origin) - Vec3::from(sent);
            for part in [&mut vr.head, &mut vr.left, &mut vr.right] {
                part.position = (Vec3::from(part.position) + shift).to_array();
            }
        }
        if std::mem::replace(&mut paths.jumps, vr.jumps) != vr.jumps {
            paths.parts = Default::default();
        }
        let from = Vec3::from(vr.origin.unwrap_or_default());
        for (part, path) in [&mut vr.head, &mut vr.left, &mut vr.right]
            .into_iter()
            .zip(&mut paths.parts)
        {
            if part.tracked {
                let at = crate::grab::to_core(Vec3::from(part.position) - from);
                path.push(time.elapsed_secs_f64(), Pose::new(at, default()));
            } else {
                path.clear();
            }
            part.velocity = path.velocity().0.to_array();
        }
        sense::publish_vr(seat, vr);
    }
}

/// Takes the settings a comfort menu changed, on the simulation and on the
/// headset's client alike.
fn choose(engine: NonSend<Engine>, effects: Res<PendingEffects>, mut run: Local<Option<f64>>) {
    let now = engine.running.then_some(engine.started_at);
    if *run != now {
        *run = now;
        core::reset();
    }
    for (me, args) in calls(&effects, "vr_set") {
        let setting = args.first().and_then(|a| a.as_str()).unwrap_or_default();
        let value = args.get(1).and_then(|a| a.as_f64()).unwrap_or(0.0);
        core::choose(core::seat_of(me), setting, value);
    }
}

/// The calls of a VR block that are about the player in `seat`.
pub fn calls_of<'a>(
    effects: &'a PendingEffects,
    verb: &'a str,
    seat: u8,
) -> impl Iterator<Item = &'a [serde_json::Value]> + 'a {
    calls(effects, verb)
        .filter(move |(me, _)| core::seat_of(me) == seat)
        .map(|(_, args)| args)
}

/// What a tick's blocks ask of the teleport being aimed. Says whether to
/// make it.
pub fn aim_by_verbs(effects: &PendingEffects, seat: u8, aim: &mut Option<Aim>) -> bool {
    for args in calls_of(effects, "vr_aim_teleport", seat) {
        *aim = Some(Aim {
            hand: Hand::parse(args.first().and_then(|a| a.as_str()).unwrap_or_default()),
            reach: (args.get(1).and_then(|a| a.as_f64()).unwrap_or(8.0) as f32).clamp(0.5, 100.0),
        });
    }
    if calls_of(effects, "vr_stop_aiming", seat).next().is_some() {
        *aim = None;
    }
    calls_of(effects, "vr_teleport", seat).next().is_some()
}

/// The actor a headset at `seat` plays, and how.
pub fn player_of(engine: &Engine, seat: u8) -> Option<(String, Play)> {
    let mut found: Vec<(&String, Play)> = engine
        .attached
        .carriers("VrPlayer")
        .filter(|id| engine.entities.contains_key(*id))
        .filter_map(|id| {
            let parts = &engine.actor(id)?.components;
            let player = *parts.vr_player().filter(|spec| spec.enabled)?;
            let theirs = parts
                .character_motor()
                .map_or(player.player == seat, |m| m.player == seat);
            let sticks = parts
                .vr_sticks()
                .filter(|sticks| sticks.enabled && engine.has_component(id, "VrSticks"))
                .copied();
            theirs.then_some((id, Play { player, sticks }))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(b.0));
    let (id, play) = found.first()?;
    Some(((*id).clone(), core::chosen(seat, *play)))
}

/// The stick that turns and teleports, and whose it is: the right one, or
/// either when the left has no walking to do.
pub fn free_stick(vr: &VrSense, spec: &VrSticksSpec) -> ([f32; 2], Hand) {
    let lean = |[x, y]: [f32; 2]| x.hypot(y);
    let (left, right) = (vr.left.stick, vr.right.stick);
    if !spec.walk && lean(left) > lean(right) {
        (left, Hand::Left)
    } else {
        (right, Hand::Right)
    }
}

fn controller_of(engine: &Engine, actor: &str) -> Option<CharacterControllerSpec> {
    controller::spec_of(actor).or_else(|| {
        engine
            .actor(actor)?
            .components
            .character_controller()
            .cloned()
    })
}

/// How far under an actor's place its player's floor is: what its controller
/// stands on (the capsule hovers its skin over that), or the bottom of its
/// look for a body of another kind.
fn feet(engine: &Engine, actor: &str, scale: Vec3) -> f32 {
    match controller_of(engine, actor) {
        Some(spec) => spec.center[1] - spec.height * 0.5 - spec.skin_width,
        None => engine
            .actor(actor)
            .map_or(0.0, |a| -crate::water::half_extents(a, scale).y),
    }
}

/// The curve a hand aims a teleport along, against the world as it stands.
/// `body` is where the actor is, `eyes` how high the player's eyes are.
pub fn aim(
    engine: &Engine,
    queries: &QueryAccess,
    (actor, body): (&str, Vec3),
    vr: &VrSense,
    held: &HeldNow,
    aim: &Aim,
) -> Arc {
    let spec = controller_of(engine, actor).unwrap_or_default();
    let filter = QueryFilter {
        triggers: TriggerPolicy::Ignore,
        // Not what the player carries.
        exclude_actors: held.actors().map(str::to_owned).collect(),
        ..QueryFilter::as_actor(actor)
    };
    let ray = |from: Vec3, to: Vec3| {
        let request = QueryRequest::Ray {
            from: from.to_array(),
            to: to.to_array(),
            all: false,
        };
        query::dispatch(&request, &filter, 1)
            .hits
            .into_iter()
            .next()
    };
    let hand: &VrPoseSense = match aim.hand {
        Hand::Left => &vr.left,
        Hand::Right => &vr.right,
    };
    let from = Vec3::from(hand.position);
    queries.scope(engine.contact_ticks, || {
        // A hand through a wall aims at nothing on the other side.
        if !hand.tracked || ray(body.with_y(vr.head.position[1]), from).is_some() {
            return Arc::default();
        }
        core::arc(
            crate::grab::to_core(from),
            core::Vec3::from_array(hand.forward),
            aim.reach,
            spec.slope_limit,
            |from, to| {
                let hit = ray(crate::grab::from_core(from), crate::grab::from_core(to))?;
                Some((
                    core::Vec3::from_array(hit.point),
                    core::Vec3::from_array(hit.normal),
                ))
            },
            |spot| {
                // The body over the reach of its feet, which a slope pokes into.
                let low = spec.step_offset.max(spec.radius * 0.45);
                let tall = (spec.height - low).max(spec.radius * 2.0);
                let shape = QueryShape::Capsule {
                    radius: spec.radius,
                    half_height: tall * 0.5 - spec.radius,
                    rotation: Quat::IDENTITY.to_array(),
                };
                let at = [spot.x, spot.y + low + tall * 0.5, spot.z];
                query::dispatch(&QueryRequest::Overlap { shape, at }, &filter, 1)
                    .hits
                    .is_empty()
            },
        )
    })
}

/// Walks the body to under the player's head, fits it to their height, and
/// makes the teleport they or the game aimed.
fn follow(
    mut commands: Commands,
    engine: NonSend<Engine>,
    queries: QueryAccess,
    held: Res<HeldNow>,
    transforms: Query<&Transform, With<ActorId>>,
    mut walkers: ResMut<Walkers>,
    mut drives: ResMut<Drives>,
    mut stands: ResMut<VrStands>,
    mut effects: ResMut<PendingEffects>,
) {
    let mut seats = sense::vr_seats();
    seats.extend(walkers.0.keys());
    seats.sort_unstable();
    seats.dedup();
    for seat in seats {
        let vr = sense::vr(seat);
        let playing = (engine.running && vr.on)
            .then(|| player_of(&engine, seat))
            .flatten()
            .and_then(|(actor, play)| {
                let entity = *engine.entities.get(&actor)?;
                let at = transforms.get(entity).ok()?;
                Some((actor, play, entity, *at))
            });
        let Some((actor, play, entity, at)) = playing else {
            if let Some(last) = walkers.0.remove(&seat) {
                motor::set_stature(&last.actor, None);
                core::publish_landing(seat, None);
                drives.0.remove(&last.actor);
            }
            continue;
        };
        if engine.paused {
            continue;
        }
        let now = stands.0.entry(seat).or_default();
        let same = walkers.0.get(&seat).is_some_and(|w| {
            w.actor == actor && w.entity == Some(entity) && w.scene == engine.scene_serial
        });
        if !same {
            let started = Walker {
                actor: actor.clone(),
                entity: Some(entity),
                scene: engine.scene_serial,
                ..default()
            };
            if let Some(last) = walkers.0.insert(seat, started) {
                drives.0.remove(&last.actor);
            }
            now.epoch = now.epoch.wrapping_add(1);
            now.yaw = at.rotation.to_euler(EulerRot::YXZ).0;
        }
        let walker = walkers.0.get_mut(&seat).expect("set above");

        let wanted = walker.room.follow(vr.walked);
        if wanted != [0.0; 2] {
            let step = Vec3::new(wanted[0], 0.0, wanted[1]);
            let went = if controller::has(&actor) {
                let went = queries.scope(engine.contact_ticks, || {
                    controller::move_call(&actor, MoveMode::Move, step.to_array())
                });
                [went.effective[0], went.effective[2]]
            } else {
                // Physics pushes a dynamic body back out of what it walks into.
                commands
                    .entity(entity)
                    .queue(move |mut entity: EntityWorldMut| {
                        if let Some(mut at) = entity.get_mut::<Transform>() {
                            at.translation += step;
                        }
                    });
                wanted
            };
            walker.room.went(wanted, went);
        }
        let stature = walker.room.stature(vr.height);
        motor::set_stature(
            &actor,
            stature.map(|height| Stature {
                height,
                crouched: walker.room.crouched(),
            }),
        );
        let sticks = play.sticks.map(|sticks| sticks.walk);
        if drives.0.insert(actor.clone(), sticks) != Some(sticks) {
            // Whatever the actions last asked for is over.
            motor::reset_input_boundary(&actor);
        }

        let mut go = aim_by_verbs(&effects, seat, &mut walker.aim);
        if let Some(sticks) = play.sticks {
            let (stick, hand) = free_stick(&vr, &sticks);
            let asked = if sticks.teleport {
                walker.aimer.step(stick)
            } else {
                Teleport::Rest
            };
            match asked {
                Teleport::Aim => {
                    walker.aim = Some(Aim {
                        hand,
                        reach: sticks.teleport_range,
                    });
                }
                // A stick lets go only of what it aimed.
                Teleport::Go => {
                    go = !motor::has(&actor) || motor::read_number(&actor, "grounded") > 0.5;
                    if !go {
                        walker.aim = None;
                    }
                }
                Teleport::Off => walker.aim = None,
                Teleport::Rest => {}
            }
        }
        let landing = walker.aim.and_then(|now| {
            let from = (actor.as_str(), at.translation);
            aim(&engine, &queries, from, &vr, &held, &now).landing
        });
        if go {
            walker.aim = None;
            if let Some(spot) = landing {
                let y = spot.y - feet(&engine, &actor, at.scale);
                effects.0.push(Effect::GoTo {
                    actor,
                    position: [spot.x, y, spot.z],
                });
            }
        }
        core::publish_landing(seat, landing.filter(|_| !go).map(|spot| spot.to_array()));
    }
}

/// How fast a crouch on the stick lowers the view, metres a second.
const DUCK_SPEED: f32 = 3.0;

/// Says where the tick left the players.
fn stand(
    engine: NonSend<Engine>,
    time: Res<Time<Fixed>>,
    mut walkers: ResMut<Walkers>,
    mut stands: ResMut<VrStands>,
    placed: Query<(&Transform, Option<Ref<Teleported>>), With<ActorId>>,
) {
    let most = DUCK_SPEED * time.timestep().as_secs_f32();
    // This machine's own player is always told, so taking the headset off
    // is news too.
    stands.0.entry(0).or_default();
    for (seat, now) in &mut stands.0 {
        now.tick += 1;
        let next = walkers.0.get_mut(seat).and_then(|walker| {
            let (at, moved) = placed.get(walker.entity?).ok()?;
            Some(stood(&engine, walker, at, moved, *now, most))
        });
        match next {
            Some(next) => *now = next,
            None => now.on = false,
        }
    }
}

/// Where a player stands with their actor at `at`.
fn stood(
    engine: &Engine,
    walker: &mut Walker,
    at: &Transform,
    moved: Option<Ref<Teleported>>,
    now: VrStand,
    most: f32,
) -> VrStand {
    let mut next = now;
    if moved.is_some_and(|moved| moved.is_changed()) {
        walker.room.gather();
        next.jumps = next.jumps.wrapping_add(1);
    }
    // Ducking themselves has already lowered their eyes.
    let ducked = motor::read_number(&walker.actor, "crouching") > 0.5 && !walker.room.crouched();
    let goal = if ducked {
        let height = |spec: Option<CharacterControllerSpec>| spec.map_or(0.0, |c| c.height);
        let full = engine
            .actor(&walker.actor)
            .and_then(|a| a.components.character_controller().cloned());
        (height(full) - height(controller_of(engine, &walker.actor))).max(0.0)
    } else {
        0.0
    };
    walker.drop += (goal - walker.drop).clamp(-most, most);
    let place = at.translation;
    let [x, z] = walker.room.origin([place.x, place.z]);
    let floor = place.y + feet(engine, &walker.actor, at.scale);
    next.on = true;
    next.origin = [x, floor - walker.drop, z];
    next.body = place.to_array();
    next
}

/// The simulation's ticks as the headset draws them: evenly, about a tick
/// late. They come from another thread at another rate than the display's,
/// and drawn as they arrive the whole world would judder.
#[derive(Resource, Debug, Default)]
pub struct VrTrack {
    ticks: VecDeque<VrStand>,
    /// Where it has got to, in ticks.
    clock: f64,
    shown: Option<(u32, u32)>,
    origin: Vec3,
    /// Where they stood in this world's last two fixed steps, which is what
    /// every other actor is drawn between.
    settled: [Vec3; 2],
}

/// Where to stand the player this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub origin: Vec3,
    pub body: Vec3,
    pub yaw: f32,
    /// They have just started out as this actor.
    pub fresh: bool,
    /// They have just been put somewhere else.
    pub jumped: bool,
}

/// How many ticks behind the newest it plays.
const BEHIND: f64 = 1.0;
/// Further off than this it starts over at the newest.
const LOST: f64 = 5.0;
/// How fast its clock closes on where it should be, a second.
const CATCH_UP: f64 = 2.0;

impl VrTrack {
    pub fn push(&mut self, stand: VrStand) {
        if self
            .ticks
            .back()
            .is_some_and(|last| last.tick >= stand.tick)
        {
            // Another server: its ticks count from the start.
            if self
                .ticks
                .back()
                .is_some_and(|last| last.tick == stand.tick)
            {
                return;
            }
            *self = Self::default();
        }
        if !stand.on {
            self.ticks.clear();
            self.shown = None;
            return;
        }
        self.ticks.push_back(stand);
        while self.ticks.len() > 16 {
            self.ticks.pop_front();
        }
    }

    /// Closes one of this world's fixed steps.
    pub fn settle(&mut self) {
        if let Some(newest) = self.ticks.back() {
            self.settled = [self.settled[1], Vec3::from(newest.origin)];
        }
    }

    /// How far on the player is among the other actors, drawn `alpha` between
    /// two steps, from where they are shown.
    pub fn ahead(&self, alpha: f32) -> Vec3 {
        self.settled[0].lerp(self.settled[1], alpha) - self.origin
    }

    /// Plays on `ticks` further, which took `seconds`.
    pub fn play(&mut self, ticks: f64, seconds: f64) -> Option<Shown> {
        let newest = self.ticks.back()?.tick as f64;
        let goal = newest - BEHIND;
        self.clock += ticks;
        let off = goal - self.clock;
        if self.shown.is_none() || off.abs() > LOST {
            self.clock = goal;
        } else {
            self.clock += off * (1.0 - (-CATCH_UP * seconds).exp());
        }
        self.clock = self.clock.min(newest);
        while self.ticks.len() > 1 && self.ticks[1].tick as f64 <= self.clock {
            self.ticks.pop_front();
        }
        let from = self.ticks[0];
        let to = self.ticks.get(1).copied().unwrap_or(from);
        let key = |s: &VrStand| (s.epoch, s.jumps);
        // A jump has no way there: it holds until it is there.
        let span = (to.tick - from.tick) as f64;
        let t = if span > 0.0 && key(&from) == key(&to) {
            ((self.clock - from.tick as f64) / span).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let last = self.shown.replace(key(&from));
        self.origin = Vec3::from(from.origin).lerp(Vec3::from(to.origin), t);
        Some(Shown {
            origin: self.origin,
            body: Vec3::from(from.body).lerp(Vec3::from(to.body), t),
            yaw: from.yaw,
            fresh: last.is_none_or(|(epoch, _)| epoch != from.epoch),
            jumped: last.is_some_and(|last| last != key(&from)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(tick: u64, x: f32) -> VrStand {
        VrStand {
            on: true,
            tick,
            origin: [x, 0.0, 0.0],
            body: [x, 0.9, 0.0],
            ..default()
        }
    }

    /// Plays ticks of a walk that come at 60 a second to a 90 Hz headset,
    /// two at a time now and then as threads have it.
    #[test]
    fn a_walk_plays_evenly_however_its_ticks_arrive() {
        let mut track = VrTrack::default();
        let mut sent = 0u64;
        let mut last: Option<f32> = None;
        let mut steps = Vec::new();
        for frame in 0..600u64 {
            let time = frame as f64 / 90.0;
            // Late by up to a tick, in a pattern of its own.
            let late = [0.0, 0.6, 0.2, 0.9][(frame % 4) as usize] / 60.0;
            while (sent + 1) as f64 / 60.0 <= time - late {
                sent += 1;
                track.push(at(sent, sent as f32 * 0.05));
            }
            let Some(shown) = track.play(60.0 / 90.0, 1.0 / 90.0) else {
                continue;
            };
            if let Some(last) = last.replace(shown.origin.x)
                && frame > 300
            {
                steps.push(shown.origin.x - last);
            }
        }
        // 3 m/s is 33 mm a frame.
        let even = 3.0 / 90.0;
        for step in &steps {
            assert!((step - even).abs() < even * 0.1, "{step} of {even}");
        }
    }

    #[test]
    fn a_jump_is_shown_at_once_and_said_once() {
        let mut track = VrTrack::default();
        for tick in 1..=3 {
            track.push(at(tick, 0.0));
        }
        let first = track.play(0.0, 0.01).unwrap();
        assert!(first.fresh && !first.jumped);
        track.push(VrStand {
            jumps: 1,
            ..at(4, 10.0)
        });
        track.push(VrStand {
            jumps: 1,
            ..at(5, 10.0)
        });
        let mut seen = Vec::new();
        for _ in 0..8 {
            let shown = track.play(0.5, 0.01).unwrap();
            assert!(shown.origin.x == 0.0 || shown.origin.x == 10.0);
            seen.push(shown.jumped);
        }
        assert_eq!(seen.iter().filter(|jumped| **jumped).count(), 1);
        assert_eq!(track.play(0.5, 0.01).unwrap().origin.x, 10.0);
    }

    #[test]
    fn a_new_server_starts_the_track_over() {
        let mut track = VrTrack::default();
        track.push(at(900, 5.0));
        assert!(track.play(0.0, 0.01).unwrap().fresh);
        track.push(at(1, 0.0));
        let shown = track.play(0.0, 0.01).unwrap();
        assert!(shown.fresh);
        assert_eq!(shown.origin.x, 0.0);
        track.push(VrStand::default());
        track.push(VrStand {
            tick: 2,
            ..default()
        });
        assert!(track.play(0.0, 0.01).is_none());
    }
}

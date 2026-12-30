//! Holding things in VR. A hand that closes its grip near a `Grabbable`
//! actor, or pointing at one that comes from afar, picks it up, carries it on
//! the fixed tick and throws it with the hand's speed when it opens. It runs where the simulation runs, from the
//! hand poses the headset's client sends in its sensors; the drawing world
//! is told what each hand holds (`HeldNow`) so it can draw it in the hand
//! without waiting for the next tick.

pub mod worn;

use crate::engine::{ActorId, Engine, PendingEffects};
use crate::queries::QueryAccess;
use crate::verbs::calls;
use bevy::prelude::*;
use bevy_rapier3d::prelude::{Collider, RigidBody, Sleeping, Velocity};
use blockloom_core::grab::{
    self as g, GrabPhase, GrabbableSpec, Hand, HandPath, HoldMode, Holding, OtherHand, Pose, Whose,
    between_hands, pointed_at, pull, throw_velocity,
};
use blockloom_core::physics::query::{self, QueryFilter, QueryRequest, TriggerPolicy};
use blockloom_core::sense::{self, VrPoseSense, VrSense};
use blockloom_core::vm::Event;
use std::collections::BTreeMap;

// Core keeps its own glam; these cross over.
pub(crate) fn to_core(v: Vec3) -> g::Vec3 {
    g::Vec3::from_array(v.to_array())
}

pub(crate) fn from_core(v: g::Vec3) -> Vec3 {
    Vec3::from_array(v.to_array())
}

pub(crate) fn quat_to_core(q: Quat) -> g::Quat {
    g::Quat::from_array(q.to_array())
}

pub(crate) fn quat_from_core(q: g::Quat) -> Quat {
    Quat::from_array(q.to_array())
}

pub(crate) fn pose_of_transform(translation: Vec3, rotation: Quat) -> Pose {
    Pose::new(to_core(translation), quat_to_core(rotation))
}

/// A grip squeezed past this closes the hand; it opens again below `OPEN`.
pub(crate) const CLOSE: f32 = 0.7;
pub(crate) const OPEN: f32 = 0.35;
/// How long something called from afar may get no nearer before it is let go,
/// seconds: it is stuck behind something, or waits at a hand that stays open.
const PATIENCE: f64 = 0.8;

/// An actor the players hold, as the drawing world needs it: whose hands are
/// on it, the first one first, and where it sits in each one's grip.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HeldPose {
    pub actor: String,
    pub how: OtherHand,
    /// Translation then rotation (x, y, z, w), in the grip's frame.
    pub hands: Vec<(Whose, [f32; 7])>,
}

fn numbers(pose: &Pose) -> [f32; 7] {
    let (p, r) = (pose.position, pose.rotation);
    [p.x, p.y, p.z, r.x, r.y, r.z, r.w]
}

fn from_numbers(o: &[f32; 7]) -> Pose {
    Pose::new(
        g::Vec3::new(o[0], o[1], o[2]),
        g::Quat::from_xyzw(o[3], o[4], o[5], o[6]).normalize(),
    )
}

impl HeldPose {
    /// Where the hands put it, from where each hand's grip is. `None` while
    /// a hand on it can't be seen.
    pub fn target(&self, grip: impl Fn(Whose) -> Option<Pose>) -> Option<Pose> {
        let mut holds = self.hands.iter().map(|(whose, offset)| {
            let grip = grip(*whose)?;
            Some((grip, from_numbers(offset)))
        });
        let (hand, offset) = holds.next()??;
        match holds.next() {
            None => Some(hand.then(&offset)),
            Some(second) => {
                let (other, there) = second?;
                Some(between_hands(self.how, (&hand, &offset), (&other, &there)))
            }
        }
    }
}

/// What the players hold this tick. Set by the simulation on the authority,
/// and on a following client from the server's tick.
#[derive(Resource, Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HeldNow(pub Vec<HeldPose>);

impl HeldNow {
    pub fn actors(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|held| held.actor.as_str())
    }
}

/// One hand, on the authority.
#[derive(Default)]
struct HandState {
    closed: bool,
    /// Let go by a block: it picks nothing up until its grip opens.
    spent: bool,
    path: HandPath,
    hold: Option<Hold>,
    coming: Option<Coming>,
    /// What closing it would pick up.
    pick: Option<Pick>,
}

/// An actor a hand could pick up: by touch, or from afar.
#[derive(Clone, Debug, PartialEq)]
struct Pick {
    actor: String,
    afar: bool,
}

struct Hold {
    actor: String,
    entity: Entity,
    offset: Pose,
    how: OtherHand,
    /// The player's other hand had it first.
    second: bool,
    /// The body type it had before an exact hold made it kinematic.
    was: Option<RigidBody>,
}

/// An actor on its way to a hand.
struct Coming {
    actor: String,
    entity: Entity,
    /// Called by a block, so it comes to an open hand as well.
    asked: bool,
    nearest: f32,
    since: f64,
}

/// One player's hands.
#[derive(Default)]
struct Pair {
    hands: [HandState; 2],
    jumps: (u32, u32),
}

/// Every player's hands, by seat.
#[derive(Resource, Default)]
pub struct Hands {
    seats: BTreeMap<u8, Pair>,
    /// The players put somewhere else at once this tick.
    leapt: Vec<u8>,
}

impl Hands {
    fn at(&mut self, (seat, hand): Whose) -> &mut HandState {
        &mut self.seats.entry(seat).or_default().hands[hand.index()]
    }

    /// Every hand with what it holds, the first on an actor before the second.
    fn holds(&self) -> Vec<(Whose, &Hold)> {
        let mut holds: Vec<(Whose, &Hold)> = self
            .seats
            .iter()
            .flat_map(|(seat, pair)| {
                let hands = Hand::BOTH.into_iter().zip(&pair.hands);
                hands.map(|(hand, state)| ((*seat, hand), state))
            })
            .filter_map(|(whose, state)| Some((whose, state.hold.as_ref()?)))
            .collect();
        holds.sort_by_key(|(_, hold)| hold.second);
        holds
    }

    fn now(&self) -> HeldNow {
        let mut now: Vec<HeldPose> = Vec::new();
        for (whose, hold) in self.holds() {
            let hand = (whose, numbers(&hold.offset));
            match now.iter_mut().find(|held| held.actor == hold.actor) {
                Some(held) => held.hands.push(hand),
                None => now.push(HeldPose {
                    actor: hold.actor.clone(),
                    how: hold.how,
                    hands: vec![hand],
                }),
            }
        }
        now.sort_by(|a, b| a.actor.cmp(&b.actor));
        HeldNow(now)
    }
}

pub fn register(app: &mut App) {
    app.init_resource::<HeldNow>();
}

pub(crate) fn register_simulation(app: &mut App) {
    app.init_resource::<Hands>()
        .init_resource::<HeldNow>()
        .add_systems(
            FixedUpdate,
            (reach, step, crate::vr_player::held_pairs, worn::wear)
                .chain()
                .in_set(crate::simulation::SimStep::ApplyEffects)
                .after(crate::physics_install::d3::apply_forces)
                .run_if(crate::is_3d)
                .run_if(crate::simulation::is_authority),
        );
}

fn pose_of(sense: &VrPoseSense) -> Pose {
    Pose::new(
        g::Vec3::from_array(sense.position),
        g::Quat::from_array(sense.rotation).normalize(),
    )
}

/// How far `point` is from the actor's surface: its colliders when it has
/// any, else its look's box.
fn distance(
    point: Vec3,
    entity: Entity,
    at: &GlobalTransform,
    children: Option<&Children>,
    colliders: &Query<(&Collider, &GlobalTransform)>,
    actor: &blockloom_core::project::Actor,
) -> f32 {
    let shapes = std::iter::once(entity)
        .chain(children.into_iter().flatten().copied())
        .filter_map(|e| colliders.get(e).ok());
    let mut nearest: Option<f32> = None;
    for (collider, place) in shapes {
        let (_, rotation, translation) = place.to_scale_rotation_translation();
        let d = collider.distance_to_point(translation, rotation, point, true);
        nearest = Some(nearest.map_or(d, |n: f32| n.min(d)));
    }
    nearest.unwrap_or_else(|| {
        let (scale, rotation, translation) = at.to_scale_rotation_translation();
        let half = crate::water::half_extents(actor, scale);
        let local = rotation.inverse() * (point - translation);
        (local.abs() - half).max(Vec3::ZERO).length()
    })
}

type Bodies<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Transform,
        &'static GlobalTransform,
        Option<&'static mut Velocity>,
        Option<&'static mut RigidBody>,
        Option<&'static mut Sleeping>,
        Option<&'static Children>,
        Option<&'static ChildOf>,
    ),
    With<ActorId>,
>;

/// Which grabbable actor each hand would pick up: the nearest it touches, or
/// else the one it points at that comes from afar.
fn reach(
    engine: NonSend<Engine>,
    queries: QueryAccess,
    mut hands: ResMut<Hands>,
    places: Query<(&GlobalTransform, Option<&Children>), With<ActorId>>,
    colliders: Query<(&Collider, &GlobalTransform)>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let mut ids: Vec<&String> = engine.attached.carriers("Grabbable").collect();
    ids.sort();
    let grabbable: Vec<_> = ids
        .into_iter()
        .filter_map(|id| {
            let spec = spec_of(&engine, id).filter(|spec| spec.enabled)?;
            let entity = *engine.entities.get(id)?;
            Some((
                id,
                spec,
                engine.actor(id)?,
                entity,
                places.get(entity).ok()?,
            ))
        })
        .collect();
    let held: Vec<String> = hands
        .holds()
        .into_iter()
        .map(|(_, hold)| hold.actor.clone())
        .collect();
    for seat in sense::vr_seats() {
        let vr = sense::vr(seat);
        for hand in Hand::BOTH {
            let pose = hand_of(&vr, hand);
            let state = hands.at((seat, hand));
            state.pick = None;
            if !vr.on || !pose.tracked || state.hold.is_some() || state.spent {
                continue;
            }
            let at = Vec3::from(pose.position);
            let near = grabbable
                .iter()
                .filter_map(|(id, spec, actor, entity, (place, children))| {
                    let d = distance(at, *entity, place, *children, &colliders, actor);
                    (d <= spec.reach).then_some((d, *id))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, actor)) = near {
                state.pick = Some(Pick {
                    actor: actor.clone(),
                    afar: false,
                });
                continue;
            }
            let along = g::Vec3::from(pose.forward);
            let mut far: Vec<(f32, &String, Vec3)> = grabbable
                .iter()
                .filter(|(id, spec, ..)| spec.far > 0.0 && !held.contains(id))
                .filter_map(|(id, spec, actor, _, (place, _))| {
                    let (scale, _, centre) = place.to_scale_rotation_translation();
                    let size = crate::water::half_extents(actor, scale).min_element();
                    let score = pointed_at(to_core(at), along, to_core(centre), size, spec.far)?;
                    Some((score, *id, centre))
                })
                .collect();
            far.sort_by(|a, b| a.0.total_cmp(&b.0));
            let seen = far
                .iter()
                .find(|(_, id, centre)| sees(&engine, &queries, at, *centre, id, &held));
            state.pick = seen.map(|(_, id, _)| Pick {
                actor: (*id).clone(),
                afar: true,
            });
        }
    }
}

/// Whether nothing but the players and what they hold stands between a hand
/// and an actor.
fn sees(
    engine: &Engine,
    queries: &QueryAccess,
    from: Vec3,
    to: Vec3,
    actor: &str,
    held: &[String],
) -> bool {
    let request = QueryRequest::Ray {
        from: from.to_array(),
        to: to.to_array(),
        all: true,
    };
    let filter = QueryFilter {
        triggers: TriggerPolicy::Ignore,
        ..QueryFilter::default()
    };
    let hits = queries.scope(engine.contact_ticks, || {
        query::dispatch(&request, &filter, 16).hits
    });
    let clear = |id: &str| {
        id == actor
            || held.iter().any(|held| held == id)
            || engine.actor(id).is_some_and(|actor| {
                let parts = &actor.components;
                parts.vr_worn().is_some() || parts.vr_player().is_some()
            })
    };
    hits.iter()
        .all(|hit| clear(&hit.actor) || engine.parents_of(&hit.actor).any(clear))
}

fn hand_of(vr: &VrSense, hand: Hand) -> VrPoseSense {
    match hand {
        Hand::Left => vr.left,
        Hand::Right => vr.right,
    }
}

/// Closes and opens the hands, carries what they hold and throws it.
#[allow(clippy::too_many_arguments)]
fn step(
    mut engine: NonSendMut<Engine>,
    effects: Res<PendingEffects>,
    time: Res<Time<Fixed>>,
    stands: Option<Res<crate::vr_player::VrStands>>,
    mut hands: ResMut<Hands>,
    mut now: ResMut<HeldNow>,
    mut bodies: Bodies,
    colliders: Query<(&Collider, &GlobalTransform)>,
    mut within: Local<Vec<(Whose, String)>>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let dt = time.timestep().as_secs_f32();
    let clock = time.elapsed_secs_f64();
    let word = |args: &[serde_json::Value], i: usize| {
        let word = args.get(i).and_then(|a| a.as_str());
        word.unwrap_or_default().to_owned()
    };
    let named = |me: &str, args: &[serde_json::Value]| {
        (
            blockloom_core::vr_player::seat_of(me),
            Hand::parse(&word(args, 0)),
        )
    };
    let asks = |verb: &str| -> Vec<(Whose, String)> {
        calls(&effects, verb)
            .map(|(me, args)| (named(me, args), word(args, 1)))
            .collect()
    };
    let (grabs, comes, drops) = (asks("vr_grab"), asks("vr_call"), asks("vr_drop"));
    let last = |asks: &[(Whose, String)], whose: Whose| {
        let found = asks.iter().rev().find(|(who, _)| *who == whose);
        found.map(|(_, actor)| actor.clone())
    };

    let seats = sense::vr_seats();
    // A player who left lets go of everything.
    for seat in hands.seats.keys().copied().collect::<Vec<_>>() {
        if !seats.contains(&seat) {
            for hand in Hand::BOTH {
                release(&mut engine, &mut hands, (seat, hand), &mut bodies, false);
            }
            hands.seats.remove(&seat);
        }
    }
    hands.leapt.clear();
    for &seat in &seats {
        let vr = sense::vr(seat);
        // A teleport or a snap turn takes the hands along, not at any speed.
        let stood = stands.as_ref().and_then(|stands| stands.0.get(&seat));
        let jumps = (vr.jumps, stood.map_or(0, |stand| stand.jumps));
        let pair = hands.seats.entry(seat).or_default();
        if std::mem::replace(&mut pair.jumps, jumps) != jumps {
            hands.leapt.push(seat);
        }
        let leapt = hands.leapt.contains(&seat);
        for hand in Hand::BOTH {
            let whose = (seat, hand);
            let sense = hand_of(&vr, hand);
            let tracked = vr.on && sense.tracked;
            let grip = pose_of(&sense);
            let state = hands.at(whose);
            if leapt || !tracked {
                state.path.clear();
            }
            if tracked {
                state.path.push(clock, grip);
            }
            let was_closed = state.closed;
            state.closed = tracked
                && if was_closed {
                    sense.grip > OPEN
                } else {
                    sense.grip >= CLOSE
                };
            if !state.closed {
                state.spent = false;
            }
            let opened = was_closed && !state.closed;
            let dropped = drops.iter().any(|(who, _)| *who == whose);
            // A held actor that went away, or stopped being grabbable, drops.
            let gone = state.hold.as_ref().is_some_and(|hold| {
                bodies.get(hold.entity).is_err() || !can_hold(&engine, &hold.actor)
            });
            state.coming = state.coming.take().filter(|coming| {
                tracked
                    && !dropped
                    && (coming.asked || !opened)
                    && bodies.contains(coming.entity)
                    && can_hold(&engine, &coming.actor)
            });
            state.spent |= dropped;
            if gone || opened || dropped || !tracked {
                let throw = tracked && !gone;
                release(&mut engine, &mut hands, whose, &mut bodies, throw);
            }
            let state = hands.at(whose);
            if let Some(actor) = last(&grabs, whose).filter(|_| tracked) {
                release(&mut engine, &mut hands, whose, &mut bodies, false);
                grab(
                    &mut engine,
                    &mut hands,
                    whose,
                    &actor,
                    grip,
                    true,
                    &mut bodies,
                );
            } else if let Some(actor) = last(&comes, whose).filter(|_| tracked) {
                call(&engine, state, &actor, true, clock);
            } else if state.closed && !was_closed && !state.spent && state.hold.is_none() {
                match state.pick.take() {
                    Some(pick) if pick.afar => call(&engine, state, &pick.actor, false, clock),
                    Some(pick) => {
                        grab(
                            &mut engine,
                            &mut hands,
                            whose,
                            &pick.actor,
                            grip,
                            false,
                            &mut bodies,
                        );
                    }
                    None => {}
                }
            }
            come(
                &mut engine,
                &mut hands,
                whose,
                grip,
                (clock, dt),
                &mut bodies,
                &colliders,
            );
        }
    }

    let next = hands.now();
    for held in &next.0 {
        let grip = |(seat, hand): Whose| Some(pose_of(&hand_of(&sense::vr(seat), hand)));
        let (Some(target), Some(&entity)) = (held.target(grip), engine.entities.get(&held.actor))
        else {
            continue;
        };
        let ((seat, _), _) = held.hands[0];
        if hands.leapt.contains(&seat) {
            put(entity, &target, &mut bodies);
        } else {
            carry(entity, &target, dt, &mut bodies);
        }
    }

    let held: Vec<(Whose, String)> = hands
        .holds()
        .into_iter()
        .map(|(whose, hold)| (whose, hold.actor.clone()))
        .collect();
    let mut reachable = Vec::new();
    for (&seat, pair) in &hands.seats {
        for (hand, state) in Hand::BOTH.into_iter().zip(&pair.hands) {
            if let Some(pick) = state.pick.as_ref().filter(|_| state.hold.is_none()) {
                reachable.push(((seat, hand), pick.actor.clone()));
            }
        }
    }
    // What is held already is nobody's to hear about.
    let mut news = reachable.clone();
    news.retain(|(_, id)| !held.iter().any(|(_, held)| held == id));
    let has = |list: &[(Whose, String)], id: &str| list.iter().any(|(_, other)| other == id);
    let mut say = |list: &[(Whose, String)], other: &[(Whose, String)], phase: GrabPhase| {
        for (i, ((_, hand), actor)) in list.iter().enumerate() {
            if !has(other, actor) && !has(&list[..i], actor) {
                let (actor, hand) = (actor.clone(), *hand);
                engine.fire(Event::Grab { actor, hand, phase });
            }
        }
    };
    say(&within, &news, GrabPhase::OutOfReach);
    say(&news, &within, GrabPhase::InReach);
    *within = news;
    g::publish(Holding { held, reachable });
    now.set_if_neq(next);
}

fn spec_of(engine: &Engine, actor: &str) -> Option<GrabbableSpec> {
    if !engine.has_component(actor, "Grabbable") {
        return None;
    }
    engine.actor(actor)?.components.grabbable().cloned()
}

fn can_hold(engine: &Engine, actor: &str) -> bool {
    spec_of(engine, actor).is_some_and(|spec| spec.enabled)
}

/// Has an actor come to a hand.
fn call(engine: &Engine, state: &mut HandState, actor: &str, asked: bool, clock: f64) {
    let (true, Some(&entity)) = (can_hold(engine, actor), engine.entities.get(actor)) else {
        return;
    };
    if state.hold.as_ref().is_some_and(|hold| hold.actor == actor) {
        return;
    }
    state.coming = Some(Coming {
        actor: actor.to_owned(),
        entity,
        asked,
        nearest: f32::INFINITY,
        since: clock,
    });
}

/// Brings what a hand called nearer, and into the hand once it closes on it.
fn come(
    engine: &mut Engine,
    hands: &mut Hands,
    whose: Whose,
    grip: Pose,
    (clock, dt): (f64, f32),
    bodies: &mut Bodies,
    colliders: &Query<(&Collider, &GlobalTransform)>,
) {
    let taken = |hands: &Hands, actor: &str| hands.holds().iter().any(|(_, h)| h.actor == actor);
    let Some(coming) = hands.at(whose).coming.take() else {
        return;
    };
    // Somebody caught it on the way, or this hand has something else.
    if hands.at(whose).hold.is_some() || taken(hands, &coming.actor) {
        return;
    }
    let (Some(spec), Some(actor)) = (spec_of(engine, &coming.actor), engine.actor(&coming.actor))
    else {
        return;
    };
    let Ok((_, at, _, _, _, children, _)) = bodies.get(coming.entity) else {
        return;
    };
    let at = *at;
    let away = distance(
        from_core(grip.position),
        coming.entity,
        &at,
        children,
        colliders,
        actor,
    );
    let mut coming = coming;
    if away <= spec.reach.max(0.05) && hands.at(whose).closed {
        let actor = coming.actor;
        grab(engine, hands, whose, &actor, grip, false, bodies);
        return;
    }
    if away < coming.nearest - 0.05 {
        coming.nearest = away;
        coming.since = clock;
    }
    if clock - coming.since > PATIENCE {
        return;
    }
    let (_, rotation, translation) = at.to_scale_rotation_translation();
    let here = pose_of_transform(translation, rotation);
    let goal = if spec.snap {
        grip.then(&spec.grip())
    } else {
        Pose::new(grip.position, here.rotation)
    };
    let left = goal.position.distance(here.position);
    let part = if left > 1e-4 {
        (g::come_speed(left) * dt / left).min(1.0)
    } else {
        1.0
    };
    let target = Pose::new(
        here.position.lerp(goal.position, part),
        here.rotation.slerp(goal.rotation, part),
    );
    carry(coming.entity, &target, dt, bodies);
    hands.at(whose).coming = Some(coming);
}

fn grab(
    engine: &mut Engine,
    hands: &mut Hands,
    whose: Whose,
    actor: &str,
    grip: Pose,
    asked: bool,
    bodies: &mut Bodies,
) {
    let Some(spec) = spec_of(engine, actor).filter(|spec| spec.enabled) else {
        return;
    };
    let Some(&entity) = engine.entities.get(actor) else {
        return;
    };
    if !bodies.contains(entity) {
        return;
    }
    let holders: Vec<Whose> = hands
        .holds()
        .into_iter()
        .filter(|(_, hold)| hold.actor == actor)
        .map(|(whose, _)| whose)
        .collect();
    let (seat, hand) = whose;
    let second = !asked && spec.other_hand != OtherHand::Takes && holders == [(seat, hand.other())];
    if !second {
        for holder in holders {
            release(engine, hands, holder, bodies, false);
        }
    }
    let Ok((_, at, _, body, sleeping, _, _)) = bodies.get_mut(entity) else {
        return;
    };
    let (_, rotation, translation) = at.to_scale_rotation_translation();
    let offset = if second {
        grip.relative(&pose_of_transform(translation, rotation))
    } else if spec.snap {
        spec.grip()
    } else if asked {
        // Put in the hand from afar: where it stands means nothing.
        Pose::new(
            g::Vec3::ZERO,
            grip.rotation.inverse() * quat_to_core(rotation),
        )
    } else {
        grip.relative(&pose_of_transform(translation, rotation))
    };
    let mut was = None;
    if let Some(mut body) = body {
        if spec.hold == HoldMode::Exact && *body == RigidBody::Dynamic {
            was = Some(*body);
            *body = RigidBody::KinematicPositionBased;
        }
        if let Some(mut sleeping) = sleeping {
            sleeping.sleeping = false;
        }
    }
    let state = hands.at(whose);
    state.coming = None;
    state.pick = None;
    state.hold = Some(Hold {
        actor: actor.to_owned(),
        entity,
        offset,
        how: spec.other_hand,
        second,
        was,
    });
    if !second {
        engine.fire(Event::Grab {
            actor: actor.to_owned(),
            hand,
            phase: GrabPhase::Grabbed,
        });
    }
}

/// Takes a hand off what it holds. The last one to let go throws it.
fn release(engine: &mut Engine, hands: &mut Hands, whose: Whose, bodies: &mut Bodies, throw: bool) {
    let (seat, hand) = whose;
    let state = hands.at(whose);
    let Some(hold) = state.hold.take() else {
        return;
    };
    let path = std::mem::take(&mut state.path);
    let other = hands.at((seat, hand.other()));
    if let Some(kept) = other.hold.as_mut().filter(|h| h.actor == hold.actor) {
        // The other hand has it to itself now, as it sits there.
        let vr = sense::vr(seat);
        let grip = |hand| pose_of(&hand_of(&vr, hand));
        let there = grip(hand.other());
        let mut ends = [(grip(hand), hold.offset), (there, kept.offset)];
        if hold.second {
            ends.swap(0, 1);
        }
        let [(a, x), (b, y)] = &ends;
        kept.offset = there.relative(&between_hands(hold.how, (a, x), (b, y)));
        kept.second = false;
        kept.was = kept.was.or(hold.was);
        hands.at(whose).path = path;
        return;
    }
    let scale = spec_of(engine, &hold.actor).map_or(1.0, |spec| spec.throw);
    if let Ok((_, at, velocity, body, _, _, _)) = bodies.get_mut(hold.entity) {
        if let (Some(mut body), Some(was)) = (body, hold.was) {
            *body = was;
        }
        if let Some(mut velocity) = velocity {
            let (linear, angular) = if throw {
                let (linear, angular) = path.velocity();
                let hand = path.last().unwrap_or(Pose::IDENTITY);
                throw_velocity(&hand, to_core(at.translation()), linear, angular, scale)
            } else {
                (g::Vec3::ZERO, g::Vec3::ZERO)
            };
            velocity.linear = from_core(linear);
            velocity.angular = from_core(angular);
        }
    }
    hands.at(whose).path = path;
    engine.fire(Event::Grab {
        actor: hold.actor,
        hand,
        phase: GrabPhase::Released,
    });
}

/// Puts a held body straight in the hand, through whatever is between.
fn put(entity: Entity, target: &Pose, bodies: &mut Bodies) {
    if let Ok((mut transform, _, velocity, _, _, _, None)) = bodies.get_mut(entity) {
        transform.translation = from_core(target.position);
        transform.rotation = quat_from_core(target.rotation);
        if let Some(mut velocity) = velocity {
            *velocity = Velocity::zero();
        }
    }
}

/// Moves a held actor to the hand: by velocity for a dynamic body, so it
/// collides on the way, and by place for everything else.
fn carry(entity: Entity, target: &Pose, dt: f32, bodies: &mut Bodies) {
    let Ok((mut transform, at, velocity, body, sleeping, _, parent)) = bodies.get_mut(entity)
    else {
        return;
    };
    let dynamic = body.as_deref() == Some(&RigidBody::Dynamic);
    if let (true, Some(mut velocity)) = (dynamic, velocity) {
        let (_, rotation, translation) = at.to_scale_rotation_translation();
        let (linear, angular) = pull(&pose_of_transform(translation, rotation), target, dt);
        velocity.linear = from_core(linear);
        velocity.angular = from_core(angular);
        if let Some(mut sleeping) = sleeping {
            sleeping.sleeping = false;
        }
        return;
    }
    // In its parent's frame, when it hangs off another actor: the parent is
    // what the last propagated pose says it was.
    let target = Transform::from_translation(from_core(target.position))
        .with_rotation(quat_from_core(target.rotation));
    let local = if parent.is_some() {
        let parent = at.to_matrix() * transform.to_matrix().inverse();
        Transform::from_matrix(parent.inverse() * target.to_matrix())
    } else {
        target
    };
    transform.translation = local.translation;
    transform.rotation = local.rotation.normalize();
}

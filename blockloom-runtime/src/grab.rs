//! Holding things in VR. A hand that closes its grip near a `Grabbable`
//! actor picks it up, carries it on the fixed tick and throws it with the
//! hand's speed when it opens. It runs where the simulation runs, from the
//! hand poses the headset's client sends in its sensors; the drawing world
//! is told what each hand holds (`HeldNow`) so it can draw it in the hand
//! without waiting for the next tick.

pub mod worn;

use crate::engine::{ActorId, Engine, PendingEffects};
use crate::verbs::calls;
use bevy::prelude::*;
use bevy_rapier3d::prelude::{Collider, RigidBody, Sleeping, Velocity};
use blockloom_core::grab::{
    self as g, GrabPhase, GrabbableSpec, Hand, HandPath, HoldMode, Pose, publish_held, pull,
    throw_velocity,
};
use blockloom_core::sense::VrPoseSense;
use blockloom_core::vm::Event;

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
const CLOSE: f32 = 0.7;
const OPEN: f32 = 0.35;

/// What one hand holds, as the drawing world needs it: whom, and where it
/// sits in the hand's grip.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HeldPose {
    pub actor: String,
    /// Translation then rotation (x, y, z, w), in the grip's frame.
    pub offset: [f32; 7],
}

impl HeldPose {
    pub fn pose(&self) -> Pose {
        let o = self.offset;
        Pose::new(
            g::Vec3::new(o[0], o[1], o[2]),
            g::Quat::from_xyzw(o[3], o[4], o[5], o[6]).normalize(),
        )
    }
}

/// What each hand holds this tick, left then right. Set by the simulation
/// on the authority, and on a following client from the server's tick.
#[derive(Resource, Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HeldNow(pub [Option<HeldPose>; 2]);

/// One hand, on the authority.
#[derive(Default)]
struct HandState {
    closed: bool,
    /// Let go by a block: it picks nothing up until its grip opens.
    spent: bool,
    path: HandPath,
    hold: Option<Hold>,
}

struct Hold {
    actor: String,
    entity: Entity,
    offset: Pose,
    /// The body type it had before an exact hold made it kinematic.
    was: Option<RigidBody>,
}

#[derive(Resource, Default)]
pub struct Hands([HandState; 2], (u32, u32));

pub fn register(app: &mut App) {
    app.init_resource::<HeldNow>();
}

pub(crate) fn register_simulation(app: &mut App) {
    app.init_resource::<Hands>()
        .init_resource::<HeldNow>()
        .add_systems(
            FixedUpdate,
            (step, worn::wear)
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

/// Closes and opens the hands, carries what they hold and throws it.
#[allow(clippy::too_many_arguments)]
fn step(
    mut engine: NonSendMut<Engine>,
    effects: Res<PendingEffects>,
    time: Res<Time<Fixed>>,
    stand: Option<Res<crate::vr_player::VrStand>>,
    mut hands: ResMut<Hands>,
    mut now: ResMut<HeldNow>,
    mut bodies: Bodies,
    colliders: Query<(&Collider, &GlobalTransform)>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let vr = blockloom_core::sense::read(|sensors| sensors.vr);
    // A teleport or a snap turn takes the hands along, not at any speed.
    let jumps = (vr.jumps, stand.map_or(0, |stand| stand.jumps));
    let leapt = std::mem::replace(&mut hands.1, jumps) != jumps;
    let dt = time.timestep().as_secs_f32();
    let clock = time.elapsed_secs_f64();
    let mut grabs: Vec<(Hand, String)> = Vec::new();
    for (_, args) in calls(&effects, "vr_grab") {
        let word = |i: usize| args.get(i).and_then(|a| a.as_str()).unwrap_or_default();
        grabs.push((Hand::parse(word(0)), word(1).to_owned()));
    }
    let drops: Vec<Hand> = calls(&effects, "vr_drop")
        .map(|(_, args)| Hand::parse(args.first().and_then(|a| a.as_str()).unwrap_or_default()))
        .collect();
    for hand in Hand::BOTH {
        let sense = if hand == Hand::Left {
            vr.left
        } else {
            vr.right
        };
        let state = &mut hands.0[hand.index()];
        let tracked = vr.on && sense.tracked;
        let grip = pose_of(&sense);
        if leapt {
            state.path.clear();
            if let Some(hold) = state.hold.as_ref().filter(|_| tracked) {
                put(hold, grip, &mut bodies);
            }
        }
        if tracked {
            state.path.push(clock, grip);
        } else {
            state.path.clear();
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
        // A held actor that went away, or stopped being grabbable, drops.
        let gone = state.hold.as_ref().is_some_and(|hold| {
            bodies.get(hold.entity).is_err() || !can_hold(&engine, &hold.actor)
        });
        let opened = was_closed && !state.closed;
        if gone || opened || drops.contains(&hand) || !tracked {
            let throw = tracked && !gone;
            release(&mut engine, hand, state, &mut bodies, throw);
            if drops.contains(&hand) {
                state.spent = true;
            }
        }
        let asked = grabs
            .iter()
            .rev()
            .find(|(h, _)| *h == hand)
            .map(|(_, a)| a.clone());
        if let Some(actor) = asked.filter(|_| tracked) {
            release(&mut engine, hand, state, &mut bodies, false);
            take_from_other(&mut engine, &mut hands.0, hand, &actor, &mut bodies);
            let state = &mut hands.0[hand.index()];
            grab(&mut engine, hand, state, &actor, grip, true, &mut bodies);
        } else if state.closed && !was_closed && !state.spent && state.hold.is_none() {
            let picked = nearest(&engine, from_core(grip.position), &bodies, &colliders);
            if let Some(actor) = picked {
                take_from_other(&mut engine, &mut hands.0, hand, &actor, &mut bodies);
                let state = &mut hands.0[hand.index()];
                grab(&mut engine, hand, state, &actor, grip, false, &mut bodies);
            }
        }
        let state = &mut hands.0[hand.index()];
        if let Some(hold) = &state.hold {
            carry(hold, grip, dt, &mut bodies);
        }
    }
    let held = |i: usize| {
        hands.0[i]
            .hold
            .as_ref()
            .map_or("", |hold| hold.actor.as_str())
            .to_owned()
    };
    publish_held(&held(0), &held(1));
    let next = HeldNow(std::array::from_fn(|i| {
        hands.0[i].hold.as_ref().map(|hold| HeldPose {
            actor: hold.actor.clone(),
            offset: {
                let p = hold.offset.position;
                let r = hold.offset.rotation;
                [p.x, p.y, p.z, r.x, r.y, r.z, r.w]
            },
        })
    }));
    if *now != next {
        *now = next;
    }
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

/// The grabbable actor nearest the hand that it reaches.
fn nearest(
    engine: &Engine,
    hand: Vec3,
    bodies: &Bodies,
    colliders: &Query<(&Collider, &GlobalTransform)>,
) -> Option<String> {
    let mut best: Option<(f32, String)> = None;
    for (id, &entity) in engine.entities.iter() {
        let Some(spec) = spec_of(engine, id).filter(|spec| spec.enabled) else {
            continue;
        };
        let Some(actor) = engine.actor(id) else {
            continue;
        };
        let Ok((_, at, _, _, _, children, _)) = bodies.get(entity) else {
            continue;
        };
        let d = distance(hand, entity, at, children, colliders, actor);
        if d <= spec.reach && best.as_ref().is_none_or(|(b, _)| d < *b) {
            best = Some((d, id.clone()));
        }
    }
    best.map(|(_, id)| id)
}

/// The other hand lets go of `actor` without throwing it, so this one can
/// take it.
fn take_from_other(
    engine: &mut Engine,
    hands: &mut [HandState; 2],
    hand: Hand,
    actor: &str,
    bodies: &mut Bodies,
) {
    let other = match hand {
        Hand::Left => Hand::Right,
        Hand::Right => Hand::Left,
    };
    let state = &mut hands[other.index()];
    if state.hold.as_ref().is_some_and(|hold| hold.actor == actor) {
        release(engine, other, state, bodies, false);
    }
}

fn grab(
    engine: &mut Engine,
    hand: Hand,
    state: &mut HandState,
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
    let Ok((_, at, _, body, sleeping, _, _)) = bodies.get_mut(entity) else {
        return;
    };
    let (_, rotation, translation) = at.to_scale_rotation_translation();
    let offset = if spec.snap {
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
    state.hold = Some(Hold {
        actor: actor.to_owned(),
        entity,
        offset,
        was,
    });
    engine.fire(Event::Grab {
        actor: actor.to_owned(),
        hand,
        phase: GrabPhase::Grabbed,
    });
}

fn release(
    engine: &mut Engine,
    hand: Hand,
    state: &mut HandState,
    bodies: &mut Bodies,
    throw: bool,
) {
    let Some(hold) = state.hold.take() else {
        return;
    };
    let scale = spec_of(engine, &hold.actor).map_or(1.0, |spec| spec.throw);
    if let Ok((_, at, velocity, body, _, _, _)) = bodies.get_mut(hold.entity) {
        if let (Some(mut body), Some(was)) = (body, hold.was) {
            *body = was;
        }
        if let Some(mut velocity) = velocity {
            let (linear, angular) = if throw {
                let (linear, angular) = state.path.velocity();
                let hand = state.path.last().unwrap_or(Pose::IDENTITY);
                throw_velocity(&hand, to_core(at.translation()), linear, angular, scale)
            } else {
                (g::Vec3::ZERO, g::Vec3::ZERO)
            };
            velocity.linear = from_core(linear);
            velocity.angular = from_core(angular);
        }
    }
    engine.fire(Event::Grab {
        actor: hold.actor,
        hand,
        phase: GrabPhase::Released,
    });
}

/// Puts a held body straight in the hand, through whatever is between.
fn put(hold: &Hold, grip: Pose, bodies: &mut Bodies) {
    let target = grip.then(&hold.offset);
    if let Ok((mut transform, _, velocity, _, _, _, None)) = bodies.get_mut(hold.entity) {
        transform.translation = from_core(target.position);
        transform.rotation = quat_from_core(target.rotation);
        if let Some(mut velocity) = velocity {
            *velocity = Velocity::zero();
        }
    }
}

/// Moves a held actor to the hand: by velocity for a dynamic body, so it
/// collides on the way, and by place for everything else.
fn carry(hold: &Hold, grip: Pose, dt: f32, bodies: &mut Bodies) {
    let target = grip.then(&hold.offset);
    let Ok((mut transform, at, velocity, body, sleeping, _, parent)) = bodies.get_mut(hold.entity)
    else {
        return;
    };
    let dynamic = body.as_deref() == Some(&RigidBody::Dynamic);
    if let (true, Some(mut velocity)) = (dynamic, velocity) {
        let (_, rotation, translation) = at.to_scale_rotation_translation();
        let (linear, angular) = pull(&pose_of_transform(translation, rotation), &target, dt);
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

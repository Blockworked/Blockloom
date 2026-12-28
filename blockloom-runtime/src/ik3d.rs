//! 3D model IK, laid over the animated pose each frame: feet set on the
//! ground under them (the hips dropping so the lower one reaches), a head
//! and eyes turned toward what `look at` names, and hands kept on what they
//! hold. The bones come from the Animation component's `ik`; the look target
//! and the holds are set on the tick and the pose fix is presentation, after
//! Bevy animates and before transforms propagate.

use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use blockloom_core::animation::ModelIk;
use blockloom_core::creature_motion::{
    self as creature, Flight, FlightInput, FlightSettings, Gait, GaitInput, GaitSettings, Lean,
    LeanSettings, Leg, Tail, TailInput, TailSettings,
};
use blockloom_core::foot_plant::{
    self as plant, FootInput, FootPlanter, GroundHit, PlantMode, PlantSettings, Support,
};
use blockloom_core::gaze::{Gaze, GazeSettings};
use blockloom_core::grab::{Hand, Pose};
use blockloom_core::limb;
use blockloom_core::physics::motor;
use blockloom_core::settle::Settle;
use blockloom_protocol::RuntimeMessage;
use serde_json::Value;

use crate::bridge;
use crate::engine::{ActorId, Engine, PendingEffects};
use crate::grab::{from_core, pose_of_transform, quat_from_core, to_core};
use crate::holds::{self, BodyHolds};
use crate::model::{ModelChild, ModelRig, RestPose};
use crate::verbs::calls;

/// What an actor's eyes and head look at, set by `look at`.
#[derive(Component, Debug, Clone, PartialEq)]
pub enum LookTarget {
    Actor(String),
    Point(Vec3),
}

/// `look_at`, `look_at_point`, `stop_looking` and `wag_tail`, on the tick.
pub fn apply_look_verbs(
    mut commands: Commands,
    effects: Res<PendingEffects>,
    engine: NonSend<Engine>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let number =
        |args: &[Value], at: usize| args.get(at).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    for verb in ["look_at", "look_at_point", "stop_looking", "wag_tail"] {
        for (actor, args) in calls(&effects, verb) {
            let Some(&entity) = engine.entities.get(actor) else {
                continue;
            };
            let mut target = commands.entity(entity);
            match verb {
                "look_at" => {
                    let named = args.first().and_then(Value::as_str).unwrap_or_default();
                    target.insert(LookTarget::Actor(named.to_string()));
                }
                "look_at_point" => {
                    target.insert(LookTarget::Point(Vec3::new(
                        number(args, 0),
                        number(args, 1),
                        number(args, 2),
                    )));
                }
                "wag_tail" => {
                    let amount = number(args, 0);
                    target.insert(TailWag(if amount.is_finite() {
                        amount.clamp(0.0, 1.0)
                    } else {
                        0.0
                    }));
                }
                _ => {
                    target.remove::<LookTarget>();
                }
            }
        }
    }
}

/// The bones `ModelIk` names, found once on the loaded scene, and how far
/// each fix is eased in.
#[derive(Component)]
pub struct IkBones {
    spec: ModelIk,
    /// Thigh, shin and foot of each leg.
    legs: Vec<[Entity; 3]>,
    hips: Option<Entity>,
    head: Option<Sight>,
    eyes: [Option<Sight>; 2],
    gaze: Gaze,
    /// What the gaze was on last frame.
    looked: Option<LookTarget>,
    arms: [Option<Arm>; 2],
    leg_weights: Vec<f32>,
    /// Where each foot is held, when `spec.plant` isn't Follow.
    planter: FootPlanter,
    /// The fixed clock when the planter, gait and tail last ticked.
    ticked_at: Option<std::time::Duration>,
    /// The tail's bones, root first, and how they sway.
    tail: Vec<Entity>,
    tail_motion: Tail,
    /// The legs' walk with no clip, made from the rest pose once `gait` is set.
    gait: Option<Gait>,
    /// Each wing's bones, root first, left then right, and how they flap.
    wings: [Vec<Entity>; 2],
    flight: Flight,
    /// How the hips sway when the body is shoved or speeds up.
    lean: Lean,
    /// The body's facing, position, rise speed and level velocity at the
    /// last tick.
    motion: Option<(Quat, Vec3, f32, Option<Vec3>)>,
    /// Each bone's local transform before the fixes, and the one they left.
    /// A bone still where the fixes left it had no clip this frame, so it
    /// goes back to its base instead of turning further.
    rest: Vec<(Entity, Option<(Transform, Transform)>)>,
}

/// A bone that faces somewhere: the head or an eye.
#[derive(Debug, Clone, Copy)]
struct Sight {
    bone: Entity,
    /// Ahead in the bone's own frame, from the pose the model stands in.
    ahead: Vec3,
}

/// An arm and what its hand is doing.
#[derive(Debug, Clone)]
struct Arm {
    /// Upper arm, forearm and hand.
    bones: [Entity; 3],
    /// The closed fist in the hand's frame, for an actor at scale 1.
    palm: Pose,
    /// Where a hand rests on something without a grip point, in the body's
    /// frame at scale 1.
    rests: Vec3,
    /// What it held last frame.
    held: Option<String>,
    /// Where the palm aimed last frame, in the body's frame.
    goal: Option<Vec3>,
    settle: Settle,
    /// How far the hand has turned to a grip, and that grip's turn in the
    /// body's frame.
    turned: f32,
    turn: Quat,
}

/// How fast a hand settles on a new hold, a second: it takes about 0.4 s.
const HAND_RATE: f32 = 14.0;
/// Seconds a hand takes to turn to a grip and back.
const HAND_TURN: f32 = 0.25;

/// How hard a model's tail wags, set by `wag tail`; without it the Animation
/// component's `tail_wag`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct TailWag(pub f32);

/// How long a fix takes to ease in or out, in seconds.
const EASE: f32 = 0.15;

/// How far above its sole height an animated ankle may be and still count
/// as down, in metres.
const STANCE_LIFT: f32 = 0.05;

/// The most simulation ticks a planter catches up in one frame.
const CATCH_UP: u32 = 8;

/// [`limb::two_bone`] in the renderer's own maths.
pub fn two_bone(a: Vec3, b: Vec3, c: Vec3, target: Vec3, bend: Vec3) -> (Quat, Quat) {
    let [a, b, c, target, bend] = [a, b, c, target, bend].map(to_core);
    let (first, second) = limb::two_bone(a, b, c, target, bend);
    (quat_from_core(first), quat_from_core(second))
}

fn to_plant(v: Vec3) -> plant::Vec3 {
    plant::Vec3::from_array(v.to_array())
}

/// `entity`'s world transform from the local ones up its parents, so a
/// pose just animated counts before transforms propagate.
fn global(
    entity: Entity,
    transforms: &Query<&mut Transform>,
    parents: &Query<&ChildOf>,
) -> Transform {
    let mut out = transforms.get(entity).copied().unwrap_or_default();
    let mut at = entity;
    while let Ok(parent) = parents.get(at) {
        at = parent.parent();
        out = transforms
            .get(at)
            .copied()
            .unwrap_or_default()
            .mul_transform(out);
    }
    out
}

fn parent_of(
    entity: Entity,
    transforms: &Query<&mut Transform>,
    parents: &Query<&ChildOf>,
) -> Transform {
    parents
        .get(entity)
        .map(|p| global(p.parent(), transforms, parents))
        .unwrap_or_default()
}

/// Turns `entity` by the world rotation `delta`.
fn turn(
    entity: Entity,
    delta: Quat,
    transforms: &mut Query<&mut Transform>,
    parents: &Query<&ChildOf>,
) {
    let parent = parent_of(entity, transforms, parents).rotation;
    if let Ok(mut local) = transforms.get_mut(entity) {
        local.rotation = (parent.inverse() * delta * parent * local.rotation).normalize();
    }
}

/// Sets `entity`'s world rotation.
fn face(
    entity: Entity,
    world: Quat,
    transforms: &mut Query<&mut Transform>,
    parents: &Query<&ChildOf>,
) {
    let parent = parent_of(entity, transforms, parents).rotation;
    if let Ok(mut local) = transforms.get_mut(entity) {
        local.rotation = (parent.inverse() * world).normalize();
    }
}

/// Moves `entity` by the world offset `delta`.
fn shift(
    entity: Entity,
    delta: Vec3,
    transforms: &mut Query<&mut Transform>,
    parents: &Query<&ChildOf>,
) {
    let parent = parent_of(entity, transforms, parents);
    if let Ok(mut local) = transforms.get_mut(entity) {
        local.translation +=
            (parent.rotation.inverse() * delta) / parent.scale.max(Vec3::splat(1e-5));
    }
}

fn report(actor: &str, message: String) {
    bridge::send(&RuntimeMessage::Error {
        actor: actor.to_string(),
        message,
    });
}

/// Finds the bones on a freshly loaded (or re-specced) model scene.
#[allow(clippy::too_many_arguments)]
fn find_bones(
    actor: &str,
    scene: Entity,
    spec: &ModelIk,
    rest: Option<&RestPose>,
    children: &Query<&Children>,
    names: &Query<&Name>,
    parents: &Query<&ChildOf>,
    transforms: &Query<&mut Transform>,
) -> IkBones {
    // A bone's place in the body's frame as the model stands at rest, before
    // the actor's own scale.
    let stands = |bone: Entity| {
        let own = |at: Entity| {
            rest.and_then(|rest| rest.0.get(&at).copied())
                .or_else(|| transforms.get(at).ok().copied())
                .unwrap_or_default()
        };
        let mut out = own(bone);
        let mut at = bone;
        while at != scene
            && let Ok(parent) = parents.get(at)
        {
            at = parent.parent();
            out = own(at).mul_transform(out);
        }
        out
    };
    // A file's rest pose can face another way than its clips do.
    let sides = children.iter_descendants(scene).filter_map(|bone| {
        let name = names.get(bone).ok()?;
        Some((name.as_str(), to_core(stands(bone).translation)))
    });
    let ahead = blockloom_core::skeleton::faces(sides).map_or(Quat::IDENTITY, |front| {
        Quat::from_rotation_arc(from_core(front), Vec3::NEG_Z)
    });
    let stands = |bone: Entity| Transform::from_rotation(ahead).mul_transform(stands(bone));
    let find = |wanted: &str| {
        children.iter_descendants(scene).find(|&entity| {
            names
                .get(entity)
                .is_ok_and(|name| name.as_str().eq_ignore_ascii_case(wanted))
        })
    };
    let named = |wanted: &str| {
        if wanted.is_empty() {
            return None;
        }
        let found = find(wanted);
        if found.is_none() {
            report(
                actor,
                format!("the model has no bone called \"{wanted}\" for its IK"),
            );
        }
        found
    };
    let mut legs = Vec::new();
    for foot in &spec.feet {
        let Some(foot) = named(foot) else {
            continue;
        };
        let shin = parents.get(foot).map(ChildOf::parent).ok();
        let thigh = shin.and_then(|shin| parents.get(shin).map(ChildOf::parent).ok());
        if let (Some(shin), Some(thigh)) = (shin, thigh) {
            legs.push([thigh, shin, foot]);
        }
    }
    let sight = |bone: Entity| Sight {
        bone,
        ahead: stands(bone).rotation.inverse() * Vec3::NEG_Z,
    };
    let arm = |hand: Hand| {
        let bone = named(spec.hand(hand))?;
        let forearm = parents.get(bone).ok()?.parent();
        let upper = parents.get(forearm).ok()?.parent();
        let [shoulder, elbow, wrist] = [upper, forearm, bone].map(stands);
        let knuckles: Vec<_> = children
            .get(bone)
            .into_iter()
            .flatten()
            .map(|&finger| to_core(stands(finger).translation))
            .collect();
        let palm = limb::palm(
            to_core(elbow.translation),
            &pose_of_transform(wrist.translation, wrist.rotation),
            &knuckles,
        );
        let reach = shoulder.translation.distance(elbow.translation)
            + elbow.translation.distance(wrist.translation);
        Some(Arm {
            bones: [upper, forearm, bone],
            palm,
            rests: from_core(limb::resting_place(to_core(shoulder.translation), reach)),
            held: None,
            goal: None,
            settle: Settle::default(),
            turned: 0.0,
            turn: Quat::IDENTITY,
        })
    };
    let mut bones = IkBones {
        spec: spec.clone(),
        leg_weights: vec![0.0; legs.len()],
        legs,
        hips: named(&spec.hips),
        head: named(&spec.head).map(sight),
        eyes: [&spec.left_eye, &spec.right_eye].map(|eye| named(eye).map(sight)),
        gaze: Gaze::default(),
        looked: None,
        arms: Hand::BOTH.map(arm),
        planter: FootPlanter::new(spec.feet.len()),
        ticked_at: None,
        tail_motion: Tail::new(spec.tail.len()),
        tail: spec.tail.iter().filter_map(|bone| named(bone)).collect(),
        gait: None,
        wings: [
            spec.left_wing
                .iter()
                .filter_map(|bone| named(bone))
                .collect(),
            spec.right_wing
                .iter()
                .filter_map(|bone| named(bone))
                .collect(),
        ],
        flight: Flight::new(),
        lean: Lean::default(),
        motion: None,
        rest: Vec::new(),
    };
    bones.tail_motion = Tail::new(bones.tail.len());
    let mut rest: Vec<Entity> = bones.legs.iter().flatten().copied().collect();
    rest.extend(bones.hips);
    rest.extend(
        bones
            .head
            .iter()
            .chain(bones.eyes.iter().flatten())
            .map(|s| s.bone),
    );
    rest.extend(bones.arms.iter().flatten().flat_map(|arm| arm.bones));
    rest.extend(bones.tail.iter().copied());
    rest.extend(bones.wings.iter().flatten().copied());
    rest.sort();
    rest.dedup();
    bones.rest = rest.into_iter().map(|bone| (bone, None)).collect();
    bones
}

/// How the body moved over the ticks just run, in its own frame.
#[derive(Debug, Clone, Copy, Default)]
struct Moved {
    /// Along its forward (-Z), metres per second.
    speed: f32,
    /// About its up axis, radians per second.
    turn_rate: f32,
    /// Along its up axis, metres per second squared.
    vertical_accel: f32,
    /// Along its up axis, metres per second.
    climb: f32,
    /// Toward its right (+X), metres per second.
    side: f32,
    /// Its level acceleration in its own frame (+X right, -Z forward),
    /// metres per second squared.
    accel: Vec3,
}

fn to_creature(v: Vec3) -> creature::Vec3 {
    creature::Vec3::from_array(v.to_array())
}

fn from_creature(v: creature::Vec3) -> Vec3 {
    Vec3::from_array(v.to_array())
}

/// How many fixed ticks have passed since `last`, and the tick's length;
/// one tick of `dt` with no fixed clock. A clock that went back is a new
/// run, so it counts one tick and says so.
fn fixed_ticks(
    fixed: Option<&Time<Fixed>>,
    last: &mut Option<std::time::Duration>,
    dt: f32,
) -> (u32, f32, bool) {
    let Some(fixed) = fixed else {
        return (1, dt, false);
    };
    let now = fixed.elapsed();
    let step = fixed.timestep();
    let ticks = match last.replace(now) {
        Some(last) => match now.checked_sub(last) {
            Some(gone) => (gone.as_secs_f64() / step.as_secs_f64().max(1e-9)).round() as u32,
            None => return (1, step.as_secs_f32(), true),
        },
        None => 1,
    };
    (ticks, step.as_secs_f32(), false)
}

/// Lays the IK over every IK'd model's animated pose.
#[allow(clippy::too_many_arguments)]
pub fn solve_ik(
    mut commands: Commands,
    time: Res<Time>,
    fixed: Option<Res<Time<Fixed>>>,
    engine: NonSend<Engine>,
    actors: Query<
        (
            Entity,
            &ActorId,
            &ModelChild,
            Option<&LookTarget>,
            Option<&TailWag>,
            Option<&BodyHolds>,
            Has<crate::ragdoll::GettingUp>,
        ),
        Without<crate::ragdoll::Ragdoll>,
    >,
    models: Query<&ModelChild>,
    mut rigs: Query<(Option<&mut IkBones>, Option<&RestPose>), With<ModelRig>>,
    children: Query<&Children>,
    names: Query<&Name>,
    parents: Query<&ChildOf>,
    mut transforms: Query<&mut Transform>,
    context: rp::ReadRapierContext,
) {
    let dt = time.delta_secs();
    let step = dt / EASE;
    let ease = |weight: &mut f32, on: bool| {
        *weight = (*weight + if on { step } else { -step }).clamp(0.0, 1.0);
    };
    let rapier = context.single().ok();
    for (entity, id, child, look, wag, holding, rising) in &actors {
        let Some(ik) = engine
            .actor(&id.0)
            .and_then(|a| a.components.animation())
            .filter(|_| engine.has_component(&id.0, "Animation"))
            .and_then(|spec| spec.ik.as_ref())
        else {
            continue;
        };
        // Someone it looks at is looked at in the face, where they have one.
        let aim = match look {
            Some(LookTarget::Point(point)) => Some(*point),
            Some(LookTarget::Actor(other)) => engine.entities.get(other).map(|&other| {
                let face = models
                    .get(other)
                    .ok()
                    .filter(|_| other != entity)
                    .and_then(|model| rigs.get(model.0).ok()?.0?.head);
                let at = face.map_or(other, |head| head.bone);
                global(at, &transforms, &parents).translation
            }),
            None => None,
        };
        let Ok((bones, rest)) = rigs.get_mut(child.0) else {
            continue;
        };
        let find = |transforms: &Query<&mut Transform>| {
            find_bones(
                &id.0, child.0, ik, rest, &children, &names, &parents, transforms,
            )
        };
        let Some(mut bones) = bones else {
            commands.entity(child.0).insert(find(&transforms));
            continue;
        };
        if bones.spec != *ik {
            *bones = find(&transforms);
        }
        let bones = &mut *bones;
        // Bones nothing animated since last frame go back to their pose
        // before the fixes, so a clipless model doesn't wind further each
        // frame and a clip still gets the fixes laid over it.
        for (bone, kept) in &mut bones.rest {
            let Ok(mut local) = transforms.get_mut(*bone) else {
                continue;
            };
            match *kept {
                Some((base, left))
                    if local.translation.abs_diff_eq(left.translation, 1e-6)
                        && local.rotation.abs_diff_eq(left.rotation, 1e-6) =>
                {
                    *local = base;
                }
                _ => *kept = Some((*local, *local)),
            }
        }
        let body = global(entity, &transforms, &parents);
        let up = body.rotation * Vec3::Y;

        // The planter, the gait and the tail advance once per simulation
        // tick, so how often the frame is drawn changes nothing.
        let (ticks, step, restarted) = fixed_ticks(fixed.as_deref(), &mut bones.ticked_at, dt);
        if restarted || rising {
            // A new run, or getting up from a ragdoll: nothing carries over.
            bones.planter.reset();
            bones.tail_motion.reset();
            bones.flight.reset();
            bones.lean.reset();
            if let Some(gait) = &mut bones.gait {
                gait.reset();
            }
            bones.motion = None;
        }
        let gone = (ticks.min(CATCH_UP) as f32 * step).max(1e-4);
        let motor_grounded = motor::has_reading(&id.0, "grounded")
            .then(|| motor::read_number(&id.0, "grounded") > 0.5);
        let grounded = motor_grounded.unwrap_or(true);
        let moved = (ticks > 0).then(|| {
            let height = body.translation.dot(up);
            let (moved, rise, level) = match bones.motion {
                Some((facing, at, last_rise, last_level)) => {
                    let rise = (height - at.dot(up)) / gone;
                    let (axis, angle) = (facing.inverse() * body.rotation).to_axis_angle();
                    let about_up = if angle.is_finite() {
                        axis.y * angle
                    } else {
                        0.0
                    };
                    let forward = body.rotation * Vec3::NEG_Z;
                    let right = body.rotation * Vec3::X;
                    let velocity = (body.translation - at) / gone;
                    let level = velocity - up * velocity.dot(up);
                    let accel = last_level.map_or(Vec3::ZERO, |last| {
                        body.rotation.inverse() * ((level - last) / gone)
                    });
                    let moved = Moved {
                        speed: velocity.dot(forward),
                        turn_rate: about_up / gone,
                        vertical_accel: (rise - last_rise) / gone,
                        climb: rise,
                        side: velocity.dot(right),
                        accel: Vec3::new(accel.x, 0.0, accel.z),
                    };
                    (moved, rise, Some(level))
                }
                None => (Moved::default(), 0.0, None),
            };
            bones.motion = Some((body.rotation, body.translation, rise, level));
            moved
        });

        // A clipless walk: where each foot would be if a clip put it there,
        // in the body's frame, and how far it lifts above its rest.
        let walk: Option<Vec<(Vec3, f32, bool)>> = bones.spec.gait.map(|spec| {
            let settings = GaitSettings {
                stride: spec.stride,
                lift: spec.lift,
                walk_speed: spec.walk_speed,
                trot_speed: spec.trot_speed,
                ..Default::default()
            };
            let gait = bones.gait.get_or_insert_with(|| {
                let rests: Vec<creature::Vec3> = bones
                    .legs
                    .iter()
                    .map(|leg| {
                        let ankle = global(leg[2], &transforms, &parents).translation;
                        to_creature(body.rotation.inverse() * (ankle - body.translation))
                    })
                    .collect();
                Gait::new(legs_for(&rests))
            });
            if let Some(moved) = moved {
                let input = GaitInput {
                    speed: moved.speed,
                    turn_rate: moved.turn_rate,
                    side: moved.side,
                };
                for _ in 0..ticks.min(CATCH_UP) {
                    gait.tick(&settings, gone / ticks.min(CATCH_UP) as f32, &input);
                }
            }
            gait.pose(&settings)
                .iter()
                .zip(gait.legs())
                .map(|(step, leg)| {
                    let at = body.translation + body.rotation * from_creature(step.foot);
                    (at, step.foot.y - leg.rest.y, step.in_stance)
                })
                .collect()
        });

        // Feet: the ground under each, then the hips down to the lower one.
        let mut ankles = Vec::with_capacity(bones.legs.len());
        let mut hits = Vec::with_capacity(bones.legs.len());
        for (i, leg) in bones.legs.iter().enumerate() {
            let walked = walk.as_ref().and_then(|walk| walk.get(i));
            let ankle = walked.map_or_else(
                || global(leg[2], &transforms, &parents).translation,
                |(at, _, _)| *at,
            );
            let reach = bones.spec.foot_reach;
            let hit = rapier.as_ref().and_then(|rapier| {
                let predicate =
                    |collider: Entity, _: &bevy_rapier3d::rapier::geometry::Collider| {
                        !owned_by(collider, entity, &parents)
                    };
                let filter = rp::QueryFilter::default()
                    .exclude_sensors()
                    .predicate(&predicate);
                let origin = ankle + up * reach;
                rapier.with_query_pipeline(filter, |pipeline| {
                    pipeline
                        .cast_ray(origin, -up, reach * 2.0 + bones.spec.foot_height, true)
                        .map(|(collider, toi)| (collider, origin - up * toi))
                })
            });
            // A walked foot sits on the ground under it, lifted by its step.
            let ankle = match (walked, hit) {
                (Some((_, lift, _)), Some((_, point))) => {
                    point + up * (bones.spec.foot_height + lift)
                }
                _ => ankle,
            };
            ankles.push(ankle);
            hits.push(hit);
        }
        // A walk needs to know when its feet are down, so Follow holds them
        // only then.
        let mode = match (bones.spec.plant, &walk) {
            (PlantMode::Follow, Some(_)) => PlantMode::PhaseGated,
            (mode, _) => mode,
        };
        let targets: Vec<Vec3> = if rising && mode != PlantMode::Follow {
            // Getting up from a ragdoll: nothing planted until the
            // animation has the body again.
            bones.leg_weights.fill(0.0);
            ankles.clone()
        } else if mode == PlantMode::Follow {
            let mut targets = Vec::with_capacity(ankles.len());
            for (i, (ankle, hit)) in ankles.iter().zip(&hits).enumerate() {
                let ground = hit.map(|(_, point)| point + up * bones.spec.foot_height);
                ease(&mut bones.leg_weights[i], ground.is_some());
                targets.push(ankle.lerp(ground.unwrap_or(*ankle), bones.leg_weights[i]));
            }
            targets
        } else {
            let settings = PlantSettings {
                mode,
                foot_height: bones.spec.foot_height,
                ease: EASE,
                ..Default::default()
            };
            // Whatever a foot stands on, as it is now, so a held foot rides it.
            let frame = |collider: Entity| {
                transforms.contains(collider).then(|| {
                    let at = global(collider, &transforms, &parents).compute_affine();
                    plant::Affine3A::from_cols_array(&at.to_cols_array())
                })
            };
            let inputs: Vec<FootInput> = ankles
                .iter()
                .zip(&hits)
                .enumerate()
                .map(|(i, (ankle, hit))| FootInput {
                    animated: to_plant(*ankle),
                    // A walked foot is down when its step says; an animated
                    // one while its sole is at the ground.
                    in_stance: match walk.as_ref().and_then(|walk| walk.get(i)) {
                        Some((_, _, down)) => *down && hit.is_some(),
                        None => hit.is_some_and(|(_, point)| {
                            (*ankle - point).dot(up) <= bones.spec.foot_height + STANCE_LIFT
                        }),
                    },
                    ground: hit.and_then(|(collider, point)| {
                        Some(GroundHit {
                            point: to_plant(point),
                            normal: to_plant(up),
                            support: Support {
                                id: collider.to_bits(),
                                transform: frame(collider)?,
                            },
                        })
                    }),
                })
                .collect();
            let supports = |support: u64| Entity::try_from_bits(support).and_then(frame);
            // Between ticks a held foot still follows its support as it is
            // now.
            let out = if ticks == 0 {
                bones.planter.pose(&inputs, &supports)
            } else {
                let mut out = Vec::new();
                for _ in 0..ticks.min(CATCH_UP) {
                    out = bones.planter.tick(
                        &settings,
                        step,
                        to_plant(body.translation),
                        to_plant(up),
                        grounded,
                        &inputs,
                        &supports,
                    );
                }
                out
            };
            for (weight, foot) in bones.leg_weights.iter_mut().zip(&out) {
                *weight = foot.weight;
            }
            out.iter()
                .map(|foot| Vec3::from_array(foot.target.to_array()))
                .collect()
        };
        if let Some(hips) = bones.hips {
            let drop = bones
                .legs
                .iter()
                .zip(&targets)
                .map(|(leg, target)| {
                    let ankle = global(leg[2], &transforms, &parents).translation;
                    (*target - ankle).dot(up)
                })
                .fold(0.0f32, f32::min);
            if drop < 0.0 {
                shift(hips, up * drop, &mut transforms, &parents);
            }
            // A shove or a burst of speed tips the hips, and the legs below
            // still reach their planted feet.
            if bones.spec.lean > 0.0 {
                let settings = LeanSettings {
                    max: bones.spec.lean.to_radians(),
                    ..Default::default()
                };
                if let Some(moved) = moved {
                    for _ in 0..ticks.min(CATCH_UP) {
                        bones.lean.tick(
                            &settings,
                            gone / ticks.min(CATCH_UP) as f32,
                            to_creature(moved.accel),
                        );
                    }
                }
                let tilt = from_quat(bones.lean.pose(&settings).rotation());
                let delta = body.rotation * tilt * body.rotation.inverse();
                turn(hips, delta, &mut transforms, &parents);
            }
        }
        for (leg, target) in bones.legs.iter().zip(&targets) {
            let [thigh, shin, foot] = *leg;
            let a = global(thigh, &transforms, &parents).translation;
            let b = global(shin, &transforms, &parents).translation;
            let foot_now = global(foot, &transforms, &parents);
            let (first, second) = two_bone(a, b, foot_now.translation, *target, Vec3::ZERO);
            turn(thigh, first, &mut transforms, &parents);
            turn(shin, second, &mut transforms, &parents);
            // The foot keeps the angle its animation gave it.
            face(foot, foot_now.rotation, &mut transforms, &parents);
        }

        // The tail, swaying on the tick from the body's own turns and falls.
        if bones.tail.len() >= 2 {
            if let Some(moved) = moved {
                let input = TailInput {
                    turn_rate: moved.turn_rate,
                    vertical_accel: moved.vertical_accel,
                    wag: wag.map_or(bones.spec.tail_wag, |w| w.0),
                };
                let settings = TailSettings {
                    sway: bones.spec.tail_sway.to_radians(),
                    ..Default::default()
                };
                for _ in 0..ticks.min(CATCH_UP) {
                    bones
                        .tail_motion
                        .tick(&settings, gone / ticks.min(CATCH_UP) as f32, &input);
                }
            }
            // The tail's rest direction in the body's frame, root to tip.
            let root = global(bones.tail[0], &transforms, &parents).translation;
            let tip = global(*bones.tail.last().unwrap(), &transforms, &parents).translation;
            let back = body.rotation.inverse() * (tip - root);
            if let Some(back) = back.try_normalize() {
                for (bone, bend) in bones.tail.iter().zip(bones.tail_motion.pose()) {
                    let local = from_quat(bend.rotation(creature::Vec3::Y, to_creature(back)));
                    let world = body.rotation * local * body.rotation.inverse();
                    turn(*bone, world, &mut transforms, &parents);
                }
            }
        }

        // Wings, flapping on the tick while the body is off the ground, and
        // the hips leaning into its turns and climbs.
        if let Some(spec) = bones.spec.flight {
            let airborne = match motor_grounded {
                Some(grounded) => !grounded,
                // With no motor to say, it perches when ground is close under it.
                None => !rapier.as_ref().is_some_and(|rapier| {
                    let predicate =
                        |collider: Entity, _: &bevy_rapier3d::rapier::geometry::Collider| {
                            !owned_by(collider, entity, &parents)
                        };
                    let filter = rp::QueryFilter::default()
                        .exclude_sensors()
                        .predicate(&predicate);
                    rapier.with_query_pipeline(filter, |pipeline| {
                        pipeline
                            .cast_ray(body.translation, -up, spec.perch, true)
                            .is_some()
                    })
                }),
            };
            let settings = FlightSettings {
                flap: spec.flap.to_radians(),
                frequency: spec.frequency,
                ..Default::default()
            };
            if let Some(moved) = moved {
                let input = FlightInput {
                    speed: moved.speed,
                    turn_rate: moved.turn_rate,
                    climb: moved.climb,
                    // Climbing takes full effort; a level flight flaps easy and
                    // a dive glides.
                    effort: (0.5 + moved.climb * 0.5).clamp(0.0, 1.0),
                    airborne,
                };
                for _ in 0..ticks.min(CATCH_UP) {
                    bones
                        .flight
                        .tick(&settings, gone / ticks.min(CATCH_UP) as f32, &input);
                }
            }
            let pose = bones.flight.pose(&settings);
            let (body_up, forward) = (creature::Vec3::Y, creature::Vec3::NEG_Z);
            let to_world =
                |local: creature::Quat| body.rotation * from_quat(local) * body.rotation.inverse();
            for wing in &bones.wings {
                let Some(&shoulder) = wing.first() else {
                    continue;
                };
                // The way the wing points at rest in the body's frame: along
                // its bones, or straight out to its side.
                let root = global(shoulder, &transforms, &parents).translation;
                let end = global(*wing.last().unwrap(), &transforms, &parents).translation;
                let along = body.rotation.inverse() * (end - root);
                let side = body.rotation.inverse() * (root - body.translation);
                let out = along
                    .try_normalize()
                    .or_else(|| Vec3::new(side.x, 0.0, 0.0).try_normalize());
                let Some(out) = out else {
                    continue;
                };
                let out = to_creature(out);
                turn(
                    shoulder,
                    to_world(pose.shoulder.rotation(body_up, forward, out)),
                    &mut transforms,
                    &parents,
                );
                if let Some(&tip) = wing.get(1) {
                    turn(
                        tip,
                        to_world(pose.tip.rotation(body_up, forward, out)),
                        &mut transforms,
                        &parents,
                    );
                }
            }
            if let Some(hips) = bones.hips {
                turn(
                    hips,
                    to_world(pose.lean(body_up, forward)),
                    &mut transforms,
                    &parents,
                );
            }
        }

        turn_gaze(bones, look, aim, &body, dt, &mut transforms, &parents);
        // A carried prop goes to its hand first, so the other can hold it.
        let holds = holding.map(|holding| &holding.0);
        for carried in [true, false] {
            for hand in Hand::BOTH {
                let hold = holds.and_then(|holds| holds[hand.index()].as_ref());
                if let Some(arm) = &mut bones.arms[hand.index()]
                    && hold.is_some_and(|hold| hold.carried) == carried
                {
                    reach_out(
                        arm,
                        hand,
                        hold,
                        &engine,
                        &body,
                        dt,
                        &mut transforms,
                        &parents,
                    );
                }
            }
        }

        for (bone, kept) in &mut bones.rest {
            if let (Some((_, left)), Ok(local)) = (kept.as_mut(), transforms.get(*bone)) {
                *left = *local;
            }
        }
    }
}

/// Turns the head and then the eyes toward `aim`, or back to the animation.
fn turn_gaze(
    bones: &mut IkBones,
    look: Option<&LookTarget>,
    aim: Option<Vec3>,
    body: &Transform,
    dt: f32,
    transforms: &mut Query<&mut Transform>,
    parents: &Query<&ChildOf>,
) {
    let new_target = bones.looked.as_ref() != look;
    if new_target {
        bones.looked = look.cloned();
    }
    let Some(head) = bones.head else {
        return;
    };
    if aim.is_none() && bones.gaze.is_resting() {
        return;
    }
    let settings = GazeSettings::of(&bones.spec);
    let has_eyes = bones.eyes.iter().any(Option::is_some);
    // Which way a bone faces and the way to the target, in the body's frame.
    let into = body.rotation.inverse();
    let facing = |sight: Sight, transforms: &Query<&mut Transform>| {
        let now = global(sight.bone, transforms, parents);
        let faces = to_core(into * (now.rotation * sight.ahead));
        (
            faces,
            aim.map(|aim| to_core(into * (aim - now.translation))),
        )
    };
    let turned =
        |from, to| body.rotation * Quat::from_rotation_arc(from_core(from), from_core(to)) * into;
    let (animated, to) = facing(head, transforms);
    let faces = bones
        .gaze
        .head(&settings, dt, animated, to, new_target, has_eyes);
    turn(head.bone, turned(animated, faces), transforms, parents);
    for (i, eye) in bones.eyes.iter().enumerate() {
        let Some(eye) = *eye else {
            continue;
        };
        let (animated, to) = facing(eye, transforms);
        let sees = bones.gaze.eye(i, &settings, dt, faces, animated, to);
        turn(eye.bone, turned(animated, sees), transforms, parents);
    }
}

/// Puts a hand on what it holds onto, puts what it carries in it, or eases
/// it back to the animation.
#[allow(clippy::too_many_arguments)]
fn reach_out(
    arm: &mut Arm,
    hand: Hand,
    hold: Option<&holds::BodyHold>,
    engine: &Engine,
    body: &Transform,
    dt: f32,
    transforms: &mut Query<&mut Transform>,
    parents: &Query<&ChildOf>,
) {
    let [upper, forearm, bone] = arm.bones;
    let size = body.scale.abs().max_element();
    // Where the palm is as the hand stands now.
    let palm_now = |transforms: &Query<&mut Transform>| {
        let wrist = global(bone, transforms, parents);
        let palm = Pose::new(arm.palm.position * size, arm.palm.rotation);
        pose_of_transform(wrist.translation, wrist.rotation).then(&palm)
    };
    let into = body.rotation.inverse();
    let to_body = |at: Vec3| into * (at - body.translation);
    let to_world = |at: Vec3| body.translation + body.rotation * at;

    let gripped = hold.filter(|hold| !hold.carried).and_then(|hold| {
        let (at, shape) = holds::place(engine, &hold.target, |target| {
            global(target, transforms, parents)
        })?;
        let near = to_world(arm.rests * size);
        Some((hold.target.clone(), shape.taken(&at, near)))
    });
    let held = gripped.as_ref().map(|(target, _)| target.clone());
    let animated = to_body(from_core(palm_now(transforms).position));
    let goal = match &gripped {
        Some((_, (at, _))) => to_body(*at),
        None => animated,
    };
    let was = arm.goal.replace(goal).unwrap_or(animated);
    if held != arm.held {
        arm.held = held;
        arm.settle.jump(to_core(was), to_core(goal));
    }
    let off = from_core(arm.settle.tick(dt, HAND_RATE));
    // A grip point turns the hand too; anywhere else it follows its forearm.
    let grip = gripped.as_ref().and_then(|(_, (_, turn))| *turn);
    if let Some(turn) = grip {
        arm.turn = into * turn;
    }
    let step = if grip.is_some() { dt } else { -dt };
    arm.turned = (arm.turned + step / HAND_TURN).clamp(0.0, 1.0);

    if gripped.is_some() || !arm.settle.is_done() {
        let target = to_world(goal + off);
        let bend = body.rotation * from_core(limb::elbow_way(hand));
        let [a, b] = [upper, forearm].map(|at| global(at, transforms, parents).translation);
        let palm = from_core(palm_now(transforms).position);
        let (first, second) = two_bone(a, b, palm, target, bend);
        turn(upper, first, transforms, parents);
        turn(forearm, second, transforms, parents);
        if arm.turned > 0.0 {
            // Turn the hand, then bend again so the palm is still there.
            let rides = global(bone, transforms, parents).rotation;
            let fist = body.rotation * arm.turn * quat_from_core(arm.palm.rotation).inverse();
            let share = arm.turned * arm.turned * (3.0 - 2.0 * arm.turned);
            let faces = rides.slerp(fist, share);
            let wrist = target - faces * from_core(arm.palm.position) * size;
            let [a, b, c] =
                [upper, forearm, bone].map(|at| global(at, transforms, parents).translation);
            let (first, second) = two_bone(a, b, c, wrist, bend);
            turn(upper, first, transforms, parents);
            turn(forearm, second, transforms, parents);
            face(bone, faces, transforms, parents);
        }
    }

    if let Some(hold) = hold.filter(|hold| hold.carried)
        && let Some(&prop) = engine.entities.get(&hold.target)
    {
        let at = palm_now(transforms).then(&holds::sits(engine, &hold.target));
        let parent = parent_of(prop, transforms, parents);
        if let Ok(mut local) = transforms.get_mut(prop) {
            let world = Transform::from_translation(from_core(at.position))
                .with_rotation(quat_from_core(at.rotation))
                .with_scale(local.scale);
            let placed = parent.compute_affine().inverse() * world.compute_affine();
            let placed = Transform::from_matrix(placed.into());
            local.translation = placed.translation;
            local.rotation = placed.rotation;
        }
    }
}

/// Whether `collider` is `entity` or anything under it.
fn owned_by(collider: Entity, entity: Entity, parents: &Query<&ChildOf>) -> bool {
    let mut at = collider;
    loop {
        if at == entity {
            return true;
        }
        match parents.get(at) {
            Ok(parent) => at = parent.parent(),
            Err(_) => return false,
        }
    }
}

fn from_quat(q: creature::Quat) -> Quat {
    Quat::from_array(q.to_array())
}

/// The legs of a clipless walk, from each foot's rest in the body's frame:
/// four feet walk and trot as a quadruped (left front, right front, left
/// hind, right hind), any other number step evenly in turn.
fn legs_for(rests: &[creature::Vec3]) -> Vec<Leg> {
    if let Ok(four) = <[creature::Vec3; 4]>::try_from(rests) {
        return Leg::quadruped(four);
    }
    let n = rests.len().max(1) as f32;
    rests
        .iter()
        .enumerate()
        .map(|(i, rest)| Leg {
            rest: *rest,
            walk: i as f32 / n,
            trot: i as f32 / n,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_head_turns_toward_its_target_within_the_limit_and_eases_in() {
        use crate::engine::InsertEngine;
        use blockloom_core::animation::AnimationSpec;
        use blockloom_core::components::ActorComponent;
        use blockloom_core::project::Actor;
        use blockloom_core::scene::{Mode, Visual};
        let (_sender, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::ThreeD);
        let mut actor = Actor::new(
            "Hero",
            Visual::Cuboid {
                color: "#FFFFFF".to_string(),
                size: [1.0, 1.0, 1.0],
            },
        );
        let spec: AnimationSpec =
            serde_json::from_str(r#"{"ik":{"head":"Head","look_limit":45}}"#).unwrap();
        actor
            .components
            .insert(ActorComponent::Animation { animation: spec });
        let id = actor.id.clone();
        engine
            .attached
            .insert(id.clone(), ["Animation".to_string()].into_iter().collect());
        engine.project.actors.push(actor);
        let mut app = App::new();
        app.add_plugins((TaskPoolPlugin::default(), bevy::time::TimePlugin));
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_secs_f32(0.05),
        ));
        let head = app
            .world_mut()
            .spawn((Name::new("head"), Transform::from_xyz(0.0, 1.6, 0.0)))
            .id();
        let scene = app
            .world_mut()
            .spawn((ModelRig::empty(), Transform::default()))
            .id();
        app.world_mut().entity_mut(scene).add_child(head);
        let hero = app
            .world_mut()
            .spawn((
                ActorId(id.clone()),
                ModelChild(scene),
                Transform::default(),
                LookTarget::Point(Vec3::new(10.0, 1.6, 0.0)),
            ))
            .id();
        app.world_mut().entity_mut(hero).add_child(scene);
        engine.entities.insert(id, hero);
        app.insert_engine(engine);
        // The animation would put the head back each frame; here it stays.
        let reset = move |mut transforms: Query<&mut Transform>| {
            transforms.get_mut(head).unwrap().rotation = Quat::IDENTITY;
        };
        app.add_systems(Update, (reset, solve_ik).chain());
        app.update();
        app.update();
        let turned = |app: &App| {
            let rotation = app.world().get::<Transform>(head).unwrap().rotation;
            (rotation * Vec3::NEG_Z)
                .angle_between(Vec3::NEG_Z)
                .to_degrees()
        };
        let easing = turned(&app);
        assert!(easing > 0.0 && easing < 45.0, "easing in: {easing}");
        for _ in 0..10 {
            app.update();
        }
        assert!(
            (turned(&app) - 45.0).abs() < 0.1,
            "held at the limit: {}",
            turned(&app)
        );
        let facing = app.world().get::<Transform>(head).unwrap().rotation * Vec3::NEG_Z;
        assert!(facing.x > 0.0, "toward +X: {facing}");
    }

    /// A model file's bones standing as an actor's drawn model, its body
    /// parts found by name, with a "Handle" actor beside it: the app, the
    /// hero, the handle and every bone by name. `animate` poses the bones
    /// each frame before the fixes, the way clips do.
    struct Stand {
        app: App,
        hero: Entity,
        handle: Entity,
        handle_id: String,
        bones: std::collections::HashMap<String, Entity>,
    }

    fn stand(glb: &[u8], handle: Option<blockloom_core::grab::GrabbableSpec>) -> Stand {
        use crate::engine::InsertEngine;
        use blockloom_core::animation::AnimationSpec;
        use blockloom_core::components::ActorComponent;
        use blockloom_core::project::Actor;
        use blockloom_core::scene::{Mode, Visual};
        use blockloom_core::skeleton::Skeleton;
        let model = Skeleton::read(glb).unwrap();
        let (sender, incoming) = std::sync::mpsc::channel();
        std::mem::forget(sender);
        let mut engine = Engine::new(incoming, Mode::ThreeD);
        let cube = |name: &str| {
            Actor::new(
                name,
                Visual::Cuboid {
                    color: "#FFFFFF".to_string(),
                    size: [0.1, 0.1, 0.1],
                },
            )
        };
        let mut actor = cube("Hero");
        let mut ik = ModelIk::default();
        model.name_parts(&mut ik);
        // Only what this is about: no ground to stand on, so no feet.
        ik.feet.clear();
        ik.hips.clear();
        let animation = AnimationSpec {
            ik: Some(ik),
            ..Default::default()
        };
        actor
            .components
            .insert(ActorComponent::Animation { animation });
        let id = actor.id.clone();
        let mut held = cube("Handle");
        let handle_id = held.id.clone();
        engine
            .attached
            .insert(id.clone(), ["Animation".to_string()].into_iter().collect());
        if let Some(grabbable) = handle {
            held.components
                .insert(ActorComponent::Grabbable { grabbable });
            engine.attached.insert(
                handle_id.clone(),
                ["Grabbable".to_string()].into_iter().collect(),
            );
        }
        engine.project.actors.extend([actor, held]);
        let mut app = App::new();
        app.add_plugins((TaskPoolPlugin::default(), bevy::time::TimePlugin));
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_secs_f64(1.0 / 60.0),
        ));
        let mut rest = std::collections::HashMap::new();
        let mut bones = std::collections::HashMap::new();
        // Turned so it faces its actor's -Z, however its file stands.
        let named = model.bones.iter().enumerate();
        let named = named.map(|(i, bone)| (bone.name.as_str(), model.rest(i).w_axis.truncate()));
        let faces = from_core(blockloom_core::skeleton::faces(named).unwrap());
        let scene = app
            .world_mut()
            .spawn((
                ModelRig::empty(),
                Transform::from_rotation(Quat::from_rotation_arc(faces, Vec3::NEG_Z)),
            ))
            .id();
        let stands: Vec<Mat4> = (0..model.bones.len())
            .map(|i| Mat4::from_cols_array(&model.rest(i).to_cols_array()))
            .collect();
        let made: Vec<Entity> = model
            .bones
            .iter()
            .zip(&stands)
            .map(|(bone, stands)| {
                let above = bone.parent.map_or(Mat4::IDENTITY, |parent| {
                    Mat4::from_cols_array(&model.rest(parent).to_cols_array())
                });
                let local = Transform::from_matrix(above.inverse() * *stands);
                let entity = app
                    .world_mut()
                    .spawn((Name::new(bone.name.clone()), local))
                    .id();
                rest.insert(entity, local);
                bones.insert(bone.name.clone(), entity);
                entity
            })
            .collect();
        for (bone, &entity) in model.bones.iter().zip(&made) {
            let above = bone.parent.map_or(scene, |parent| made[parent]);
            app.world_mut().entity_mut(above).add_child(entity);
        }
        app.world_mut().entity_mut(scene).insert(RestPose(rest));
        let hero = app
            .world_mut()
            .spawn((ActorId(id.clone()), ModelChild(scene), Transform::default()))
            .id();
        app.world_mut().entity_mut(hero).add_child(scene);
        let handle = app
            .world_mut()
            .spawn((ActorId(handle_id.clone()), Transform::default()))
            .id();
        engine.entities.insert(id, hero);
        engine.entities.insert(handle_id.clone(), handle);
        app.insert_engine(engine);
        Stand {
            app,
            hero,
            handle,
            handle_id,
            bones,
        }
    }

    impl Stand {
        fn at(&mut self, mut entity: Entity) -> Transform {
            let world = self.app.world();
            let mut out = *world.get::<Transform>(entity).unwrap();
            while let Some(parent) = world.get::<ChildOf>(entity) {
                entity = parent.parent();
                out = world.get::<Transform>(entity).unwrap().mul_transform(out);
            }
            out
        }

        /// How many degrees a bone's gaze is off `target`, and off the
        /// body's own facing.
        fn sight(&mut self, eye: bool, target: Vec3) -> (f32, f32) {
            let scene = self.app.world().get::<ModelChild>(self.hero).unwrap().0;
            let bones = self.app.world().get::<IkBones>(scene).unwrap();
            let sight = if eye { bones.eyes[0] } else { bones.head }.unwrap();
            let now = self.at(sight.bone);
            let faces = now.rotation * sight.ahead;
            let ahead = self.at(self.hero).rotation * Vec3::NEG_Z;
            (
                faces.angle_between(target - now.translation).to_degrees(),
                faces.angle_between(ahead).to_degrees(),
            )
        }

        fn palm(&mut self, hand: Hand) -> Transform {
            let scene = self.app.world().get::<ModelChild>(self.hero).unwrap().0;
            let bones = self.app.world().get::<IkBones>(scene).unwrap();
            let arm = bones.arms[hand.index()].as_ref().unwrap();
            let (bone, palm) = (arm.bones[2], arm.palm);
            let wrist = self.at(bone);
            let palm = pose_of_transform(wrist.translation, wrist.rotation).then(&palm);
            Transform::from_translation(from_core(palm.position))
                .with_rotation(quat_from_core(palm.rotation))
        }
    }

    /// The study's own acceptance: the eyes on the target within 2 degrees
    /// by 0.3 s, the eyes ahead of the head, and no bone past its limit.
    #[test]
    fn eyes_reach_a_target_before_the_head_and_neither_passes_its_limit() {
        let mut it = stand(&blockloom_core::figure::glb(), None);
        it.app.add_systems(Update, solve_ik);
        it.app.update();
        let hero = it.hero;
        let look = |it: &mut Stand, target: Vec3| {
            it.app
                .world_mut()
                .entity_mut(hero)
                .insert(LookTarget::Point(target));
        };
        let beside = Vec3::new(1.6, 1.1, -1.6);
        look(&mut it, beside);
        for _ in 0..6 {
            it.app.update();
        }
        let (eyes, head) = (it.sight(true, beside).0, it.sight(false, beside).0);
        assert!(eyes + 5.0 < head, "eyes {eyes}, head {head} off it");
        for _ in 0..12 {
            it.app.update();
        }
        let (off, _) = it.sight(true, beside);
        assert!(off < 2.0, "{off} degrees off after 0.3 s");
        // Behind it: as far as the limits let them, and no further.
        let behind = Vec3::new(1.0, 1.0, 4.0);
        look(&mut it, behind);
        for frame in 0..120 {
            it.app.update();
            let (_, head) = it.sight(false, behind);
            let (_, eyes) = it.sight(true, behind);
            assert!(head <= 70.5 && eyes <= 100.5, "{frame}: {head}, {eyes}");
        }
        assert!(it.sight(false, behind).1 > 69.0);
        // Let go of, they come back to where the model had them.
        it.app.world_mut().entity_mut(hero).remove::<LookTarget>();
        for _ in 0..90 {
            it.app.update();
        }
        let (_, head) = it.sight(false, behind);
        assert!(head < 0.5, "back ahead: {head}");
    }

    #[test]
    fn a_look_at_someone_is_at_their_face() {
        let mut it = stand(&blockloom_core::figure::glb(), None);
        it.app.add_systems(Update, solve_ik);
        // The handle stands in for someone 1.5 m tall with a named head.
        let head = it
            .app
            .world_mut()
            .spawn((Name::new("Head"), Transform::from_xyz(0.0, 1.5, 0.0)))
            .id();
        let scene = it
            .app
            .world_mut()
            .spawn((ModelRig::empty(), Transform::default()))
            .id();
        it.app.world_mut().entity_mut(scene).add_child(head);
        let (hero, handle) = (it.hero, it.handle);
        it.app
            .world_mut()
            .entity_mut(handle)
            .insert((ModelChild(scene), Transform::from_xyz(0.5, 0.0, -2.0)))
            .add_child(scene);
        let mut engine = it.app.world_mut().non_send_mut::<Engine>();
        let animation: blockloom_core::animation::AnimationSpec =
            serde_json::from_str(r#"{"ik":{"head":"Head"}}"#).unwrap();
        let mut actors = engine.project.actors.iter_mut();
        let someone = actors.find(|a| a.id == it.handle_id).unwrap();
        someone
            .components
            .insert(blockloom_core::components::ActorComponent::Animation { animation });
        engine.attached.insert(
            it.handle_id.clone(),
            ["Animation".to_string()].into_iter().collect(),
        );
        let target = LookTarget::Actor(it.handle_id.clone());
        it.app.world_mut().entity_mut(hero).insert(target);
        for _ in 0..60 {
            it.app.update();
        }
        let (off, _) = it.sight(true, Vec3::new(0.5, 1.5, -2.0));
        assert!(off < 1.0, "{off} degrees off their face");
    }

    /// Both sample bodies walk past with their arms and backs swinging while
    /// a hand stays on a handle that moves with them, and turns to its grip.
    #[test]
    fn a_hand_stays_on_a_moving_handle_while_the_body_walks() {
        let grip = blockloom_core::grab::GrabbableSpec {
            snap: true,
            grip_position: [0.0, 0.05, 0.0],
            grip_rotation: [0.0, 40.0, 0.0],
            ..Default::default()
        };
        for (glb, spine) in [
            (blockloom_core::figure::glb(), "Spine"),
            (blockloom_core::human::GLB.to_vec(), "Spine"),
        ] {
            for hand in Hand::BOTH {
                let mut it = stand(&glb, Some(grip.clone()));
                let (hero, handle, spine) = (it.hero, it.handle, it.bones[spine]);
                it.app.update();
                let arms: Vec<(Entity, Quat)> = {
                    let mut ik = ModelIk::default();
                    blockloom_core::skeleton::Skeleton::read(&glb)
                        .unwrap()
                        .name_parts(&mut ik);
                    let bone = it.bones[ik.hand(hand)];
                    let world = it.app.world();
                    let above = |e: Entity| world.get::<ChildOf>(e).unwrap().parent();
                    let own = |e: Entity| (e, world.get::<Transform>(e).unwrap().rotation);
                    vec![
                        own(spine),
                        own(above(above(bone))),
                        own(above(bone)),
                        own(bone),
                    ]
                };
                let side = if hand == Hand::Left { -0.25 } else { 0.25 };
                let walk = move |mut frame: Local<u32>, mut t: Query<&mut Transform>| {
                    *frame += 1;
                    let phase = *frame as f32 / 60.0 * std::f32::consts::TAU;
                    for (i, (bone, rest)) in arms.iter().enumerate() {
                        let swing = [0.1, 0.5, 0.2, 0.1][i] * phase.sin();
                        t.get_mut(*bone).unwrap().rotation = *rest * Quat::from_rotation_x(swing);
                    }
                    let at =
                        Vec3::new(0.0, 0.03 * (phase * 2.0).sin(), -1.4 * *frame as f32 / 60.0);
                    t.get_mut(hero).unwrap().translation = at;
                    let sway = Vec3::new(side, 0.35 + 0.05 * phase.cos(), -0.32);
                    let mut handle = t.get_mut(handle).unwrap();
                    handle.translation = Vec3::new(0.0, 0.0, at.z) + sway;
                    handle.rotation = Quat::from_rotation_y(0.2 * phase.sin());
                };
                it.app.add_systems(Update, (walk, solve_ik).chain());
                it.app.update();
                let resting = it.palm(hand).translation;
                let mut holds: holds::BodyHolds = Default::default();
                holds.0[hand.index()] = Some(holds::BodyHold {
                    target: it.handle_id.clone(),
                    carried: false,
                });
                it.app.world_mut().entity_mut(hero).insert(holds);
                it.app.update();
                let first = it.palm(hand).translation;
                assert!(first.distance(resting) < 0.1, "it doesn't snap there");
                for _ in 0..40 {
                    it.app.update();
                }
                for tick in 0..120 {
                    it.app.update();
                    let handle = it.at(it.handle);
                    let held = pose_of_transform(handle.translation, handle.rotation)
                        .then(&grip.grip().inverse());
                    let palm = it.palm(hand);
                    let off = palm.translation.distance(from_core(held.position));
                    let turned = palm.rotation.angle_between(quat_from_core(held.rotation));
                    assert!(off < 0.01, "{tick}: {off} m off the grip");
                    assert!(turned < 0.02, "{tick}: turned {turned} off the grip");
                }
                // Let go of, it goes back to the swing.
                it.app
                    .world_mut()
                    .entity_mut(hero)
                    .remove::<holds::BodyHolds>();
                for _ in 0..60 {
                    it.app.update();
                }
                let arm = it.app.world().get::<ModelChild>(hero).unwrap().0;
                let bones = it.app.world().get::<IkBones>(arm).unwrap();
                assert!(bones.arms[hand.index()].as_ref().unwrap().settle.is_done());
            }
        }
    }

    /// A prop drawn in one hand is where that hand is drawn, and the other
    /// hand can hold onto it.
    #[test]
    fn a_carried_prop_is_drawn_in_its_hand_with_the_other_hand_on_it() {
        let mut it = stand(&blockloom_core::figure::glb(), None);
        it.app.add_systems(Update, solve_ik);
        it.app.update();
        // The arm is up and across, so the other hand can reach.
        let arms = [it.bones["ArmR"], it.bones["ForearmR"]];
        for arm in arms {
            let mut at = it.app.world_mut().get_mut::<Transform>(arm).unwrap();
            at.rotation = Quat::from_rotation_x(-0.7) * Quat::from_rotation_z(0.2);
        }
        let hold = |carried| {
            Some(holds::BodyHold {
                target: it.handle_id.clone(),
                carried,
            })
        };
        let holds = holds::BodyHolds([hold(false), hold(true)]);
        let hero = it.hero;
        it.app.world_mut().entity_mut(hero).insert(holds);
        for _ in 0..60 {
            it.app.update();
        }
        let prop = it.at(it.handle).translation;
        let (left, right) = (it.palm(Hand::Left), it.palm(Hand::Right));
        assert!(prop.distance(right.translation) < 1e-3, "in its hand");
        // On its surface: the prop is a 0.1 m cube.
        let off = left.translation.distance(prop);
        assert!((0.0499..0.09).contains(&off), "{off} m from its middle");
    }

    #[test]
    fn a_clipless_tail_sways_without_winding_up_and_stills_at_no_wag() {
        use crate::engine::InsertEngine;
        use blockloom_core::animation::AnimationSpec;
        use blockloom_core::components::ActorComponent;
        use blockloom_core::project::Actor;
        use blockloom_core::scene::{Mode, Visual};
        let (_sender, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::ThreeD);
        let mut actor = Actor::new(
            "Pet",
            Visual::Cuboid {
                color: "#FFFFFF".to_string(),
                size: [1.0, 1.0, 1.0],
            },
        );
        let spec: AnimationSpec = serde_json::from_str(
            r#"{"ik":{"tail":["Tail1","Tail2","Tail3","Tail4"],"tail_sway":40,"tail_wag":1}}"#,
        )
        .unwrap();
        actor
            .components
            .insert(ActorComponent::Animation { animation: spec });
        let id = actor.id.clone();
        engine
            .attached
            .insert(id.clone(), ["Animation".to_string()].into_iter().collect());
        engine.project.actors.push(actor);
        let mut app = App::new();
        app.add_plugins((TaskPoolPlugin::default(), bevy::time::TimePlugin));
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_secs_f64(1.0 / 60.0),
        ));
        // A tail of four 0.15 m segments pointing back (+Z), no clip at all.
        let bones: Vec<Entity> = (0..4)
            .map(|i| {
                let at = if i == 0 {
                    Vec3::new(0.0, 0.5, 0.3)
                } else {
                    Vec3::new(0.0, 0.0, 0.15)
                };
                app.world_mut()
                    .spawn((
                        Name::new(format!("Tail{}", i + 1)),
                        Transform::from_translation(at),
                    ))
                    .id()
            })
            .collect();
        for pair in bones.windows(2) {
            app.world_mut().entity_mut(pair[0]).add_child(pair[1]);
        }
        let scene = app
            .world_mut()
            .spawn((ModelRig::empty(), Transform::default()))
            .id();
        app.world_mut().entity_mut(scene).add_child(bones[0]);
        let pet = app
            .world_mut()
            .spawn((ActorId(id.clone()), ModelChild(scene), Transform::default()))
            .id();
        app.world_mut().entity_mut(pet).add_child(scene);
        engine.entities.insert(id, pet);
        app.insert_engine(engine);
        app.add_systems(Update, solve_ik);
        let tip_x = |app: &mut App| {
            let mut x = 0.0;
            let mut turn = Quat::IDENTITY;
            for bone in &bones {
                let local = app.world().get::<Transform>(*bone).unwrap();
                x += (turn * local.translation).x;
                turn *= local.rotation;
            }
            x + (turn * Vec3::new(0.0, 0.0, 0.15)).x
        };
        let (mut low, mut high) = (0.0f32, 0.0f32);
        for frame in 0..600 {
            app.update();
            if frame >= 300 {
                let x = tip_x(&mut app);
                low = low.min(x);
                high = high.max(x);
            }
        }
        // It swings both ways about the middle instead of winding round.
        assert!(low < -0.05 && high > 0.05, "tip swings {low}..{high}");
        assert!((low + high).abs() < 0.05, "centred: {low}..{high}");
        app.world_mut().entity_mut(pet).insert(TailWag(0.0));
        for _ in 0..300 {
            app.update();
        }
        assert!(tip_x(&mut app).abs() < 1e-3, "still: {}", tip_x(&mut app));
    }

    /// A body 0.4 m up with four legs and no clip, on wide ground, its IK
    /// set by `ik`: the app, the pet, its body bone and its feet.
    fn clipless_quadruped(ik: &str) -> (App, Entity, Entity, Vec<Entity>) {
        use crate::engine::InsertEngine;
        use blockloom_core::animation::AnimationSpec;
        use blockloom_core::components::ActorComponent;
        use blockloom_core::project::Actor;
        use blockloom_core::scene::{Mode, Visual};
        let (_sender, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::ThreeD);
        let mut actor = Actor::new(
            "Pet",
            Visual::Cuboid {
                color: "#FFFFFF".to_string(),
                size: [1.0, 1.0, 1.0],
            },
        );
        let spec: AnimationSpec = serde_json::from_str(ik).unwrap();
        actor
            .components
            .insert(ActorComponent::Animation { animation: spec });
        let id = actor.id.clone();
        engine
            .attached
            .insert(id.clone(), ["Animation".to_string()].into_iter().collect());
        engine.project.actors.push(actor);
        let mut app = App::new();
        app.add_plugins((
            TaskPoolPlugin::default(),
            bevy::time::TimePlugin,
            bevy::transform::TransformPlugin,
            bevy::asset::AssetPlugin::default(),
        ));
        app.init_asset::<Mesh>();
        app.add_plugins(rp::RapierPhysicsPlugin::<()>::default());
        let dt = 1.0 / 60.0;
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_secs_f32(dt),
        ));
        app.world_mut().spawn((
            rp::Collider::cuboid(20.0, 0.5, 20.0),
            Transform::from_xyz(0.0, -0.5, 0.0),
        ));
        // A body 0.4 m up with four legs whose ankles stand 3 cm off the
        // ground, knees bent forward, and no clip at all.
        let scene = app
            .world_mut()
            .spawn((ModelRig::empty(), Transform::default()))
            .id();
        let body = app
            .world_mut()
            .spawn((Name::new("Body"), Transform::from_xyz(0.0, 0.4, 0.0)))
            .id();
        app.world_mut().entity_mut(scene).add_child(body);
        let mut feet = Vec::new();
        for (name, x, z) in [
            ("LF", -0.12, -0.25),
            ("RF", 0.12, -0.25),
            ("LH", -0.12, 0.25),
            ("RH", 0.12, 0.25),
        ] {
            let thigh = app
                .world_mut()
                .spawn((
                    Name::new(format!("Thigh{name}")),
                    Transform::from_xyz(x, 0.0, z),
                ))
                .id();
            let shin = app
                .world_mut()
                .spawn((
                    Name::new(format!("Shin{name}")),
                    Transform::from_xyz(0.0, -0.18, -0.04),
                ))
                .id();
            let foot = app
                .world_mut()
                .spawn((
                    Name::new(format!("Foot{name}")),
                    Transform::from_xyz(0.0, -0.19, 0.04),
                ))
                .id();
            app.world_mut().entity_mut(body).add_child(thigh);
            app.world_mut().entity_mut(thigh).add_child(shin);
            app.world_mut().entity_mut(shin).add_child(foot);
            feet.push(foot);
        }
        let pet = app
            .world_mut()
            .spawn((ActorId(id.clone()), ModelChild(scene), Transform::default()))
            .id();
        app.world_mut().entity_mut(pet).add_child(scene);
        engine.entities.insert(id, pet);
        app.insert_engine(engine);
        // The engine keeps listening for edits for as long as the test runs.
        std::mem::forget(_sender);
        (app, pet, body, feet)
    }

    #[test]
    fn a_clipless_four_legged_pet_steps_along_with_its_body() {
        let (mut app, pet, _, feet) = clipless_quadruped(
            r#"{"ik":{"feet":["FootLF","FootRF","FootLH","FootRH"],"foot_height":0.03,
                "foot_reach":0.3,"plant":"Locked","gait":{"stride":0.3,"lift":0.06}}}"#,
        );
        // The body walks forward (-Z) at 0.6 m/s, the way its motor would.
        let walk = move |time: Res<Time>, mut transforms: Query<&mut Transform>| {
            transforms.get_mut(pet).unwrap().translation.z -= 0.6 * time.delta_secs();
        };
        app.add_systems(Update, (walk, solve_ik).chain());
        let mut lifted = 0usize;
        for frame in 0..300 {
            app.update();
            if frame < 60 {
                continue;
            }
            let pet_at = app
                .world()
                .get::<GlobalTransform>(pet)
                .unwrap()
                .translation();
            for foot in &feet {
                let at = app
                    .world()
                    .get::<GlobalTransform>(*foot)
                    .unwrap()
                    .translation();
                // Never into the ground, and never left behind the body.
                assert!(at.y >= 0.03 - 0.01, "frame {frame}: foot at {at}");
                assert!(
                    (at.z - pet_at.z).abs() < 0.25 + 0.3,
                    "frame {frame}: foot at {at}, body at {pet_at}"
                );
                if at.y > 0.03 + 0.02 {
                    lifted += 1;
                }
            }
        }
        // Feet lift as they step: a share of the time, not never or always.
        let share = lifted as f32 / (240.0 * 4.0);
        assert!(share > 0.1 && share < 0.6, "feet up {share} of the time");
    }

    #[test]
    fn a_shoved_pet_steps_sideways_and_rocks_back_upright() {
        let (mut app, pet, body, feet) = clipless_quadruped(
            r#"{"ik":{"feet":["FootLF","FootRF","FootLH","FootRH"],"hips":"Body",
                "foot_height":0.03,"foot_reach":0.3,"plant":"Locked","lean":15,
                "gait":{"stride":0.3,"lift":0.06}}}"#,
        );
        // Standing for a second, then shoved right at 0.8 m/s for 0.4 s.
        let mut frame = 0u32;
        let shove = move |time: Res<Time>, mut transforms: Query<&mut Transform>| {
            if (60..84).contains(&frame) {
                transforms.get_mut(pet).unwrap().translation.x += 0.8 * time.delta_secs();
            }
            frame += 1;
        };
        app.add_systems(Update, (shove, solve_ik).chain());
        let rests: Vec<Vec3> = {
            for _ in 0..30 {
                app.update();
            }
            feet.iter()
                .map(|foot| {
                    app.world()
                        .get::<GlobalTransform>(*foot)
                        .unwrap()
                        .translation()
                })
                .collect()
        };
        let (mut peak, mut lifted) = (0.0f32, false);
        for frame in 30..330 {
            app.update();
            let up = app.world().get::<GlobalTransform>(body).unwrap().rotation() * Vec3::Y;
            if frame < 60 {
                assert!(
                    up.x.abs() < 1e-3,
                    "frame {frame}: tipped {up} before the shove"
                );
            }
            peak = peak.max(up.x);
            for foot in &feet {
                let at = app
                    .world()
                    .get::<GlobalTransform>(*foot)
                    .unwrap()
                    .translation();
                assert!(at.y >= 0.03 - 0.01, "frame {frame}: foot at {at}");
                lifted |= (60..150).contains(&frame) && at.y > 0.03 + 0.02;
            }
        }
        // The body tipped the way it was shoved, no further than 15 degrees.
        assert!(
            peak > 3f32.to_radians().sin() && peak <= 15f32.to_radians().sin() + 1e-3,
            "peak tip {peak}"
        );
        assert!(lifted, "no foot stepped");
        // Upright again, standing square under where it was pushed to.
        let up = app.world().get::<GlobalTransform>(body).unwrap().rotation() * Vec3::Y;
        assert!(up.x.abs() < 0.01, "still tipped {up}");
        let moved = app
            .world()
            .get::<GlobalTransform>(pet)
            .unwrap()
            .translation()
            .x;
        assert!((moved - 0.32).abs() < 0.02, "pushed {moved} m");
        for (foot, rest) in feet.iter().zip(&rests) {
            let at = app
                .world()
                .get::<GlobalTransform>(*foot)
                .unwrap()
                .translation();
            let under = *rest + Vec3::X * moved;
            assert!(
                (at - under).length() < 0.05,
                "foot at {at}, should stand at {under}"
            );
        }
    }

    #[test]
    fn a_clipless_flying_pet_flaps_banks_and_folds_when_it_perches() {
        use crate::engine::InsertEngine;
        use blockloom_core::animation::AnimationSpec;
        use blockloom_core::components::ActorComponent;
        use blockloom_core::project::Actor;
        use blockloom_core::scene::{Mode, Visual};
        let (_sender, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::ThreeD);
        let mut actor = Actor::new(
            "Bird",
            Visual::Cuboid {
                color: "#FFFFFF".to_string(),
                size: [1.0, 1.0, 1.0],
            },
        );
        let spec: AnimationSpec = serde_json::from_str(
            r#"{"ik":{"hips":"Body","left_wing":["ShoulderL","TipL"],
                "right_wing":["ShoulderR","TipR"],"flight":{"perch":0.3}}}"#,
        )
        .unwrap();
        actor
            .components
            .insert(ActorComponent::Animation { animation: spec });
        let id = actor.id.clone();
        engine
            .attached
            .insert(id.clone(), ["Animation".to_string()].into_iter().collect());
        engine.project.actors.push(actor);
        let mut app = App::new();
        app.add_plugins((
            TaskPoolPlugin::default(),
            bevy::time::TimePlugin,
            bevy::transform::TransformPlugin,
            bevy::asset::AssetPlugin::default(),
        ));
        app.init_asset::<Mesh>();
        app.add_plugins(rp::RapierPhysicsPlugin::<()>::default());
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_secs_f64(1.0 / 60.0),
        ));
        // Ground with its top at y = 0, for the perch at the end.
        app.world_mut().spawn((
            rp::Collider::cuboid(50.0, 0.5, 50.0),
            Transform::from_xyz(0.0, -0.5, 0.0),
        ));
        // A body with two wings of two 0.1 m bones each and a marker at
        // each wingtip, no clip at all.
        let scene = app
            .world_mut()
            .spawn((ModelRig::empty(), Transform::default()))
            .id();
        let body = app
            .world_mut()
            .spawn((Name::new("Body"), Transform::default()))
            .id();
        app.world_mut().entity_mut(scene).add_child(body);
        let mut ends = Vec::new();
        for (side, x) in [("L", -1.0f32), ("R", 1.0)] {
            let mut parent = body;
            for (name, at) in [("Shoulder", 0.05), ("Tip", 0.1), ("End", 0.1)] {
                let bone = app
                    .world_mut()
                    .spawn((
                        Name::new(format!("{name}{side}")),
                        Transform::from_xyz(x * at, 0.0, 0.0),
                    ))
                    .id();
                app.world_mut().entity_mut(parent).add_child(bone);
                parent = bone;
            }
            ends.push(parent);
        }
        let bird = app
            .world_mut()
            .spawn((
                ActorId(id.clone()),
                ModelChild(scene),
                Transform::from_xyz(0.0, 5.0, 0.0),
            ))
            .id();
        app.world_mut().entity_mut(bird).add_child(scene);
        engine.entities.insert(id, bird);
        app.insert_engine(engine);
        // It flies forward at 4 m/s, turning left at 1 rad/s.
        let flying = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let keep_flying = flying.clone();
        let fly = move |time: Res<Time>, mut transforms: Query<&mut Transform>| {
            if !keep_flying.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            let dt = time.delta_secs();
            let mut at = transforms.get_mut(bird).unwrap();
            let forward = at.rotation * Vec3::NEG_Z;
            at.translation += forward * 4.0 * dt;
            at.rotate_y(dt);
        };
        app.add_systems(Update, (fly, solve_ik).chain());
        let in_body = |app: &mut App, entity: Entity| {
            let body = app.world().get::<GlobalTransform>(body).unwrap().affine();
            let at = app
                .world()
                .get::<GlobalTransform>(entity)
                .unwrap()
                .translation();
            body.inverse().transform_point3(at)
        };
        let bank = |app: &mut App| {
            let rotation = app.world().get::<GlobalTransform>(body).unwrap().rotation();
            (rotation * Vec3::NEG_X).y
        };
        let (mut low, mut high) = (f32::MAX, f32::MIN);
        let mut banks = Vec::new();
        for frame in 0..600 {
            app.update();
            if frame < 120 {
                continue;
            }
            let (left, right) = (in_body(&mut app, ends[0]), in_body(&mut app, ends[1]));
            // Both wings flap alike, and the bones keep their length.
            assert!(
                (left.y - right.y).abs() < 1e-3,
                "frame {frame}: {left} {right}"
            );
            assert!((left.length() - 0.25).abs() < 0.03, "frame {frame}: {left}");
            low = low.min(left.y);
            high = high.max(left.y);
            if frame % 60 == 0 {
                banks.push(bank(&mut app));
            }
        }
        assert!(low < -0.05 && high > 0.1, "tips flap {low}..{high}");
        // The body banks into the left turn and holds it, never winding on.
        let lean = (4.0f32 / 9.81).atan().sin();
        for b in &banks {
            assert!((b + lean).abs() < 0.08, "left side at {b}, want {}", -lean);
        }
        // Down on the ground it folds its wings back and holds still.
        flying.store(false, std::sync::atomic::Ordering::Relaxed);
        app.world_mut()
            .get_mut::<Transform>(bird)
            .unwrap()
            .translation
            .y = 0.1;
        for _ in 0..120 {
            app.update();
        }
        let folded = in_body(&mut app, ends[0]);
        assert!(folded.z > 0.1, "tip swept back: {folded}");
        assert!(bank(&mut app).abs() < 0.02, "level: {}", bank(&mut app));
        for _ in 0..30 {
            app.update();
        }
        assert!(in_body(&mut app, ends[0]).distance(folded) < 1e-3);
    }

    #[test]
    fn feet_land_on_the_ground_under_them_and_the_hips_drop_to_reach() {
        use crate::engine::InsertEngine;
        use blockloom_core::animation::AnimationSpec;
        use blockloom_core::components::ActorComponent;
        use blockloom_core::project::Actor;
        use blockloom_core::scene::{Mode, Visual};
        let (_sender, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::ThreeD);
        let mut actor = Actor::new(
            "Hero",
            Visual::Cuboid {
                color: "#FFFFFF".to_string(),
                size: [1.0, 1.0, 1.0],
            },
        );
        let spec: AnimationSpec = serde_json::from_str(
            r#"{"ik":{"feet":["Foot"],"hips":"Hips","foot_height":0.05,"foot_reach":0.5}}"#,
        )
        .unwrap();
        actor
            .components
            .insert(ActorComponent::Animation { animation: spec });
        let id = actor.id.clone();
        engine
            .attached
            .insert(id.clone(), ["Animation".to_string()].into_iter().collect());
        engine.project.actors.push(actor);
        let mut app = App::new();
        app.add_plugins((
            TaskPoolPlugin::default(),
            bevy::time::TimePlugin,
            bevy::transform::TransformPlugin,
            bevy::asset::AssetPlugin::default(),
        ));
        app.init_asset::<Mesh>();
        app.add_plugins(rp::RapierPhysicsPlugin::<()>::default());
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_secs_f32(0.05),
        ));
        // Ground whose top is at y = 0.
        app.world_mut().spawn((
            rp::Collider::cuboid(5.0, 0.5, 5.0),
            Transform::from_xyz(0.0, -0.5, 0.0),
        ));
        // A leg standing with its ankle 0.15 m up, knee bent forward.
        let rest = [
            ("Hips", Vec3::new(0.0, 1.0, 0.0)),
            ("Thigh", Vec3::ZERO),
            ("Shin", Vec3::new(0.0, -0.4, -0.05)),
            ("Foot", Vec3::new(0.0, -0.45, 0.05)),
        ];
        let bones: Vec<Entity> = rest
            .iter()
            .map(|(name, at)| {
                app.world_mut()
                    .spawn((Name::new(*name), Transform::from_translation(*at)))
                    .id()
            })
            .collect();
        for pair in bones.windows(2) {
            app.world_mut().entity_mut(pair[0]).add_child(pair[1]);
        }
        let scene = app
            .world_mut()
            .spawn((ModelRig::empty(), Transform::default()))
            .id();
        app.world_mut().entity_mut(scene).add_child(bones[0]);
        let hero = app
            .world_mut()
            .spawn((ActorId(id.clone()), ModelChild(scene), Transform::default()))
            .id();
        app.world_mut().entity_mut(hero).add_child(scene);
        engine.entities.insert(id, hero);
        app.insert_engine(engine);
        let held = bones.clone();
        let reset = move |mut transforms: Query<&mut Transform>| {
            for (entity, (_, at)) in held.iter().zip(rest) {
                *transforms.get_mut(*entity).unwrap() = Transform::from_translation(at);
            }
        };
        app.add_systems(Update, (reset, solve_ik).chain());
        for _ in 0..12 {
            app.update();
        }
        let globals = |app: &mut App| {
            let mut state = app.world_mut().query::<(&Transform, Option<&ChildOf>)>();
            let world = app.world();
            let mut global = |mut entity: Entity| {
                let mut out = Transform::IDENTITY;
                loop {
                    let (local, parent) = state.get(world, entity).unwrap();
                    out = local.mul_transform(out);
                    match parent {
                        Some(parent) => entity = parent.parent(),
                        None => return out.translation,
                    }
                }
            };
            (global(bones[0]), global(bones[3]))
        };
        let (hips, ankle) = globals(&mut app);
        assert!((ankle.y - 0.05).abs() < 0.01, "ankle at {ankle}");
        assert!((hips.y - 0.9).abs() < 0.01, "hips at {hips}");
    }

    /// A one-legged locked rig standing on a platform. `drive` runs each
    /// frame before the IK with the frame number, and moves the platform,
    /// the hero and the animated foot (`[platform, hero, foot]`) as it likes.
    fn locked_leg(
        drive: impl Fn(u32, [Entity; 3], &mut Query<&mut Transform>) + Send + Sync + 'static,
    ) -> (App, Vec<Entity>, Entity, Entity) {
        locked_leg_at(0.05, drive)
    }

    /// `locked_leg`, drawn every `step` seconds.
    fn locked_leg_at(
        step: f32,
        drive: impl Fn(u32, [Entity; 3], &mut Query<&mut Transform>) + Send + Sync + 'static,
    ) -> (App, Vec<Entity>, Entity, Entity) {
        use crate::engine::InsertEngine;
        use blockloom_core::animation::AnimationSpec;
        use blockloom_core::components::ActorComponent;
        use blockloom_core::project::Actor;
        use blockloom_core::scene::{Mode, Visual};
        let (_sender, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::ThreeD);
        let mut actor = Actor::new(
            "Hero",
            Visual::Cuboid {
                color: "#FFFFFF".to_string(),
                size: [1.0, 1.0, 1.0],
            },
        );
        let spec: AnimationSpec = serde_json::from_str(
            r#"{"ik":{"feet":["Foot"],"hips":"Hips","foot_height":0.05,"foot_reach":0.5,"plant":"Locked"}}"#,
        )
        .unwrap();
        actor
            .components
            .insert(ActorComponent::Animation { animation: spec });
        let id = actor.id.clone();
        engine
            .attached
            .insert(id.clone(), ["Animation".to_string()].into_iter().collect());
        engine.project.actors.push(actor);
        let mut app = App::new();
        app.add_plugins((
            TaskPoolPlugin::default(),
            bevy::time::TimePlugin,
            bevy::transform::TransformPlugin,
            bevy::asset::AssetPlugin::default(),
        ));
        app.init_asset::<Mesh>();
        app.add_plugins(rp::RapierPhysicsPlugin::<()>::default());
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_secs_f32(step),
        ));
        // A platform whose top is at y = 0.
        let platform = app
            .world_mut()
            .spawn((
                rp::Collider::cuboid(5.0, 0.5, 5.0),
                Transform::from_xyz(0.0, -0.5, 0.0),
            ))
            .id();
        // A leg with its ankle 0.08 m up, which counts as down.
        let rest = [
            ("Hips", Vec3::new(0.0, 1.0, 0.0)),
            ("Thigh", Vec3::ZERO),
            ("Shin", Vec3::new(0.0, -0.4, -0.05)),
            ("Foot", Vec3::new(0.0, -0.52, 0.05)),
        ];
        let bones: Vec<Entity> = rest
            .iter()
            .map(|(name, at)| {
                app.world_mut()
                    .spawn((Name::new(*name), Transform::from_translation(*at)))
                    .id()
            })
            .collect();
        for pair in bones.windows(2) {
            app.world_mut().entity_mut(pair[0]).add_child(pair[1]);
        }
        let scene = app
            .world_mut()
            .spawn((ModelRig::empty(), Transform::default()))
            .id();
        app.world_mut().entity_mut(scene).add_child(bones[0]);
        let hero = app
            .world_mut()
            .spawn((ActorId(id.clone()), ModelChild(scene), Transform::default()))
            .id();
        app.world_mut().entity_mut(hero).add_child(scene);
        engine.entities.insert(id, hero);
        app.insert_engine(engine);
        let held = bones.clone();
        let reset = move |mut frame: Local<u32>, mut transforms: Query<&mut Transform>| {
            *frame += 1;
            for (entity, (_, at)) in held.iter().zip(rest) {
                *transforms.get_mut(*entity).unwrap() = Transform::from_translation(at);
            }
            drive(*frame, [platform, hero, held[3]], &mut transforms);
        };
        app.add_systems(Update, (reset, solve_ik).chain());
        (app, bones, hero, platform)
    }

    /// An entity's world transform, from the locals up its parents.
    fn world_of(app: &mut App, mut entity: Entity) -> Transform {
        let mut state = app.world_mut().query::<(&Transform, Option<&ChildOf>)>();
        let world = app.world();
        let mut out = Transform::IDENTITY;
        loop {
            let (local, parent) = state.get(world, entity).unwrap();
            out = local.mul_transform(out);
            match parent {
                Some(parent) => entity = parent.parent(),
                None => return out,
            }
        }
    }

    /// Each frame the platform and hero move 2 cm along +X, and the animated
    /// foot slides a further 5 mm, as a clip out of step with the ground.
    fn carried(frame: u32, [platform, hero, foot]: [Entity; 3], t: &mut Query<&mut Transform>) {
        let carried = 0.02 * frame as f32;
        t.get_mut(platform).unwrap().translation.x = carried;
        t.get_mut(hero).unwrap().translation.x = carried;
        t.get_mut(foot).unwrap().translation.x += 0.005 * frame as f32;
    }

    #[test]
    fn a_locked_foot_rides_its_platform_while_the_animation_slides() {
        let (mut app, bones, _, platform) = locked_leg(carried);
        let on_platform = |app: &mut App| {
            let ankle = world_of(app, bones[3]).translation;
            let carried = app
                .world()
                .get::<Transform>(platform)
                .unwrap()
                .translation
                .x;
            (ankle, ankle.x - carried)
        };
        for _ in 0..3 {
            app.update();
        }
        let (start, held) = on_platform(&mut app);
        assert!((start.y - 0.05).abs() < 0.01, "planted at {start}");
        for _ in 0..10 {
            app.update();
        }
        // The animated foot slid 5 cm over the platform; the planted one held.
        let (now, at) = on_platform(&mut app);
        assert!(
            (at - held).abs() < 0.002,
            "held at {at} on the platform, was {held}"
        );
        assert!((now.y - 0.05).abs() < 0.01, "on the ground at {now}");
        // Past the slip it allows, the foot lets go and steps to where the
        // animation has it.
        for _ in 0..20 {
            app.update();
        }
        let (_, late) = on_platform(&mut app);
        assert!(late > held + 0.05, "stepped on to {late}");
    }

    #[test]
    fn a_locked_foot_turns_with_a_rotating_platform() {
        // The platform turns 2 degrees a frame about its centre, carrying
        // the hero a metre out; the animated foot slides 3 mm a frame.
        let turn = |frame: u32| Quat::from_rotation_y((2.0 * frame as f32).to_radians());
        let (mut app, bones, _, platform) = locked_leg(
            move |frame, [platform, hero, foot], t: &mut Query<&mut Transform>| {
                t.get_mut(platform).unwrap().rotation = turn(frame);
                let mut body = t.get_mut(hero).unwrap();
                body.translation = turn(frame) * Vec3::X;
                body.rotation = turn(frame);
                t.get_mut(foot).unwrap().translation.z -= 0.003 * frame as f32;
            },
        );
        let local = |app: &mut App| {
            let ankle = world_of(app, bones[3]).translation;
            let frame = world_of(app, platform).compute_affine();
            frame.inverse().transform_point3(ankle)
        };
        for _ in 0..3 {
            app.update();
        }
        let held = local(&mut app);
        for _ in 0..10 {
            app.update();
        }
        let now = local(&mut app);
        // 20 degrees round and 3 cm of slide later, the same spot on the
        // platform.
        assert!(now.distance(held) < 0.003, "held at {now}, was {held}");
    }

    #[test]
    fn getting_up_lets_go_of_old_plants_and_then_plants_afresh() {
        let (mut app, bones, hero, _) = locked_leg(carried);
        for _ in 0..8 {
            app.update();
        }
        let animated = |frame: u32| 0.02 * frame as f32 + 0.005 * frame as f32;
        let planted = world_of(&mut app, bones[3]).translation;
        assert!(
            (planted.x - animated(8)).abs() > 0.02,
            "held behind at {planted}"
        );
        app.world_mut()
            .entity_mut(hero)
            .insert(crate::ragdoll::GettingUp::new(Vec::new(), 1.0));
        app.update();
        // While it rises the foot goes where the animation has it.
        let rising = world_of(&mut app, bones[3]).translation;
        assert!((rising.x - animated(9)).abs() < 1e-3, "rising at {rising}");
        app.world_mut()
            .entity_mut(hero)
            .remove::<crate::ragdoll::GettingUp>();
        app.update();
        // Up again, it plants where it is now and holds from there.
        let fresh = world_of(&mut app, bones[3]).translation;
        assert!((fresh.y - 0.05).abs() < 0.01, "planted at {fresh}");
        assert!(
            (fresh.x - animated(10)).abs() < 0.01,
            "where it stands: {fresh}"
        );
    }

    #[test]
    fn contacts_hold_and_let_go_the_same_at_30_60_and_120_fps() {
        // The platform carries the hero at 0.4 m/s and the clip slides the
        // foot a further 0.1 m/s, whatever the frame rate. Returns how far
        // the held foot drifted over the platform and when it let go.
        let run = |fps: f32| {
            let step = 1.0 / fps;
            let (mut app, bones, _, platform) = locked_leg_at(
                step,
                move |frame, [platform, hero, foot], t: &mut Query<&mut Transform>| {
                    let time = frame as f32 * step;
                    t.get_mut(platform).unwrap().translation.x = 0.4 * time;
                    t.get_mut(hero).unwrap().translation.x = 0.4 * time;
                    t.get_mut(foot).unwrap().translation.x += 0.1 * time;
                },
            );
            let on_platform = |app: &mut App| {
                let ankle = world_of(app, bones[3]).translation;
                ankle.x
                    - app
                        .world()
                        .get::<Transform>(platform)
                        .unwrap()
                        .translation
                        .x
            };
            let frames = |seconds: f32| (seconds * fps).round() as u32;
            for _ in 0..frames(0.2) {
                app.update();
            }
            let held = on_platform(&mut app);
            let mut drift: f32 = 0.0;
            let mut let_go = None;
            for frame in frames(0.2)..frames(2.0) {
                app.update();
                let off = (on_platform(&mut app) - held).abs();
                if off > 0.005 {
                    let_go.get_or_insert(frame as f32 / fps);
                } else if let_go.is_none() {
                    drift = drift.max(off);
                }
            }
            (
                drift,
                let_go.expect("let go once it slipped past the limit"),
            )
        };
        let rates: Vec<_> = [30.0, 60.0, 120.0].into_iter().map(run).collect();
        for (fps, (drift, _)) in [30, 60, 120].iter().zip(&rates) {
            assert!(*drift < 0.002, "drifted {drift} m at {fps} fps");
        }
        // It lets go after the same slip, within a frame at the slowest rate.
        let (_, first) = rates[0];
        for (fps, (_, let_go)) in [30, 60, 120].iter().zip(&rates) {
            assert!(
                (let_go - first).abs() <= 1.5 / 30.0,
                "let go at {let_go} s at {fps} fps, {first} s at 30 fps"
            );
        }
    }
}

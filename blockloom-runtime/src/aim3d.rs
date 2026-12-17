//! Archery laid over the animated pose: a held bow in the bow hand, the
//! chest turned side-on to the target, both arms bent to the hand targets
//! `archery::bow_pose` gives, the string drawn back by the bow's `Nock`
//! bone, and the arrow on it until the release sends it flying. The verbs
//! set what the archer is doing on the tick; the pose is presentation,
//! after the feet and head are solved and before transforms propagate.

use std::collections::HashMap;

use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use blockloom_core::animation::ModelIk;
use blockloom_core::archery::{self, BowFrame};
use blockloom_core::bow;
use serde_json::Value;

use crate::engine::{ActorId, Engine, PendingEffects};
use crate::ik3d::{global, look_delta, turn, two_bone_toward};
use crate::model::{ModelChild, ModelRig};
use crate::verbs::calls;

/// What an archer holds and is doing, set by the archery verbs.
#[derive(Component, Debug, Clone, Default)]
pub struct Archer {
    pub bow: String,
    pub arrow: String,
    pub target: Option<Vec3>,
    /// How far back the string is, 0 at rest and 1 at the face.
    draw: f32,
    /// How fast it comes back, per second; zero holds it.
    draw_rate: f32,
    /// Whether the arrow sits on the string.
    nocked: bool,
    /// Seconds since the string was let go.
    released: Option<f32>,
    /// A release asked for on the tick, sent off when next posed.
    loose: bool,
    /// How far the aim is eased in.
    weight: f32,
}

/// An arrow let go: where its tip is and how fast it goes, until it hits.
#[derive(Debug, Clone, Copy)]
struct Flight {
    tip: Vec3,
    velocity: Vec3,
    stuck: bool,
}

/// Every arrow in the air or stuck where it landed, by actor id.
#[derive(Resource, Default)]
pub struct Flights(HashMap<String, Flight>);

/// How fast an arrow leaves the string, in metres a second: slower than a
/// real bow so its flight reads on screen.
const ARROW_SPEED: f32 = 30.0;
/// What pulls an arrow down, in metres a second squared.
const GRAVITY: f32 = 9.81;
/// How far an arrow sinks into what it hits, in metres.
const SINK: f32 = 0.08;
/// How long the aim takes to come up or go down, in seconds.
const RAISE: f32 = 0.3;
/// The most the chest turns toward side-on, in radians.
const MAX_TURN: f32 = 1.4;

/// `hold_bow`, `aim_bow_at_point`, `draw_bow`, `release_bow` and
/// `lower_bow`, on the tick.
pub fn apply_bow_verbs(
    mut commands: Commands,
    effects: Res<PendingEffects>,
    engine: NonSend<Engine>,
    archers: Query<&Archer>,
    mut flights: ResMut<Flights>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let number =
        |args: &[Value], at: usize| args.get(at).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let text = |args: &[Value], at: usize| {
        args.get(at)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    // Several verbs can reach one archer in a tick: each builds on the last.
    let mut changed: HashMap<Entity, Archer> = HashMap::new();
    for verb in [
        "hold_bow",
        "aim_bow_at_point",
        "draw_bow",
        "release_bow",
        "lower_bow",
    ] {
        for (actor, args) in calls(&effects, verb) {
            let Some(&entity) = engine.entities.get(actor) else {
                continue;
            };
            let archer = changed
                .entry(entity)
                .or_insert_with(|| archers.get(entity).cloned().unwrap_or_default());
            match verb {
                "hold_bow" => {
                    archer.bow = text(args, 0);
                    archer.arrow = text(args, 1);
                    archer.draw = 0.0;
                    archer.draw_rate = 0.0;
                    archer.nocked = false;
                    archer.released = None;
                }
                "aim_bow_at_point" => {
                    archer.target =
                        Some(Vec3::new(number(args, 0), number(args, 1), number(args, 2)));
                }
                "draw_bow" => {
                    let seconds = number(args, 0);
                    archer.nocked = !archer.arrow.is_empty();
                    archer.released = None;
                    archer.loose = false;
                    archer.draw = 0.0;
                    // A fresh arrow from the hand, not the one stuck downrange.
                    flights.0.remove(&archer.arrow);
                    if seconds > 0.0 {
                        archer.draw_rate = 1.0 / seconds;
                    } else {
                        archer.draw = 1.0;
                        archer.draw_rate = 0.0;
                    }
                }
                "release_bow" => {
                    if archer.released.is_none() && archer.draw > 0.0 {
                        archer.loose = true;
                    }
                }
                _ => {
                    archer.target = None;
                    archer.draw = 0.0;
                    archer.draw_rate = 0.0;
                    archer.released = None;
                    archer.loose = false;
                    archer.nocked = false;
                }
            }
        }
    }
    for (entity, archer) in changed {
        commands.entity(entity).insert(archer);
    }
}

/// The arm and spine bones an archer's IK names, found once on its scene.
#[derive(Component)]
pub struct ArcherBones {
    spec: ModelIk,
    /// Upper arm, forearm and hand, the bow arm first.
    arms: Vec<[Entity; 3]>,
    spine: Vec<Entity>,
    head: Option<Entity>,
}

fn find_archer_bones(
    scene: Entity,
    spec: &ModelIk,
    children: &Query<&Children>,
    names: &Query<&Name>,
    parents: &Query<&ChildOf>,
) -> ArcherBones {
    let find = |wanted: &str| {
        children.iter_descendants(scene).find(|&entity| {
            names
                .get(entity)
                .is_ok_and(|name| name.as_str().eq_ignore_ascii_case(wanted))
        })
    };
    let arms = spec
        .hands
        .iter()
        .filter_map(|hand| {
            let hand = find(hand)?;
            let fore = parents.get(hand).ok()?.parent();
            let upper = parents.get(fore).ok()?.parent();
            Some([upper, fore, hand])
        })
        .collect();
    ArcherBones {
        spec: spec.clone(),
        arms,
        spine: spec.spine.iter().filter_map(|bone| find(bone)).collect(),
        head: (!spec.head.is_empty()).then(|| find(&spec.head)).flatten(),
    }
}

/// A bow model's moving bones: the string's middle and its two limbs.
#[derive(Component)]
pub struct BowBones {
    nock: Option<Entity>,
    limbs: Vec<Entity>,
}

/// Poses every archer over its animation, and the bows and arrows with it.
#[allow(clippy::too_many_arguments)]
pub fn pose_archers(
    mut commands: Commands,
    time: Res<Time>,
    engine: NonSend<Engine>,
    mut archers: Query<(Entity, &ActorId, &ModelChild, &mut Archer)>,
    models: Query<&ModelChild>,
    mut rigs: Query<Option<&mut ArcherBones>, With<ModelRig>>,
    bows: Query<Option<&BowBones>>,
    children: Query<&Children>,
    names: Query<&Name>,
    parents: Query<&ChildOf>,
    mut transforms: Query<&mut Transform>,
    mut flights: ResMut<Flights>,
    context: rp::ReadRapierContext,
) {
    let dt = time.delta_secs();
    for (entity, id, child, mut archer) in &mut archers {
        let Some(ik) = engine
            .actor(&id.0)
            .and_then(|a| a.components.animation())
            .and_then(|spec| spec.ik.as_ref())
        else {
            continue;
        };
        let Ok(found) = rigs.get_mut(child.0) else {
            continue;
        };
        let Some(bones) = found else {
            commands
                .entity(child.0)
                .insert(find_archer_bones(child.0, ik, &children, &names, &parents));
            continue;
        };
        if bones.spec != *ik {
            commands
                .entity(child.0)
                .insert(find_archer_bones(child.0, ik, &children, &names, &parents));
            continue;
        }
        if bones.arms.len() < 2 {
            continue;
        }
        let step = dt / RAISE;
        archer.weight =
            (archer.weight + if archer.target.is_some() { step } else { -step }).clamp(0.0, 1.0);
        if archer.released.is_none() {
            archer.draw = (archer.draw + archer.draw_rate * dt).min(1.0);
        }
        if let Some(seconds) = archer.released.as_mut() {
            *seconds += dt;
        }

        let body = global(entity, &transforms, &parents);
        let up = body.rotation * Vec3::Y;
        let [bow_arm, draw_arm] = [bones.arms[0], bones.arms[1]];
        let weight = archer.weight;

        let bow_entity = engine.entities.get(&archer.bow).copied();
        let arrow_entity = engine.entities.get(&archer.arrow).copied();

        // Resting: the bow hangs from the hand, along the body's facing.
        let Some(target) = archer.target.filter(|_| weight > 0.0) else {
            if let Some(bow) = bow_entity {
                let hand = global(bow_arm[2], &transforms, &parents).translation;
                let forward = chest_forward(&bow_arm, &draw_arm, up, &transforms, &parents)
                    .unwrap_or(body.rotation * Vec3::NEG_Z);
                place(bow, hand, forward, up, &mut transforms);
                draw_string(
                    bow,
                    0.0,
                    &models,
                    &bows,
                    &children,
                    &names,
                    &mut transforms,
                    &mut commands,
                );
            }
            continue;
        };

        // The chest side-on, shared down the spine.
        let shoulders = |transforms: &Query<&mut Transform>| {
            (
                global(bow_arm[0], transforms, &parents).translation,
                global(draw_arm[0], transforms, &parents).translation,
            )
        };
        let (bow_shoulder, draw_shoulder) = shoulders(&transforms);
        let yaw = archery::side_on_turn(
            core(up),
            core(bow_shoulder),
            core(draw_shoulder),
            core(target),
        )
        .clamp(-MAX_TURN, MAX_TURN)
            * weight;
        if !bones.spine.is_empty() {
            let share = Quat::from_axis_angle(up, yaw / bones.spine.len() as f32);
            for &bone in &bones.spine {
                turn(bone, share, &mut transforms, &parents);
            }
        }
        let (bow_shoulder, draw_shoulder) = shoulders(&transforms);
        let width = bow_shoulder.distance(draw_shoulder).max(1e-3);
        let reach = {
            let a = global(bow_arm[0], &transforms, &parents).translation;
            let b = global(bow_arm[1], &transforms, &parents).translation;
            let c = global(bow_arm[2], &transforms, &parents).translation;
            a.distance(b) + b.distance(c)
        };

        // The head turns to the target, and the string comes back to the
        // corner of the mouth, in front of the face along the aim.
        let head_at = bones
            .head
            .map(|head| global(head, &transforms, &parents).translation)
            .unwrap_or((bow_shoulder + draw_shoulder) / 2.0 + up * width * 0.4);
        if let Some(head) = bones.head
            && let Some(forward) = chest_forward(&bow_arm, &draw_arm, up, &transforms, &parents)
        {
            let delta = look_delta(forward, target - head_at, 100f32.to_radians());
            turn(
                head,
                Quat::IDENTITY.slerp(delta, weight),
                &mut transforms,
                &parents,
            );
        }
        let flat = {
            let to = target - head_at;
            (to - up * to.dot(up)).normalize_or(body.rotation * Vec3::NEG_Z)
        };
        let anchor = head_at + up * (width * 0.18) + flat * (width * 0.24);
        // Aim over the target by as far as the arrow drops on the way.
        let flight = (target - anchor).length() / ARROW_SPEED;
        let target = target + Vec3::Y * (0.5 * GRAVITY * flight * flight);
        let frame = BowFrame {
            up: core(up),
            bow_shoulder: core(bow_shoulder),
            draw_shoulder: core(draw_shoulder),
            anchor: core(anchor),
            reach,
            target: core(target),
        };
        let draw = if archer.nocked { archer.draw } else { 0.0 };
        let pose = Pose::from(archery::bow_pose(&frame, draw, archer.released, bow::BRACE));

        // Each arm to its wrist target, its elbow pointed the archer's way.
        for (arm, wrist, pole) in [
            (bow_arm, pose.bow_wrist, pose.bow_elbow),
            (draw_arm, pose.draw_wrist, pose.draw_elbow),
        ] {
            let a = global(arm[0], &transforms, &parents).translation;
            let b = global(arm[1], &transforms, &parents).translation;
            let c = global(arm[2], &transforms, &parents).translation;
            let goal = c.lerp(wrist, weight);
            let (first, second) = two_bone_toward(a, b, c, goal, pole);
            turn(arm[0], first, &mut transforms, &parents);
            turn(arm[1], second, &mut transforms, &parents);
        }

        // The bow in the hand: at the grip the hand reached, along the aim.
        let hand = global(bow_arm[2], &transforms, &parents).translation;
        let grip = hand + (pose.grip - pose.bow_wrist);
        let nock = grip + (pose.nock - pose.grip);
        if let Some(bow) = bow_entity {
            let along = pose.aim.lerp(flat, 1.0 - weight).normalize_or(pose.aim);
            place(bow, grip, along, up, &mut transforms);
            let pull = (grip.distance(nock) - bow::BRACE).max(0.0);
            draw_string(
                bow,
                pull,
                &models,
                &bows,
                &children,
                &names,
                &mut transforms,
                &mut commands,
            );
        }

        // The arrow: on the string while nocked, then away.
        if let Some(arrow) = arrow_entity {
            if archer.loose {
                archer.loose = false;
                archer.released = Some(0.0);
                if archer.nocked {
                    let length = arrow_length(arrow, &engine, &archer.arrow);
                    flights.0.insert(
                        archer.arrow.clone(),
                        Flight {
                            tip: nock + pose.aim * length,
                            velocity: pose.aim * ARROW_SPEED * archer.draw.max(0.3),
                            stuck: false,
                        },
                    );
                }
                archer.nocked = false;
            } else if archer.nocked {
                let length = arrow_length(arrow, &engine, &archer.arrow);
                if let Ok(mut at) = transforms.get_mut(arrow) {
                    *at = Transform::from_translation(nock + pose.aim * (length / 2.0))
                        .looking_to(pose.aim, up)
                        .with_scale(at.scale);
                }
            }
        } else if archer.loose {
            archer.loose = false;
            archer.released = Some(0.0);
        }
    }

    // Arrows in the air fly on until they hit something, then stay.
    let rapier = context.single().ok();
    for (name, flight) in flights.0.iter_mut() {
        let Some(&arrow) = engine.entities.get(name) else {
            continue;
        };
        if !flight.stuck {
            let gravity = Vec3::NEG_Y * GRAVITY;
            let next = flight.velocity + gravity * dt;
            let travel = (flight.velocity + next) * 0.5 * dt;
            let hit = rapier.as_ref().and_then(|rapier| {
                let length = travel.length();
                let dir = travel.try_normalize()?;
                rapier.with_query_pipeline(rp::QueryFilter::default().exclude_sensors(), |q| {
                    q.cast_ray(flight.tip, dir, length, true)
                        .map(|(_, toi)| flight.tip + dir * (toi + SINK))
                })
            });
            match hit {
                Some(point) => {
                    flight.tip = point;
                    flight.stuck = true;
                }
                None => {
                    flight.tip += travel;
                    flight.velocity = next;
                }
            }
            if flight.tip.y < -50.0 {
                flight.stuck = true;
            }
        }
        let dir = flight.velocity.normalize_or(Vec3::X);
        let length = arrow_length(arrow, &engine, name);
        if let Ok(mut at) = transforms.get_mut(arrow) {
            *at = Transform::from_translation(flight.tip - dir * (length / 2.0))
                .looking_to(dir, Vec3::Y)
                .with_scale(at.scale);
        }
    }
}

fn core(v: Vec3) -> archery::Vec3 {
    archery::Vec3::from_array(v.to_array())
}

fn bevy(v: archery::Vec3) -> Vec3 {
    Vec3::from_array(v.to_array())
}

/// `archery::BowPose` in the runtime's vectors.
struct Pose {
    aim: Vec3,
    bow_wrist: Vec3,
    bow_elbow: Vec3,
    draw_wrist: Vec3,
    draw_elbow: Vec3,
    grip: Vec3,
    nock: Vec3,
}

impl From<archery::BowPose> for Pose {
    fn from(pose: archery::BowPose) -> Self {
        Pose {
            aim: bevy(pose.aim),
            bow_wrist: bevy(pose.bow_wrist),
            bow_elbow: bevy(pose.bow_elbow),
            draw_wrist: bevy(pose.draw_wrist),
            draw_elbow: bevy(pose.draw_elbow),
            grip: bevy(pose.grip),
            nock: bevy(pose.nock),
        }
    }
}

/// Which way the chest faces, from the line between the shoulders: left
/// across up.
fn chest_forward(
    bow_arm: &[Entity; 3],
    draw_arm: &[Entity; 3],
    up: Vec3,
    transforms: &Query<&mut Transform>,
    parents: &Query<&ChildOf>,
) -> Option<Vec3> {
    let left = global(bow_arm[0], transforms, parents).translation
        - global(draw_arm[0], transforms, parents).translation;
    left.cross(up).try_normalize()
}

/// Sets a held actor's pose: at `at`, its -Z along `forward`, +Y up.
fn place(
    entity: Entity,
    at: Vec3,
    forward: Vec3,
    up: Vec3,
    transforms: &mut Query<&mut Transform>,
) {
    if let Ok(mut pose) = transforms.get_mut(entity) {
        *pose = Transform::from_translation(at)
            .looking_to(forward, up)
            .with_scale(pose.scale);
    }
}

/// An arrow actor's length: its box's longest side.
fn arrow_length(_entity: Entity, engine: &Engine, id: &str) -> f32 {
    engine
        .actor(id)
        .and_then(|actor| match actor.visual() {
            Some(blockloom_core::scene::Visual::Cuboid { size, .. }) => {
                Some(size[0].max(size[1]).max(size[2]))
            }
            _ => None,
        })
        .unwrap_or(0.75)
}

/// Pulls a bow's string `pull` metres back from brace and bends its limbs
/// with it.
#[allow(clippy::too_many_arguments)]
fn draw_string(
    bow: Entity,
    pull: f32,
    models: &Query<&ModelChild>,
    bows: &Query<Option<&BowBones>>,
    children: &Query<&Children>,
    names: &Query<&Name>,
    transforms: &mut Query<&mut Transform>,
    commands: &mut Commands,
) {
    let Ok(model) = models.get(bow) else {
        return;
    };
    let Ok(found) = bows.get(model.0) else {
        return;
    };
    let Some(bones) = found else {
        let find = |wanted: &str| {
            children
                .iter_descendants(model.0)
                .find(|&entity| names.get(entity).is_ok_and(|name| name.as_str() == wanted))
        };
        let nock = find(bow::NOCK_BONE);
        if nock.is_some() {
            commands.entity(model.0).insert(BowBones {
                nock,
                limbs: bow::LIMBS.iter().filter_map(|limb| find(limb)).collect(),
            });
        }
        return;
    };
    if let Some(nock) = bones.nock
        && let Ok(mut at) = transforms.get_mut(nock)
    {
        at.translation = Vec3::new(0.0, 0.0, bow::BRACE + pull);
    }
    // The limbs bend back toward the string as it comes.
    let flex = pull * 0.35;
    for (i, &limb) in bones.limbs.iter().enumerate() {
        if let Ok(mut at) = transforms.get_mut(limb) {
            let sign = if i == 0 { 1.0 } else { -1.0 };
            at.rotation = Quat::from_rotation_x(sign * flex);
        }
    }
}

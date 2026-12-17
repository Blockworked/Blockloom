//! 3D model IK, laid over the animated pose each frame: feet set on the
//! ground under them (the hips dropping so the lower one reaches) and a
//! head turned toward what `look at` names. The bones come from the
//! Animation component's `ik`; the look target is set on the tick and the
//! pose fix is presentation, after Bevy animates and before transforms
//! propagate.

use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use blockloom_core::animation::ModelIk;
use blockloom_core::creature_motion::{self as creature, Tail, TailInput, TailSettings};
use blockloom_core::foot_plant::{
    self as plant, FootInput, FootPlanter, GroundHit, PlantMode, PlantSettings, Support,
};
use blockloom_core::physics::motor;
use blockloom_protocol::RuntimeMessage;
use serde_json::Value;

use crate::bridge;
use crate::engine::{ActorId, Engine, PendingEffects};
use crate::model::{ModelChild, ModelRig};
use crate::verbs::calls;

/// What an actor's head looks at, set by `look at`.
#[derive(Component, Debug, Clone, PartialEq)]
pub enum LookTarget {
    Actor(String),
    Point(Vec3),
}

/// `look_at`, `look_at_point` and `stop_looking`, on the tick.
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
    for verb in ["look_at", "look_at_point", "stop_looking"] {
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
    head: Option<Entity>,
    leg_weights: Vec<f32>,
    look_weight: f32,
    /// Where each foot is held, when `spec.plant` isn't Follow.
    planter: FootPlanter,
    /// The fixed clock when the planter last ticked.
    ticked_at: Option<std::time::Duration>,
    /// The tail's bones, root first, and how they sway.
    tail: Vec<Entity>,
    tail_motion: Tail,
    /// Each tail bone's rotation before the sway, and the one the sway left:
    /// a bone still at what the sway left had no clip this frame, so it goes
    /// back to its base rather than turning further.
    tail_base: Vec<Option<(Quat, Quat)>>,
    /// The fixed clock when the tail last ticked, and the body's facing,
    /// height and rise speed then.
    tail_at: Option<std::time::Duration>,
    tail_body: Option<(Quat, f32, f32)>,
}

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

/// The world deltas that bend a two-bone chain `a`-`b`-`c` (hip, knee,
/// ankle) to put `c` on `target`, keeping the knee bending the way it does:
/// the upper bone's rotation, then the lower's after it.
pub fn two_bone(a: Vec3, b: Vec3, c: Vec3, target: Vec3) -> (Quat, Quat) {
    let (upper, lower) = (b - a, c - b);
    let (l1, l2) = (upper.length(), lower.length());
    let to = target - a;
    if l1 < 1e-5 || l2 < 1e-5 || to.length() < 1e-5 {
        return (Quat::IDENTITY, Quat::IDENTITY);
    }
    let dir = to.normalize();
    let d = to
        .length()
        .clamp((l1 - l2).abs() + 1e-4, (l1 + l2) * 0.9999);
    let cos_a = ((l1 * l1 + d * d - l2 * l2) / (2.0 * l1 * d)).clamp(-1.0, 1.0);
    let sin_a = (1.0 - cos_a * cos_a).max(0.0).sqrt();
    let bend = upper - dir * dir.dot(upper);
    let side = bend
        .try_normalize()
        .unwrap_or_else(|| dir.any_orthonormal_vector());
    let knee = a + dir * (l1 * cos_a) + side * (l1 * sin_a);
    let first = Quat::from_rotation_arc(upper / l1, (knee - a) / l1);
    let lower_now = (first * lower).normalize();
    let wanted = (a + dir * d - knee).normalize();
    (first, Quat::from_rotation_arc(lower_now, wanted))
}

/// The world rotation that turns `forward` toward `to`, at most `limit`
/// radians of it.
pub fn look_delta(forward: Vec3, to: Vec3, limit: f32) -> Quat {
    let (Some(forward), Some(to)) = (forward.try_normalize(), to.try_normalize()) else {
        return Quat::IDENTITY;
    };
    let full = Quat::from_rotation_arc(forward, to);
    let angle = forward.angle_between(to);
    if angle <= limit || angle < 1e-5 {
        full
    } else {
        Quat::IDENTITY.slerp(full, limit / angle)
    }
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
fn find_bones(
    actor: &str,
    scene: Entity,
    spec: &ModelIk,
    children: &Query<&Children>,
    names: &Query<&Name>,
    parents: &Query<&ChildOf>,
) -> IkBones {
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
    IkBones {
        spec: spec.clone(),
        leg_weights: vec![0.0; legs.len()],
        legs,
        hips: named(&spec.hips),
        head: named(&spec.head),
        look_weight: 0.0,
        planter: FootPlanter::new(spec.feet.len()),
        ticked_at: None,
        tail_motion: Tail::new(spec.tail.len()),
        tail: spec.tail.iter().filter_map(|bone| named(bone)).collect(),
        tail_base: vec![None; spec.tail.len()],
        tail_at: None,
        tail_body: None,
    }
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
            Has<crate::ragdoll::GettingUp>,
        ),
        Without<crate::ragdoll::Ragdoll>,
    >,
    mut rigs: Query<Option<&mut IkBones>, With<ModelRig>>,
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
    for (entity, id, child, look, wag, rising) in &actors {
        let Some(ik) = engine
            .actor(&id.0)
            .and_then(|a| a.components.animation())
            .filter(|_| engine.has_component(&id.0, "Animation"))
            .and_then(|spec| spec.ik.as_ref())
        else {
            continue;
        };
        let Ok(bones) = rigs.get_mut(child.0) else {
            continue;
        };
        let Some(mut bones) = bones else {
            commands
                .entity(child.0)
                .insert(find_bones(&id.0, child.0, ik, &children, &names, &parents));
            continue;
        };
        if bones.spec != *ik {
            *bones = find_bones(&id.0, child.0, ik, &children, &names, &parents);
        }
        let body = global(entity, &transforms, &parents);
        let up = body.rotation * Vec3::Y;

        // Feet: the ground under each, then the hips down to the lower one.
        let mut ankles = Vec::with_capacity(bones.legs.len());
        let mut hits = Vec::with_capacity(bones.legs.len());
        for leg in &bones.legs {
            let ankle = global(leg[2], &transforms, &parents).translation;
            let reach = bones.spec.foot_reach;
            let hit = rapier.as_ref().and_then(|rapier| {
                let own = |collider: Entity| {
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
                };
                let predicate =
                    |collider: Entity, _: &bevy_rapier3d::rapier::geometry::Collider| {
                        !own(collider)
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
            ankles.push(ankle);
            hits.push(hit);
        }
        let targets: Vec<Vec3> = if rising && bones.spec.plant != PlantMode::Follow {
            // Getting up from a ragdoll: nothing held from before it fell,
            // and nothing planted until the animation has the body again.
            bones.planter.reset();
            bones.ticked_at = None;
            bones.leg_weights.fill(0.0);
            ankles.clone()
        } else if bones.spec.plant == PlantMode::Follow {
            let mut targets = Vec::with_capacity(ankles.len());
            for (i, (ankle, hit)) in ankles.iter().zip(&hits).enumerate() {
                let ground = hit.map(|(_, point)| point + up * bones.spec.foot_height);
                ease(&mut bones.leg_weights[i], ground.is_some());
                targets.push(ankle.lerp(ground.unwrap_or(*ankle), bones.leg_weights[i]));
            }
            targets
        } else {
            let settings = PlantSettings {
                mode: bones.spec.plant,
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
                .map(|(ankle, hit)| FootInput {
                    animated: to_plant(*ankle),
                    // A foot is down while its animated sole is at the ground.
                    in_stance: hit.is_some_and(|(_, point)| {
                        (*ankle - point).dot(up) <= bones.spec.foot_height + STANCE_LIFT
                    }),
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
            let grounded = !motor::has_reading(&id.0, "grounded")
                || motor::read_number(&id.0, "grounded") > 0.5;
            let supports = |support: u64| Entity::try_from_bits(support).and_then(frame);
            // Contacts advance once per simulation tick, so how often the
            // frame is drawn changes nothing; between ticks a held foot
            // still follows its support as it is now.
            let (ticks, step, restarted) = fixed_ticks(fixed.as_deref(), &mut bones.ticked_at, dt);
            if restarted {
                // The clock went back: a new run.
                bones.planter.reset();
            }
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
        }
        for (leg, target) in bones.legs.iter().zip(&targets) {
            let [thigh, shin, foot] = *leg;
            let a = global(thigh, &transforms, &parents).translation;
            let b = global(shin, &transforms, &parents).translation;
            let foot_now = global(foot, &transforms, &parents);
            let (first, second) = two_bone(a, b, foot_now.translation, *target);
            turn(thigh, first, &mut transforms, &parents);
            turn(shin, second, &mut transforms, &parents);
            // The foot keeps the angle its animation gave it.
            face(foot, foot_now.rotation, &mut transforms, &parents);
        }

        // The head, toward the target from the body's own facing.
        let aim = match look {
            Some(LookTarget::Point(point)) => Some(*point),
            Some(LookTarget::Actor(other)) => engine
                .entities
                .get(other)
                .map(|&other| global(other, &transforms, &parents).translation),
            None => None,
        };
        ease(&mut bones.look_weight, aim.is_some());
        if let Some(head) = bones.head
            && bones.look_weight > 0.0
            && let Some(aim) = aim
        {
            let from = global(head, &transforms, &parents).translation;
            let forward = body.rotation * Vec3::NEG_Z;
            let delta = look_delta(forward, aim - from, bones.spec.look_limit.to_radians());
            turn(
                head,
                Quat::IDENTITY.slerp(delta, bones.look_weight),
                &mut transforms,
                &parents,
            );
        }

        // The tail, swaying on the tick from the body's own turns and falls.
        if bones.tail.len() >= 2 {
            let bones = &mut *bones;
            let (ticks, step, restarted) = fixed_ticks(fixed.as_deref(), &mut bones.tail_at, dt);
            if restarted || rising {
                bones.tail_motion.reset();
                bones.tail_body = None;
            }
            if ticks > 0 {
                let gone = (ticks as f32 * step).max(1e-4);
                let height = body.translation.dot(up);
                let input = match bones.tail_body {
                    Some((facing, last_height, last_rise)) => {
                        let rise = (height - last_height) / gone;
                        let turned = facing.inverse() * body.rotation;
                        let (axis, angle) = turned.to_axis_angle();
                        let about_up = if angle.is_finite() {
                            axis.y * angle
                        } else {
                            0.0
                        };
                        TailInput {
                            turn_rate: about_up / gone,
                            vertical_accel: (rise - last_rise) / gone,
                            wag: wag.map_or(bones.spec.tail_wag, |w| w.0),
                        }
                    }
                    None => TailInput {
                        wag: wag.map_or(bones.spec.tail_wag, |w| w.0),
                        ..Default::default()
                    },
                };
                let rise = bones
                    .tail_body
                    .map_or(0.0, |(_, last, _)| (height - last) / gone);
                bones.tail_body = Some((body.rotation, height, rise));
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
            // Back to the pose before the sway, then the rest direction in
            // the body's frame, root to tip.
            let root = global(bones.tail[0], &transforms, &parents).translation;
            let tip = global(*bones.tail.last().unwrap(), &transforms, &parents).translation;
            let back = body.rotation.inverse() * (tip - root);
            for (i, bone) in bones.tail.iter().enumerate() {
                let Ok(mut local) = transforms.get_mut(*bone) else {
                    continue;
                };
                match bones.tail_base[i] {
                    Some((base, left)) if local.rotation.abs_diff_eq(left, 1e-6) => {
                        local.rotation = base;
                    }
                    _ => bones.tail_base[i] = Some((local.rotation, local.rotation)),
                }
            }
            let root = global(bones.tail[0], &transforms, &parents).translation;
            let tip = global(*bones.tail.last().unwrap(), &transforms, &parents).translation;
            let back = body.rotation.inverse() * (tip - root);
            if let Some(back) = back.try_normalize() {
                for (bone, bend) in bones.tail.iter().zip(bones.tail_motion.pose()) {
                    let local = bend.rotation(
                        creature::Vec3::Y,
                        creature::Vec3::from_array(back.to_array()),
                    );
                    let local = Quat::from_array(local.to_array());
                    let world = body.rotation * local * body.rotation.inverse();
                    turn(*bone, world, &mut transforms, &parents);
                }
            }
            for (i, bone) in bones.tail.iter().enumerate() {
                if let (Some((_, left)), Ok(local)) =
                    (bones.tail_base[i].as_mut(), transforms.get(*bone))
                {
                    *left = local.rotation;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_bones_reach_a_target_and_keep_their_bend() {
        let (a, b, c) = (
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.5, -0.05),
            Vec3::ZERO,
        );
        let target = Vec3::new(0.0, 0.2, 0.0);
        let (first, second) = two_bone(a, b, c, target);
        let knee = a + first * (b - a);
        let ankle = knee + second * (first * (c - b));
        assert!(ankle.distance(target) < 1e-3, "ankle at {ankle}");
        // Lengths hold, and the knee still bends forward (-Z).
        assert!(((knee - a).length() - (b - a).length()).abs() < 1e-4);
        assert!(knee.z < b.z, "knee at {knee}");
        // Out of reach, the leg straightens toward it.
        let (first, second) = two_bone(a, b, c, Vec3::new(0.0, -5.0, 0.0));
        let knee = a + first * (b - a);
        let ankle = knee + second * (first * (c - b));
        assert!(ankle.x.abs() < 1e-3 && ankle.y < 0.0);
    }

    #[test]
    fn a_look_turns_no_further_than_its_limit() {
        let forward = Vec3::NEG_Z;
        let side = look_delta(forward, Vec3::X, 30f32.to_radians());
        let turned = side * forward;
        assert!((turned.angle_between(forward) - 30f32.to_radians()).abs() < 1e-4);
        assert!(turned.x > 0.0);
        let near = look_delta(forward, Vec3::new(0.1, 0.0, -1.0), 30f32.to_radians());
        assert!((near * forward).angle_between(Vec3::new(0.1, 0.0, -1.0)) < 1e-4);
    }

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

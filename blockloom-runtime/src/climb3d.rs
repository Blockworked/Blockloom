//! A climb onto a ledge laid over the animated pose: while the motor
//! mantles, the hands press on the ledge's edge, the feet walk up the face
//! and the lead foot steps onto the top, and the chest leans over it. The
//! motor owns the move; this is presentation, after the feet, head and bow
//! are solved and before transforms propagate.

use bevy::prelude::*;
use blockloom_core::animation::ModelIk;
use blockloom_core::physics::motor;

use crate::engine::{ActorId, Engine};
use crate::ik3d::{global, turn, two_bone_toward};
use crate::model::{ModelChild, ModelRig};

/// The bones a climb moves, found once on a model's scene.
#[derive(Component)]
pub struct ClimbBones {
    spec: ModelIk,
    /// Upper arm, forearm and hand of each arm.
    arms: Vec<[Entity; 3]>,
    /// Thigh, shin and foot of each leg.
    legs: Vec<[Entity; 3]>,
    spine: Vec<Entity>,
    /// How far the climb's pose is eased in.
    weight: f32,
    /// The last climb's edge and direction, held while the pose eases out.
    last: Option<motor::MantleView>,
    /// Where the body was when `last` was read.
    last_body: Vec3,
}

/// How long the climb's pose takes to ease in or out, in seconds.
const EASE: f32 = 0.12;
/// How far the chest leans over the ledge at most, in radians.
const LEAN: f32 = 0.45;

fn chain(
    end: &str,
    find: &impl Fn(&str) -> Option<Entity>,
    parents: &Query<&ChildOf>,
) -> Option<[Entity; 3]> {
    let end = find(end)?;
    let middle = parents.get(end).ok()?.parent();
    let top = parents.get(middle).ok()?.parent();
    Some([top, middle, end])
}

fn find_climb_bones(
    scene: Entity,
    spec: &ModelIk,
    children: &Query<&Children>,
    names: &Query<&Name>,
    parents: &Query<&ChildOf>,
) -> ClimbBones {
    let find = |wanted: &str| {
        children.iter_descendants(scene).find(|&entity| {
            names
                .get(entity)
                .is_ok_and(|name| name.as_str().eq_ignore_ascii_case(wanted))
        })
    };
    ClimbBones {
        spec: spec.clone(),
        arms: spec
            .hands
            .iter()
            .filter_map(|hand| chain(hand, &find, parents))
            .collect(),
        legs: spec
            .feet
            .iter()
            .filter_map(|foot| chain(foot, &find, parents))
            .collect(),
        spine: spec.spine.iter().filter_map(|bone| find(bone)).collect(),
        weight: 0.0,
        last: None,
        last_body: Vec3::ZERO,
    }
}

fn bevy(v: [f32; 3]) -> Vec3 {
    Vec3::from_array(v)
}

/// Smoothstep: no jerk at either end.
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Poses every climbing model over its animation.
#[allow(clippy::too_many_arguments)]
pub fn pose_climbs(
    mut commands: Commands,
    time: Res<Time>,
    engine: NonSend<Engine>,
    actors: Query<(Entity, &ActorId, &ModelChild)>,
    mut rigs: Query<Option<&mut ClimbBones>, With<ModelRig>>,
    children: Query<&Children>,
    names: Query<&Name>,
    parents: Query<&ChildOf>,
    mut transforms: Query<&mut Transform>,
) {
    let step = time.delta_secs() / EASE;
    for (entity, id, child) in &actors {
        if !motor::has(&id.0) {
            continue;
        }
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
        let Some(mut bones) = found else {
            commands
                .entity(child.0)
                .insert(find_climb_bones(child.0, ik, &children, &names, &parents));
            continue;
        };
        if bones.spec != *ik {
            commands
                .entity(child.0)
                .insert(find_climb_bones(child.0, ik, &children, &names, &parents));
            continue;
        }
        let body = global(entity, &transforms, &parents);
        let up = body.rotation * Vec3::Y;
        let now = motor::mantle_of(&id.0);
        bones.weight = (bones.weight + if now.is_some() { step } else { -step }).clamp(0.0, 1.0);
        if let Some(view) = now {
            bones.last = Some(view);
            bones.last_body = body.translation;
        }
        let Some(view) = bones.last.filter(|_| bones.weight > 0.0) else {
            continue;
        };
        // The edge stays put in the world while the body climbs past it.
        let edge = match now {
            Some(view) => body.translation + bevy(view.edge),
            None => bones.last_body + bevy(view.edge),
        };
        let into = bevy(view.into);
        let side = into.cross(up).normalize_or(Vec3::X);
        let p = if now.is_some() { view.progress } else { 1.0 };
        let weight = ease(bones.weight);

        // The chest leans over the ledge as it comes up to it.
        if !bones.spine.is_empty() {
            let lean = LEAN * ease((p - 0.15) / 0.35) * (1.0 - ease((p - 0.75) / 0.25)) * weight;
            let share = Quat::from_axis_angle(
                up.cross(into).normalize_or(side),
                lean / bones.spine.len() as f32,
            );
            for &bone in &bones.spine {
                turn(bone, share, &mut transforms, &parents);
            }
        }

        // Hands on the edge, shoulder width apart, until the last push.
        let hand_weight = weight * (1.0 - ease((p - 0.8) / 0.2));
        if hand_weight > 0.0 && bones.arms.len() >= 2 {
            let shoulders: Vec<Vec3> = bones
                .arms
                .iter()
                .map(|arm| global(arm[0], &transforms, &parents).translation)
                .collect();
            let middle = shoulders.iter().copied().sum::<Vec3>() / shoulders.len() as f32;
            let width = shoulders[0].distance(shoulders[1]).max(0.1);
            for (arm, shoulder) in bones.arms.clone().iter().zip(&shoulders) {
                let out = if (*shoulder - middle).dot(side) >= 0.0 {
                    side
                } else {
                    -side
                };
                let wrist = edge + out * (width * 0.55) + into * 0.06 + up * 0.05;
                let a = global(arm[0], &transforms, &parents).translation;
                let b = global(arm[1], &transforms, &parents).translation;
                let c = global(arm[2], &transforms, &parents).translation;
                let pole = (-into + out * 0.8 + up * 0.2).normalize();
                let (first, second) = two_bone_toward(a, b, c, c.lerp(wrist, hand_weight), pole);
                turn(arm[0], first, &mut transforms, &parents);
                turn(arm[1], second, &mut transforms, &parents);
            }
        }

        // Feet up the face, then the lead foot onto the top.
        if bones.legs.len() >= 2 {
            let foot_height = bones.spec.foot_height;
            let onto = ease((p - 0.5) / 0.3);
            let follow = ease((p - 0.8) / 0.2);
            for (i, leg) in bones.legs.clone().iter().enumerate() {
                let hip = global(leg[0], &transforms, &parents).translation;
                let out = if (hip - body.translation).dot(side) >= 0.0 {
                    side
                } else {
                    -side
                };
                // The leg that steps up first is the second one named.
                let lead = i == 1;
                let on_face =
                    edge - into * 0.12 + out * 0.12 - up * (if lead { 0.45 } else { 0.7 });
                let on_top = edge + into * 0.25 + out * 0.12 + up * foot_height;
                let goal = on_face.lerp(on_top, if lead { onto } else { follow });
                let leg_weight = weight * (1.0 - ease((p - 0.85) / 0.15));
                let a = hip;
                let b = global(leg[1], &transforms, &parents).translation;
                let c = global(leg[2], &transforms, &parents).translation;
                let pole = (into + up * 0.3).normalize();
                let (first, second) = two_bone_toward(a, b, c, c.lerp(goal, leg_weight), pole);
                turn(leg[0], first, &mut transforms, &parents);
                turn(leg[1], second, &mut transforms, &parents);
            }
        }
    }
}

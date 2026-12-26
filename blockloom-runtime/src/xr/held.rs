//! Draws what a hand holds or wears in the hand. The simulation carries a held actor
//! on its own fixed tick, a tick or two behind the headset; drawn from the
//! hand's newest pose, it never trails the hand. Where the simulation's
//! body is held back (against a wall), the drawing goes with the body.

use super::PlayerSpace;
use crate::engine::{ActorId, Engine};
use crate::grab::worn::worn;
use crate::grab::{HeldNow, from_core, pose_of_transform, quat_from_core};
use bevy::math::Affine3A;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use blockloom_core::grab::{Hand, Pose};

/// How far the simulation's pose may lag the hand and still be drawn in it.
const STUCK_FROM: f32 = 0.05;
/// Past this it is drawn wholly where the simulation has it.
const STUCK_AT: f32 = 0.25;

/// Where to draw a held actor: in the hand, unless the simulation has it
/// somewhere else for a reason.
pub(super) fn drawn(simulated: &Transform, in_hand: &Pose) -> Transform {
    let position = from_core(in_hand.position);
    let gap = simulated.translation.distance(position);
    let t = ((gap - STUCK_FROM) / (STUCK_AT - STUCK_FROM)).clamp(0.0, 1.0);
    let hand = Transform {
        translation: position,
        rotation: quat_from_core(in_hand.rotation),
        scale: simulated.scale,
    };
    if t <= 0.0 {
        return hand;
    }
    Transform {
        translation: hand.translation.lerp(simulated.translation, t),
        rotation: hand.rotation.slerp(simulated.rotation, t),
        scale: simulated.scale,
    }
}

pub fn hold_in_hand(
    engine: NonSend<Engine>,
    held: Res<HeldNow>,
    own: Res<crate::vr_player::OwnSeat>,
    player: Res<PlayerSpace>,
    track: Res<crate::vr_player::VrTrack>,
    fixed: Res<Time<Fixed>>,
    mut actors: Query<&mut Transform, With<ActorId>>,
) {
    if !engine.running {
        return;
    }
    // The player is drawn on a clock of their own, a little behind.
    let ahead = if player.origin.is_some() {
        track.ahead(fixed.overstep_fraction())
    } else {
        Vec3::ZERO
    };
    let grip = |hand: Hand| {
        let hand = player.hand(hand);
        let grip = player.root * hand.grip;
        let pose = pose_of_transform(grip.translation, grip.rotation);
        hand.tracked.then_some(pose)
    };
    // Only this world's own player's hands are newer here than the simulation's.
    let held = held.0.iter().filter_map(|held| {
        let at = held.target(|(seat, hand)| grip(hand).filter(|_| seat == own.0))?;
        Some((held.actor.as_str(), at))
    });
    let worn = worn(&engine).filter_map(|worn| {
        let part = worn
            .spec
            .part
            .hand()
            .filter(|_| worn.spec.player == own.0)?;
        Some((worn.id, grip(part)?.then(&worn.spec.sits())))
    });
    let mut moved: HashMap<&str, Affine3A> = HashMap::default();
    for (id, in_hand) in held.chain(worn) {
        let Some(&entity) = engine.entities.get(id) else {
            continue;
        };
        let Ok(mut transform) = actors.get_mut(entity) else {
            continue;
        };
        let was = transform.compute_affine();
        transform.translation -= ahead;
        *transform = drawn(&transform, &in_hand);
        moved.insert(id, transform.compute_affine() * was.inverse());
    }
    bring(&engine, &moved, &mut actors);
}

/// Takes what hangs off actors drawn somewhere else than the simulation has
/// them along: a gun's barrel, a glove's fingers.
pub(super) fn bring(
    engine: &Engine,
    moved: &HashMap<&str, Affine3A>,
    actors: &mut Query<&mut Transform, With<ActorId>>,
) {
    if moved.is_empty() {
        return;
    }
    for id in engine.parents.keys() {
        if moved.contains_key(id.as_str()) {
            continue;
        }
        let shift = engine.parents_of(id).find_map(|parent| moved.get(parent));
        if let Some(shift) = shift
            && let Some(&entity) = engine.entities.get(id)
            && let Ok(mut transform) = actors.get_mut(entity)
        {
            *transform = Transform::from_matrix(Mat4::from(*shift * transform.compute_affine()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_actor_close_to_the_hand_is_drawn_in_it() {
        let turn = Quat::from_rotation_y(0.5);
        let hand = pose_of_transform(Vec3::new(0.0, 1.0, 0.0), turn);
        let simulated = Transform::from_xyz(0.02, 1.0, 0.0).with_scale(Vec3::splat(2.0));
        let at = drawn(&simulated, &hand);
        assert_eq!(at.translation, Vec3::new(0.0, 1.0, 0.0));
        assert!(at.rotation.abs_diff_eq(turn, 1e-6));
        assert_eq!(at.scale, Vec3::splat(2.0));
    }

    #[test]
    fn a_held_actor_stuck_behind_a_wall_is_drawn_where_it_is() {
        let hand = pose_of_transform(Vec3::new(1.0, 1.0, 0.0), Quat::IDENTITY);
        let simulated = Transform::from_xyz(0.0, 1.0, 0.0);
        assert_eq!(drawn(&simulated, &hand).translation, simulated.translation);
        let between = drawn(&Transform::from_xyz(0.85, 1.0, 0.0), &hand)
            .translation
            .x;
        assert!(between > 0.85 && between < 1.0, "{between}");
    }
}

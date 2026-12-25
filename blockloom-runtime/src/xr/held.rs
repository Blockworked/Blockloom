//! Draws what a hand holds in the hand. The simulation carries a held actor
//! on its own fixed tick, a tick or two behind the headset; drawn from the
//! hand's newest pose, it never trails the hand. Where the simulation's
//! body is held back (against a wall), the drawing goes with the body.

use super::PlayerSpace;
use crate::engine::{ActorId, Engine};
use crate::grab::{HeldNow, from_core, pose_of_transform, quat_from_core};
use bevy::prelude::*;
use blockloom_core::grab::Pose;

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

pub(super) fn hold_in_hand(
    engine: NonSend<Engine>,
    held: Res<HeldNow>,
    player: Res<PlayerSpace>,
    track: Res<crate::vr_player::VrTrack>,
    fixed: Res<Time<Fixed>>,
    mut actors: Query<(&mut Transform, Has<ChildOf>), With<ActorId>>,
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
    for (index, hand) in [player.left, player.right].into_iter().enumerate() {
        let Some(hold) = &held.0[index] else {
            continue;
        };
        if !hand.tracked {
            continue;
        }
        let Some(&entity) = engine.entities.get(&hold.actor) else {
            continue;
        };
        // A child's transform is in its parent's frame: leave it to the tick.
        let Ok((mut transform, false)) = actors.get_mut(entity) else {
            continue;
        };
        let grip = player.root * hand.grip;
        let in_hand = pose_of_transform(grip.translation, grip.rotation).then(&hold.pose());
        transform.translation -= ahead;
        *transform = drawn(&transform, &in_hand);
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

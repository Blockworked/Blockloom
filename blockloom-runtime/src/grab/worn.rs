//! Actors worn on the player's hands (`VrHand`): a glove, a claw, a
//! controller. The simulation puts them on the hand each tick like something
//! held, so they are where everybody else sees them, touch what they touch,
//! and answer to blocks.

use super::{Bodies, Hold, carry, pose_of, put};
use crate::engine::{ActorId, Engine};
use bevy::ecs::entity::EntityHashMap;
use bevy::prelude::*;
use blockloom_core::grab::{Hand, VrHandSpec};
use std::collections::HashMap;

/// Every actor a hand wears now, and how.
pub fn worn(engine: &Engine) -> impl Iterator<Item = (&str, Entity, VrHandSpec)> {
    engine.attached.carriers("VrHand").filter_map(|id| {
        let entity = *engine.entities.get(id)?;
        let spec = *engine.actor(id)?.components.vr_hand()?;
        spec.enabled.then_some((id.as_str(), entity, spec))
    })
}

/// Puts what the hands wear on them. A hand the headset doesn't see, and a
/// game played flat, has nothing to put them on, so they go out of sight.
pub(super) fn wear(
    engine: NonSend<Engine>,
    time: Res<Time<Fixed>>,
    stand: Option<Res<crate::vr_player::VrStand>>,
    mut bodies: Bodies,
    mut sight: Query<&mut Visibility, With<ActorId>>,
    mut shown: Local<EntityHashMap<bool>>,
    mut jumps: Local<(u32, u32)>,
) {
    if !engine.running {
        shown.clear();
        return;
    }
    if engine.paused {
        return;
    }
    let vr = blockloom_core::sense::read(|sensors| sensors.vr);
    let now = (vr.jumps, stand.map_or(0, |stand| stand.jumps));
    let leapt = std::mem::replace(&mut *jumps, now) != now;
    shown.retain(|entity, _| sight.contains(*entity));
    let mut look = |id: &str, entity: Entity, seen: bool| {
        // Only when it changes: the game may hide a hand of its own accord.
        if shown.insert(entity, seen) != Some(seen)
            && let Ok(mut sight) = sight.get_mut(entity)
        {
            let ought = seen && engine.actor(id).is_some_and(|actor| actor.visible());
            sight.set_if_neq(if ought {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            });
        }
    };
    let mut hands = HashMap::new();
    for (id, entity, spec) in worn(&engine) {
        let sense = match spec.hand {
            Hand::Left => vr.left,
            Hand::Right => vr.right,
        };
        let seen = vr.on && sense.tracked;
        look(id, entity, seen);
        hands.insert(id, seen);
        if !seen {
            continue;
        }
        let hold = Hold {
            actor: String::new(),
            entity,
            offset: spec.grip(),
            was: None,
        };
        let grip = pose_of(&sense);
        if leapt {
            put(&hold, grip, &mut bodies);
        } else {
            carry(&hold, grip, time.timestep().as_secs_f32(), &mut bodies);
        }
    }
    if hands.is_empty() {
        return;
    }
    // The fingers come and go with their hand.
    for id in engine.parents.keys() {
        if let Some(&seen) = engine.parents_of(id).find_map(|parent| hands.get(parent))
            && let Some(&entity) = engine.entities.get(id)
        {
            look(id, entity, seen);
        }
    }
}

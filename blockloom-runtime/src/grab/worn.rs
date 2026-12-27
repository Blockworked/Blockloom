//! Actors worn on a headset player's hands or head (`VrWorn`): a glove, a
//! claw, a helmet. The simulation puts them there each tick like something
//! held, so they are where everybody else sees them, touch what they touch,
//! and answer to blocks.

use super::{Bodies, Hands, carry, hand_of, pose_of, put};
use crate::engine::{ActorId, Engine};
use bevy::ecs::entity::EntityHashMap;
use bevy::prelude::*;
use blockloom_core::grab::VrWornSpec;
use blockloom_core::sense;
use std::collections::HashMap;

/// An actor a player wears.
pub struct Worn<'a> {
    pub id: &'a str,
    pub entity: Entity,
    pub spec: VrWornSpec,
}

/// Every actor a player wears now.
pub fn worn(engine: &Engine) -> impl Iterator<Item = Worn<'_>> {
    engine.attached.carriers("VrWorn").filter_map(|id| {
        let entity = *engine.entities.get(id)?;
        let spec = *engine.actor(id)?.components.vr_worn()?;
        spec.enabled.then_some(Worn { id, entity, spec })
    })
}

/// Puts what the players wear on them. A hand no headset sees, and a player
/// without one, has nothing to put them on, so they go out of sight.
pub(super) fn wear(
    engine: NonSend<Engine>,
    time: Res<Time<Fixed>>,
    hands: Res<Hands>,
    mut bodies: Bodies,
    mut sight: Query<&mut Visibility, With<ActorId>>,
    mut shown: Local<EntityHashMap<bool>>,
) {
    if !engine.running {
        shown.clear();
        return;
    }
    if engine.paused {
        return;
    }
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
    let mut dressed = HashMap::new();
    for Worn { id, entity, spec } in worn(&engine) {
        let vr = sense::vr(spec.player);
        let part = spec.part.hand().map_or(vr.head, |hand| hand_of(&vr, hand));
        let seen = vr.on && part.tracked;
        look(id, entity, seen);
        dressed.insert(id, seen);
        if !seen {
            continue;
        }
        let target = pose_of(&part).then(&spec.sits());
        if hands.leapt.contains(&spec.player) {
            put(entity, &target, &mut bodies);
        } else {
            carry(entity, &target, time.timestep().as_secs_f32(), &mut bodies);
        }
    }
    if dressed.is_empty() {
        return;
    }
    // The fingers come and go with their hand.
    for id in engine.parents.keys() {
        if let Some(&seen) = engine.parents_of(id).find_map(|parent| dressed.get(parent))
            && let Some(&entity) = engine.entities.get(id)
        {
            look(id, entity, seen);
        }
    }
}

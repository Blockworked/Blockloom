//! The host drives existing actors before Rapier sync, including staged loads.
//! A drive is absolute, so a replay or repeated frame cannot move it twice.
use crate::engine::Engine;
use crate::living::{Living, lock};
use bevy::prelude::*;

pub(crate) fn project(
    engine: NonSend<Engine>,
    living: Res<Living>,
    mut poses: Query<&mut Transform>,
) {
    if !engine.running || !engine.project.living.enabled {
        return;
    }
    let Some(spec) = engine
        .project
        .living
        .materials
        .as_ref()
        .filter(|s| !s.bindings.is_empty())
    else {
        return;
    };
    let Some(world) = living.world_for(&engine) else {
        return;
    };
    let world = lock(world);
    for b in &spec.bindings {
        let Some(actor) = engine.project.active_scene().actor(&b.actor) else {
            continue;
        };
        let Some(&entity) = engine.entities.get(&b.actor) else {
            continue;
        };
        let Some(value) = living.staged_drive().map_or_else(
            || world.material_value(&b.cell, &b.property).ok(),
            |change| world.staged_drive(change, b),
        ) else {
            continue;
        };
        let Ok(mut transform) = poses.get_mut(entity) else {
            continue;
        };
        let offset = Vec3::from_array(b.travel_mm.map(|mm| mm as f32 * 0.001));
        let position = Vec3::from_array(actor.placement().position)
            + offset * (value.clamp(0, b.full) as f32 / b.full as f32);
        if transform.translation != position {
            transform.translation = position;
        }
    }
}

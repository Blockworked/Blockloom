//! The scene view's Probe tool: a click on a terrain asks the editor why
//! things grow there, and the spot it answers about is marked.

use super::{Terrained, raycast};
use crate::edit::{SceneEditor, editing};
use crate::engine::Engine;
use bevy::prelude::*;
use blockloom_protocol::{RuntimeMessage, SceneTool};

const FULL: Color = Color::srgb(0.35, 0.95, 0.45);
const EMPTY: Color = Color::srgb(1.0, 0.45, 0.3);
const REACH: Color = Color::srgb(0.95, 0.85, 0.35);

pub fn probe(
    mut editor: ResMut<SceneEditor>,
    engine: NonSend<Engine>,
    mut pressed: Local<bool>,
    roots: Query<(&Transform, &Terrained)>,
    mut gizmos: Gizmos,
) {
    if !editing(&engine, &editor) {
        return;
    }
    let mark = &engine.terrain_mark;
    if let Some(actor) = &mark.actor
        && let Some((transform, built)) = drawn(&engine, &roots, actor)
    {
        let affine = transform.compute_affine();
        let spot = Vec3::from(mark.spot);
        let color = if mark.full { FULL } else { EMPTY };
        let at = |local: Vec3| affine.transform_point3(local + Vec3::Y * 0.06);
        let flat = Quat::from_rotation_arc(Vec3::Z, Vec3::Y);
        for radius in [0.12, 0.3] {
            gizmos.circle(Isometry3d::new(at(spot), flat), radius, color);
        }
        gizmos.line(at(spot), at(spot + Vec3::Y * 1.2), color);
        let geometry = &built.geometry;
        for &[x, z] in &mark.to {
            let y = geometry.field.height_at(&geometry.shape, x, z);
            let end = Vec3::new(x, y.unwrap_or(spot.y), z);
            gizmos.line(at(spot), at(end), REACH);
            gizmos.circle(Isometry3d::new(at(end), flat), 0.15, REACH);
        }
    }
    let (down, clicked) = (editor.brushing, editor.brushing && !*pressed);
    *pressed = down;
    if editor.view.tool != SceneTool::Probe {
        return;
    }
    let Some((actor, ray)) = editor.selected.clone().zip(editor.pointer_ray) else {
        return;
    };
    let Some((transform, built)) = drawn(&engine, &roots, &actor) else {
        return;
    };
    let inverse = transform.compute_affine().inverse();
    let origin = inverse.transform_point3(ray.origin);
    let direction = inverse
        .transform_vector3(*ray.direction)
        .normalize_or_zero();
    let geometry = &built.geometry;
    let Some(at) = raycast(
        &geometry.field,
        &geometry.shape,
        origin,
        direction,
        20_000.0,
    ) else {
        return;
    };
    let facing = Quat::from_rotation_arc(Vec3::Z, transform.up().into());
    let over = transform.transform_point(at + Vec3::Y * 0.05);
    gizmos.circle(Isometry3d::new(over, facing), 0.3, Color::WHITE);
    if clicked {
        editor.tell(RuntimeMessage::TerrainProbed {
            actor,
            at: [at.x, at.z],
        });
    }
}

fn drawn<'a>(
    engine: &Engine,
    roots: &'a Query<(&Transform, &Terrained)>,
    actor: &str,
) -> Option<(&'a Transform, &'a super::Built)> {
    let root = engine.entities.get(actor)?;
    let (transform, terrained) = roots.get(*root).ok()?;
    Some((transform, terrained.built.as_deref()?))
}

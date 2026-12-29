//! One mutable drawing per curtain. The actor and Rapier never own its mesh.
mod fabric;
mod grid;
#[cfg(test)]
mod tests;

use super::Surface;
use crate::engine::Engine;
use crate::physics_install::PoseSmoothing;
use bevy::camera::primitives::MeshAabb;
use bevy::prelude::*;
use blockloom_core::physics::Interpolation;

// Share lifetime with the actor without inheriting its transform a second time.
#[derive(Component)]
#[relationship(relationship_target = Drawings)]
pub(crate) struct DrawFor(Entity);

#[derive(Component)]
#[relationship_target(relationship = DrawFor, linked_spawn)]
pub(crate) struct Drawings(Vec<Entity>);

#[derive(Component)]
pub(crate) struct Sheet {
    revision: u64,
    triangles: Vec<[u32; 3]>,
}

#[derive(Default)]
pub(crate) struct Scratch {
    points: Vec<Vec3>,
    normals: Vec<Vec3>,
    patterns: fabric::Patterns,
}

fn sample(
    surface: &Surface,
    revision: u64,
    rest: &Transform,
    points: &mut Vec<Vec3>,
    alpha: f32,
) -> bool {
    let spec = &surface.spec;
    let [cols, rows] = spec.grid;
    let count = (cols * rows) as usize;
    points.clear();
    if let Some(frame) = &surface.frame {
        if frame.side.is_some()
            || Some(frame.generation) != surface.generation
            || frame.revision != revision
            || frame.current.len() != count
            || frame.previous.len() != count
        {
            return false;
        }
        // Particle positions already include the socket and carrier transforms.
        points.extend(
            frame
                .previous
                .iter()
                .zip(&frame.current)
                .map(|(&a, &b)| a.lerp(b, alpha)),
        );
    } else {
        let pose = rest.compute_affine();
        points.extend((0..count as u32).map(|i| pose.transform_point3(spec.rest(i).into())));
    }
    points.iter().all(|p| p.is_finite())
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn draw(
    mut commands: Commands,
    engine: NonSend<Engine>,
    fixed: Res<Time<Fixed>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut scratch: Local<Scratch>,
    actors: Query<(
        Entity,
        &Surface,
        &Transform,
        &InheritedVisibility,
        Option<&Drawings>,
    )>,
    drawings: Query<(Entity, &DrawFor, &Sheet, &Mesh3d, &InheritedVisibility)>,
    smoothing: Query<&PoseSmoothing>,
) {
    // Removing the component also retires the mesh when the actor itself survives.
    for (entity, owner, ..) in &drawings {
        if !actors.contains(owner.0) {
            commands.entity(entity).try_despawn();
        }
    }
    let overstep = fixed.overstep_fraction();
    let scratch = &mut *scratch;
    for (actor, surface, rest, visible, parts) in &actors {
        let old = parts
            .and_then(|parts| parts.0.first())
            .and_then(|&id| drawings.get(id).ok());
        let spec = &surface.spec;
        let revision = spec.revision();
        let reuse = old.filter(|(_, _, sheet, handle, _)| {
            sheet.revision == revision && meshes.contains(&handle.0)
        });
        if reuse.is_none() {
            if let Some((entity, ..)) = old {
                commands.entity(entity).try_despawn();
            }
            if !visible.get() || spec.validate().is_err() {
                continue;
            }
        }
        if !visible.get() {
            if let Some((entity, _, _, _, was)) = reuse
                && was.get()
            {
                commands
                    .entity(entity)
                    .insert((Visibility::Hidden, InheritedVisibility::HIDDEN));
            }
            continue;
        }
        // Use the pin actor's display time so a moving rod and its loops stay together.
        let mode = engine
            .entities
            .get(&spec.target)
            .and_then(|&e| smoothing.get(e).ok());
        let alpha = match mode.map(|m| m.0) {
            _ if !engine.running || engine.paused => 1.,
            Some(Interpolation::None) => 1.,
            Some(Interpolation::Extrapolate) => 1. + overstep,
            _ => overstep,
        };
        if surface.invalid || !sample(surface, revision, rest, &mut scratch.points, alpha) {
            if let Some((entity, ..)) = reuse {
                commands.entity(entity).try_despawn();
            }
            continue;
        }
        if let Some((entity, _, sheet, handle, was)) = reuse {
            if !was.get() {
                commands
                    .entity(entity)
                    .insert((Visibility::Visible, InheritedVisibility::VISIBLE));
            }
            // A sleeping sheet must not upload another copy on every redraw.
            if grid::unchanged(meshes.get(&handle.0).unwrap(), &scratch.points) {
                continue;
            }
            let mesh = meshes.get_mut(&handle.0).unwrap().into_inner();
            grid::deform(mesh, sheet, spec.grid, scratch);
            commands.entity(entity).insert(mesh.get_aabb().unwrap());
        } else {
            let sheet = Sheet {
                revision,
                triangles: spec.triangles(),
            };
            let mut mesh = grid::mesh(&sheet, spec.grid);
            grid::deform(&mut mesh, &sheet, spec.grid, scratch);
            let material = fabric::material(spec, &mut images, &mut scratch.patterns);
            commands.spawn((
                Name::new("Cloth surface"),
                DrawFor(actor),
                sheet,
                mesh.get_aabb().unwrap(),
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(materials.add(material)),
                Transform::IDENTITY,
                GlobalTransform::IDENTITY,
                Visibility::Visible,
                InheritedVisibility::VISIBLE,
            ));
        }
    }
}

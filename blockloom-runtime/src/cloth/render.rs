//! Each curtain owns its mutable drawings, separate from the actor and Rapier.
mod fabric;
mod grid;
mod split;
#[cfg(test)]
mod tests;

use super::Surface;
use crate::doorways3::camera::RoomViews;
use crate::engine::Engine;
use crate::physics_install::PoseSmoothing;
use bevy::camera::primitives::MeshAabb;
use bevy::prelude::*;
use blockloom_core::physics::Interpolation;
use split::{Chart, FragmentOf, Other};

pub(crate) type ClothMesh = Or<(With<Sheet>, With<FragmentOf>)>;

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
    lattice: Option<Box<Mesh>>,
    chart: Option<Chart>,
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
        if Some(frame.generation) != surface.generation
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
    mut drawings: Query<(
        Entity,
        &DrawFor,
        &mut Sheet,
        &Mesh3d,
        &MeshMaterial3d<StandardMaterial>,
        &InheritedVisibility,
        Option<&Other>,
    )>,
    fragments: Query<&Mesh3d, With<FragmentOf>>,
    views: Option<Res<RoomViews>>,
    smoothing: Query<&PoseSmoothing>,
) {
    // Removing the component also retires the mesh when the actor itself survives.
    for (entity, owner, ..) in &drawings {
        if !actors.contains(owner.0) {
            commands.entity(entity).try_despawn();
        }
    }
    let overstep = fixed.overstep_fraction();
    // The camera clock also overrides pose smoothing for rods outside either room.
    let shared = views.as_deref().filter(|v| v.moving_geometry().is_some());
    let scratch = &mut *scratch;
    for (actor, surface, rest, visible, parts) in &actors {
        let old = parts
            .and_then(|parts| parts.0.first())
            .and_then(|&id| drawings.get(id).ok());
        let spec = &surface.spec;
        let revision = spec.revision();
        let reuse = old.filter(|(_, _, sheet, handle, ..)| {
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
        if let Some((entity, _, _, _, _, was, other)) = reuse
            && was.get() != visible.get()
        {
            let v = if visible.get() {
                Visibility::Visible
            } else {
                Visibility::Hidden
            };
            for draw in [Some(entity), other.map(Other::entity)]
                .into_iter()
                .flatten()
            {
                commands.entity(draw).insert((v, *visible));
            }
        }
        if !visible.get() {
            continue;
        }
        let chart = Chart::read(surface, views.as_deref());
        // Use the pin actor's display time so a moving rod and its loops stay together.
        let mode = engine
            .entities
            .get(&spec.target)
            .and_then(|&e| smoothing.get(e).ok());
        let alpha = match mode.map(|m| m.0) {
            _ if !engine.running || engine.paused => 1.,
            _ if shared.is_some_and(|v| v.history.held()) => 1.,
            _ if shared.is_some() || chart.is_some() => overstep.clamp(0., 1.),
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
        if let Some(chart) = chart {
            // Subtract the opening centre first to preserve small folds between distant rooms.
            let origin = chart.origin();
            for p in &mut scratch.points {
                *p -= origin;
            }
        }
        if let Some((entity, _, sheet, handle, _, _, other)) = reuse {
            let intact = match (sheet.lattice.is_some(), other) {
                (false, None) => true,
                (true, Some(part)) => fragments
                    .get(part.entity())
                    .is_ok_and(|m| meshes.contains(&m.0)),
                _ => false,
            };
            let grid = sheet
                .lattice
                .as_deref()
                .unwrap_or_else(|| meshes.get(&handle.0).unwrap());
            if intact && chart == sheet.chart && grid::unchanged(grid, &scratch.points) {
                continue;
            }
            let (_, _, mut sheet, handle, material, _, other) = drawings.get_mut(entity).unwrap();
            let mesh = meshes.get_mut(&handle.0).unwrap().into_inner();
            let (pose, part) = sheet.stage(mesh, spec.grid, scratch, chart);
            commands.entity(entity).insert((
                mesh.get_aabb().unwrap(),
                pose,
                GlobalTransform::from(pose),
            ));
            split::publish(
                &mut commands,
                &mut meshes,
                &fragments,
                entity,
                other,
                material,
                part,
            );
        } else {
            let mut sheet = Sheet {
                revision,
                triangles: spec.triangles(),
                lattice: None,
                chart: None,
            };
            let mut mesh = grid::mesh(&sheet, spec.grid);
            let (pose, part) = sheet.stage(&mut mesh, spec.grid, scratch, chart);
            let fabric = fabric::material(spec, &mut images, &mut scratch.patterns);
            let material = MeshMaterial3d(materials.add(fabric));
            let primary = commands
                .spawn((
                    Name::new("Cloth surface"),
                    DrawFor(actor),
                    sheet,
                    mesh.get_aabb().unwrap(),
                    Mesh3d(meshes.add(mesh)),
                    material.clone(),
                    pose,
                    GlobalTransform::from(pose),
                    Visibility::Visible,
                    InheritedVisibility::VISIBLE,
                ))
                .id();
            split::publish(
                &mut commands,
                &mut meshes,
                &fragments,
                primary,
                None,
                &material,
                part,
            );
        }
    }
}

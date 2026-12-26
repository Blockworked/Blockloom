//! Draw the two parts of a straddling primitive after interpolation and LOD selection.
mod split;
use super::*;
use crate::batching::InstancedMaterial;
use crate::culling::LodGroup;
use crate::engine::{ActorId, Dimension};
use crate::materials::{BoxMaterial, GraphMaterial3d};
use bevy::camera::primitives::MeshAabb;
use bevy::mesh::MeshTag;
use blockloom_core::scene::Visual;

#[derive(PartialEq)]
enum Look {
    Plain(Handle<InstancedMaterial>, MeshTag),
    Projected(Handle<BoxMaterial>),
    Graph(Handle<GraphMaterial3d>),
}

impl Look {
    fn attach(&self, commands: &mut Commands, entity: Entity) {
        let mut draw = commands.entity(entity);
        draw.remove::<(
            MeshMaterial3d<InstancedMaterial>,
            MeshTag,
            MeshMaterial3d<BoxMaterial>,
            MeshMaterial3d<GraphMaterial3d>,
        )>();
        match self {
            Self::Plain(handle, tag) => draw.insert((MeshMaterial3d(handle.clone()), tag.clone())),
            Self::Projected(handle) => draw.insert(MeshMaterial3d(handle.clone())),
            Self::Graph(handle) => draw.insert(MeshMaterial3d(handle.clone())),
        };
    }
}

struct Cut {
    original: Handle<Mesh>,
    near: Handle<Mesh>,
    far: Handle<Mesh>,
    draw: Entity,
    look: Look,
    key: (Transform, Doorway3, Side),
    seen: bool,
}

#[derive(Default)]
pub(crate) struct Drawings {
    rooms: RoomLinks,
    cuts: EntityHashMap<Cut>,
}

fn through(links: &[Link], pose: &Transform, half: Vec3) -> Option<(Doorway3, Side)> {
    let centre = pose.translation.to_array().into();
    let axes = pose.compute_affine().matrix3;
    let size =
        (axes.x_axis.abs() * half.x + axes.y_axis.abs() * half.y + axes.z_axis.abs() * half.z)
            .to_array()
            .into();
    for link in links {
        for (side, room) in link.sides() {
            let face = link.door.openings[side as usize];
            if room.contains(pose.translation.to_array())
                && face.depth(centre) + face.normal.abs().dot(size) > 0.
                && face.overlaps(centre, size)
            {
                return Some((link.door, side));
            }
        }
    }
    None
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn draw(
    mut commands: Commands,
    dimension: Res<Dimension>,
    engine: NonSend<Engine>,
    level: Res<Level>,
    mut state: Local<Drawings>,
    mut meshes: ResMut<Assets<Mesh>>,
    poses: Query<&Transform>,
    mut drawings: Query<&mut Mesh3d, With<ActorId>>,
    bodies: Query<(
        Entity,
        &ActorId,
        &rp::RigidBody,
        &InheritedVisibility,
        Option<&LodGroup>,
        Option<&MeshMaterial3d<InstancedMaterial>>,
        Option<&MeshTag>,
        Option<&MeshMaterial3d<BoxMaterial>>,
        Option<&MeshMaterial3d<GraphMaterial3d>>,
    )>,
) {
    let Drawings { rooms, cuts } = &mut *state;
    if dimension.0.is_3d() {
        rooms.refresh(&level, &engine, &poses);
    } else {
        *rooms = RoomLinks::default();
    }
    if !rooms.links.is_empty() {
        for (entity, id, body, visibility, lod, plain, tag, projected, graph) in &bodies {
            if *body == rp::RigidBody::Fixed
                || !visibility.get()
                || lod.is_some_and(LodGroup::is_culled)
            {
                continue;
            }
            let Some(
                visual @ (Visual::Cuboid { .. }
                | Visual::Plane { .. }
                | Visual::Sphere { .. }
                | Visual::Capsule { .. }),
            ) = engine.actor(&id.0).and_then(|actor| actor.visual())
            else {
                continue;
            };
            let Ok(pose) = poses.get(entity) else {
                continue;
            };
            let Some((door, side)) =
                through(&rooms.links, pose, crate::world::half_extents3(visual))
            else {
                continue;
            };
            let Ok(mut mesh) = drawings.get_mut(entity) else {
                continue;
            };
            let look = match (plain, tag, projected, graph) {
                (Some(h), Some(tag), _, _) => Look::Plain(h.0.clone(), tag.clone()),
                (_, _, Some(h), _) => Look::Projected(h.0.clone()),
                (_, _, _, Some(h)) => Look::Graph(h.0.clone()),
                _ => continue,
            };
            let key = (*pose, door, side);
            let mut old = cuts.get_mut(&entity);
            let original = match old {
                Some(ref cut) if mesh.0 == cut.near => cut.original.clone(),
                _ => mesh.0.clone(),
            };
            if let Some(cut) = old.as_deref_mut()
                && cut.key == key
                && cut.original == original
                && cut.look == look
                && mesh.0 == cut.near
            {
                cut.seen = true;
                continue;
            }
            let Some([near, far]) = meshes
                .get(&original)
                .and_then(|asset| split::split(asset, pose, door.openings[side as usize]))
            else {
                continue;
            };
            let far_pose = mapped(*pose, door.map(side));
            // A child would inherit non-uniform scale across the turn. Draw a separate root.
            let far_transform = (far_pose, GlobalTransform::from(far_pose));
            if let Some(cut) = old {
                if let Some(bounds) = far.get_aabb() {
                    commands.entity(cut.draw).insert(bounds);
                }
                commands.entity(cut.draw).insert(far_transform);
                if cut.look != look {
                    look.attach(&mut commands, cut.draw);
                    cut.look = look;
                }
                *meshes.get_mut(&cut.near).unwrap() = near;
                *meshes.get_mut(&cut.far).unwrap() = far;
                mesh.0 = cut.near.clone();
                cut.original = original;
                cut.key = key;
                cut.seen = true;
            } else {
                let near = meshes.add(near);
                let far = meshes.add(far);
                let draw = commands
                    .spawn((
                        Mesh3d(far.clone()),
                        far_transform,
                        Visibility::Visible,
                        InheritedVisibility::VISIBLE,
                    ))
                    .id();
                look.attach(&mut commands, draw);
                mesh.0 = near.clone();
                cuts.insert(
                    entity,
                    Cut {
                        original,
                        near,
                        far,
                        draw,
                        look,
                        key,
                        seen: true,
                    },
                );
            }
        }
    }
    cuts.retain(|&entity, cut| {
        if std::mem::take(&mut cut.seen) {
            return true;
        }
        if let Ok(mut mesh) = drawings.get_mut(entity)
            && mesh.0 == cut.near
        {
            mesh.0 = cut.original.clone();
        }
        commands.entity(cut.draw).try_despawn();
        false
    });
}

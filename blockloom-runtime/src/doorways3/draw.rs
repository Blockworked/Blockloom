//! Draw the two parts of a straddling primitive after interpolation and LOD selection.
mod split;
use super::*;
use crate::batching::InstancedMaterial;
use crate::culling::LodGroup;
use crate::engine::ActorId;
use crate::materials::{BoxMaterial, GraphMaterial3d};
use bevy::camera::primitives::MeshAabb;
use bevy::mesh::MeshTag;
use blockloom_core::scene::Visual;

impl RoomLinks {
    pub(crate) fn surface_door(&self) -> Option<Doorway3> {
        match self.links.as_slice() {
            [link] if link.continuous => Some(link.door),
            _ => None,
        }
    }

    pub(crate) fn split_surface(
        mesh: &Mesh,
        pose: &Transform,
        door: Doorway3,
        binding: Side,
    ) -> Option<(Option<Mesh>, Mesh)> {
        // Cloth retains jamb overhang in its binding chart. Both cameras give flush faces to A.
        let opening = door.openings[binding as usize];
        split::split_with_flush(mesh, pose, opening, Some(Side::A), binding == Side::A)
    }
}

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
    key: (Transform, Doorway3, Side, bool),
    seen: bool,
}

#[derive(Default)]
pub(crate) struct Drawings {
    cuts: EntityHashMap<Cut>,
}

fn through(links: &[Link], pose: &Transform, half: Vec3) -> Option<(Doorway3, Side, bool)> {
    let centre = pose.translation.to_array().into();
    let axes = pose.compute_affine().matrix3;
    let size =
        (axes.x_axis.abs() * half.x + axes.y_axis.abs() * half.y + axes.z_axis.abs() * half.z)
            .to_array()
            .into();
    for link in links {
        for (side, _) in link.sides() {
            let face = link.door.openings[side as usize];
            let front = face.depth(centre) + face.normal.abs().dot(size);
            let crosses =
                front > 0. || (link.continuous && side == Side::B && front >= -PLANE_EPSILON);
            if crosses && link.contains(side, pose.translation) && face.overlaps(centre, size) {
                return Some((link.door, side, link.continuous));
            }
        }
    }
    None
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn draw(
    mut commands: Commands,
    views: Res<camera::RoomViews>,
    engine: NonSend<Engine>,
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
    let cuts = &mut state.cuts;
    let rooms = &views.geometry;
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
            let Some((door, side, continuous)) =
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
            let key = (*pose, door, side, continuous);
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
            let Some((near, far)) = meshes.get(&original).and_then(|asset| {
                split::split(
                    asset,
                    pose,
                    door.openings[side as usize],
                    continuous.then_some(side),
                )
            }) else {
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
                match near {
                    Some(mesh) if cut.near == Handle::default() => cut.near = meshes.add(mesh),
                    Some(mesh) => *meshes.get_mut(&cut.near).unwrap() = mesh,
                    None => cut.near = Handle::default(),
                }
                *meshes.get_mut(&cut.far).unwrap() = far;
                mesh.0 = cut.near.clone();
                cut.original = original;
                cut.key = key;
                cut.seen = true;
            } else {
                let near = near.map(|mesh| meshes.add(mesh)).unwrap_or_default();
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

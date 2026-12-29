//! Cut the sampled lattice in its binding chart. Only the two drawings change charts.
use super::*;
use crate::doorways3::{RoomLinks, as_pose};
use blockloom_core::physics::doorway::{PLANE_EPSILON, Side};
use blockloom_core::physics::doorway3::Doorway3;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Chart {
    door: Doorway3,
    side: Side,
}

impl Chart {
    pub(super) fn read(surface: &Surface, views: Option<&RoomViews>) -> Option<Self> {
        let side = surface.frame.as_ref()?.side?;
        let door = views?.geometry.surface_door()?;
        Some(Self { door, side })
    }

    pub(super) fn origin(self) -> Vec3 {
        self.door.openings[self.side as usize]
            .centre
            .to_array()
            .into()
    }

    fn project(
        self,
        source: &Mesh,
        points: &[Vec3],
    ) -> (Transform, Option<(Mesh, Mesh, Transform)>) {
        let here = Transform::from_translation(self.origin());
        // If all points are in the same convex region, draw the intact grid there.
        let face = self.door.openings[self.side as usize];
        let [n, u, v] =
            [face.normal, face.right, face.up].map(|axis| Vec3::from_array(axis.to_array()));
        let mut resident = false;
        let mut beyond = false;
        for &p in points {
            let depth = n.dot(p);
            if depth > PLANE_EPSILON || (self.side == Side::B && depth >= -PLANE_EPSILON) {
                beyond = true;
                if u.dot(p).abs() > face.half.x + PLANE_EPSILON
                    || v.dot(p).abs() > face.half.y + PLANE_EPSILON
                {
                    resident = true;
                }
            } else {
                resident = true;
            }
            if resident && beyond {
                break;
            }
        }
        if !beyond {
            return (here, None);
        }
        let other = self.door.openings[self.side.other() as usize];
        let exit = Transform::from_translation(other.centre.to_array().into())
            .with_rotation(as_pose(self.door.map(self.side)).rotation);
        if !resident {
            return (exit, None);
        }
        match RoomLinks::split_surface(source, &here, self.door, self.side) {
            Some((Some(near), far)) => (here, Some((near, far, exit))),
            Some((None, _)) => (exit, None),
            None => (here, None),
        }
    }
}

impl Sheet {
    pub(super) fn stage(
        &mut self,
        mesh: &mut Mesh,
        grid: [u32; 2],
        scratch: &mut Scratch,
        chart: Option<Chart>,
    ) -> (Transform, Option<(Mesh, Transform)>) {
        self.chart = chart;
        // The cut has a variable vertex count. Keep the intact lattice off the GPU until it rejoins.
        let source = self.lattice.as_deref_mut().unwrap_or(mesh);
        grid::deform(source, &self.triangles, grid, scratch);
        let (pose, pieces) = chart.map_or((Transform::IDENTITY, None), |c| {
            c.project(source, &scratch.points)
        });
        if let Some((near, far, exit)) = pieces {
            let old = std::mem::replace(mesh, near);
            if self.lattice.is_none() {
                self.lattice = Some(Box::new(old));
            }
            return (pose, Some((far, exit)));
        }
        if let Some(source) = self.lattice.take() {
            *mesh = *source;
        }
        (pose, None)
    }
}

// The secondary view has its own root pose and dies with the primary view.
#[derive(Component)]
#[relationship(relationship_target = Other)]
pub(crate) struct FragmentOf(Entity);

#[derive(Component)]
#[relationship_target(relationship = FragmentOf, linked_spawn)]
pub(crate) struct Other(Entity);

impl Other {
    pub(super) fn entity(&self) -> Entity {
        self.0
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn publish(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    fragments: &Query<&Mesh3d, With<FragmentOf>>,
    primary: Entity,
    old: Option<&Other>,
    material: &MeshMaterial3d<StandardMaterial>,
    part: Option<(Mesh, Transform)>,
) {
    let Some((mesh, pose)) = part else {
        if let Some(other) = old {
            commands.entity(other.0).try_despawn();
        }
        return;
    };
    let placement = (mesh.get_aabb().unwrap(), pose, GlobalTransform::from(pose));
    if let Some(other) = old {
        if let Ok(handle) = fragments.get(other.0)
            && let Some(mut target) = meshes.get_mut(&handle.0)
        {
            *target = mesh;
            commands.entity(other.0).insert(placement);
            return;
        }
        commands.entity(other.0).try_despawn();
    }
    commands.spawn((
        Name::new("Cloth through doorway"),
        FragmentOf(primary),
        Mesh3d(meshes.add(mesh)),
        material.clone(),
        placement,
        Visibility::Visible,
        InheritedVisibility::VISIBLE,
    ));
}

//! A second contact frame on the same Rapier cluster. Neither mesh owns mass.
use super::*;
use crate::doorways3::{Doorways3, as_pose};
use bevy_rapier3d::rapier::{
    dynamics::{SoftBody, SoftMeshBinding, SoftMeshFrame},
    geometry::{Collider, ColliderHandle},
    math::Pose,
    parry::shape::TriMeshFlags,
};
use blockloom_core::{
    physics::{doorway::PLANE_EPSILON, doorway3::Doorway3},
    tilemap::PortalMotion,
};

#[derive(Clone, Copy)]
pub(super) struct Binding {
    pub image: Entity,
    pub side: Side,
    pub rest: Doorway3,
    pub motion: Option<PortalMotion>,
    revision: u64,
}

#[derive(Clone, Copy)]
pub(super) struct Route {
    pub binding: Binding,
    pub image: ColliderHandle,
}

#[derive(Component)]
pub(crate) struct Chart {
    pub side: Side,
    pub root: Entity,
}

impl Binding {
    // The mouths can slide and turn together while the transport stays constant.
    pub fn changes_frame(self) -> bool {
        let Some(m) = self.motion else { return false };
        let drift = self.rest.sample(Some(m), 0.).drift(self.side);
        let tolerance = 8. * f32::EPSILON;
        let other = self.side.other();
        drift.linear.length()
            > tolerance * m.linear(self.side).length().max(m.linear(other).length())
            || drift.angular.length()
                > tolerance * m.angular(self.side).length().max(m.angular(other).length())
    }
    pub fn new(
        commands: &mut Commands,
        doors: &Doorways3,
        root: Entity,
        surface: &Surface,
        side: Side,
        door: Doorway3,
    ) -> Self {
        let spec = &surface.spec;
        let count = spec.grid[0] * spec.grid[1];
        let vertices = (0..count)
            .map(|i| surface.start.transform_point(spec.rest(i).into()))
            .collect();
        let mesh =
            rp::Collider::trimesh_with_flags(vertices, spec.triangles(), TriMeshFlags::DEFORMABLE)
                .expect("validated fabric grid");
        let image = commands
            .spawn((
                SheetOf(root),
                Chart {
                    side: side.other(),
                    root,
                },
                Transform::default(),
                mesh,
                rp::DeformableCollider::new(root, SoftMeshBinding::direct((0..count).collect())),
            ))
            .id();
        commands.entity(root).insert(Chart { side, root });
        let (rest, motion) = doors
            .motion()
            .map_or((door, None), |(rest, motion)| (rest, Some(motion)));
        Self {
            image,
            side,
            rest,
            motion,
            revision: doors.revision(),
        }
    }

    pub fn resolve(
        self,
        doors: &Doorways3,
        shapes: &rp::RapierContextColliders,
        sb: &SoftBody,
    ) -> Option<Route> {
        let image = *shapes.entity2collider().get(&self.image)?;
        let mesh = sb.mesh_of(image)?;
        (doors.revision() == self.revision
            && doors.has_continuous_pair()
            && mesh.indices() == sb.boundary()
            && !mesh.is_skinned()
            && !mesh.is_closed()
            && !mesh.self_contacts_enabled()
            && mesh.vertex_count() == sb.num_particles())
        .then_some(Route {
            binding: self,
            image,
        })
    }
}

impl Route {
    pub fn frame(self, clock: f64) -> SoftMeshFrame {
        let portal = self.binding;
        let sample = portal.rest.sample(portal.motion, clock);
        let drift = sample.drift(portal.side);
        SoftMeshFrame {
            pose: as_pose(sample.door.map(portal.side)),
            motion: bevy_rapier3d::rapier::dynamics::MappedMotion {
                origin: drift.origin.to_array().into(),
                linear: drift.linear.to_array().into(),
                angular: drift.angular.to_array().into(),
            },
        }
    }

    // Choose by the rigid owner, even if the contact is on its protruding tip.
    pub fn owns(
        self,
        doors: &Doorways3,
        co: &Collider,
        bodies: &rp::RapierRigidBodySet,
    ) -> Option<bool> {
        let center = co
            .parent()
            .map_or(co.translation(), |h| bodies.bodies[h].translation());
        let (door, side) = doors.continuous(center)?;
        let opening = door.openings[side as usize];
        let p = center.to_array().into();
        if opening.depth(p) > PLANE_EPSILON && opening.overlaps(p, Default::default()) {
            return None;
        }
        Some(side != self.binding.side)
    }

    pub fn lift(self, clock: f64, pose: Pose) -> Pose {
        self.frame(clock).pose.inverse() * pose
    }
}

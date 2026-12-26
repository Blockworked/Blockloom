use super::*;
use bevy_rapier3d::rapier::parry::query::{
    self, NonlinearRigidMotion,
    sat::{
        cuboid_cuboid_find_local_separating_edge_twoway as edge_gap,
        cuboid_cuboid_find_local_separating_normal_oneway as face_gap,
    },
};

// All positions and velocities in a sweep use the first room's frame.
pub(super) struct Sweep<'a> {
    shape: &'a Collider,
    motion: NonlinearRigidMotion,
}

impl<'a> Sweep<'a> {
    pub(super) fn new(
        shape: &'a Collider,
        pose: Pose,
        body: &RigidBody,
        frame: Option<Frame3>,
        dt: f32,
    ) -> Self {
        let local = shape.position_wrt_parent().copied().unwrap_or_default();
        let centre = local.inverse_transform_point(body.local_center_of_mass());
        let vector = |v| frame.map_or(v, |map| rotate(map, v));
        // Match Rapier's full-step cap, including its opt-out for fast wheels.
        let mut spin = body.angvel();
        if !body.is_fast_rotation_allowed() && dt > 0. {
            spin = spin.clamp_length_max(std::f32::consts::FRAC_PI_4 / dt);
        }
        Self {
            shape,
            motion: NonlinearRigidMotion::new(pose, centre, vector(body.linvel()), vector(spin)),
        }
    }

    fn speed_bound(&self) -> f32 {
        let spin = self.motion.angvel.length();
        if spin == 0. {
            return 0.;
        }
        // Only the orbit of a sphere's centre changes its occupied space.
        let shape = self.shape.shape();
        let omega = self.motion.start.rotation.inverse() * self.motion.angvel;
        if shape.as_ball().is_some() {
            return omega.cross(self.motion.local_center).length();
        }
        let bounds = shape.compute_local_aabb();
        let extent = (bounds.center() - self.motion.local_center).abs() + bounds.half_extents();
        // Ignore the length parallel to the spin axis on a long narrow shape.
        let w = omega.abs();
        let v = Vec3::new(
            w.y * extent.z + w.z * extent.y,
            w.z * extent.x + w.x * extent.z,
            w.x * extent.y + w.y * extent.x,
        );
        v.length().min(spin * extent.length())
    }

    pub(super) fn pose(&self, time: f32) -> Pose {
        if time == 0. {
            self.motion.start
        } else {
            self.motion.position_at_time(time)
        }
    }

    // A spinning tip can hit and separate again between two clear end poses.
    pub(super) fn impact(&self, other: &Self, skin: f32, dt: f32) -> Option<f32> {
        let spin = self.speed_bound() + other.speed_bound();
        if spin * dt <= SLOP * 0.1 {
            return Some(0.);
        }
        let speed = spin + (self.motion.linvel - other.motion.linvel).length();
        let (a, b) = (self.shape.shape(), other.shape.shape());
        let boxes = a.as_cuboid().zip(b.as_cuboid());
        let mut t = 0.;
        for _ in 0..64 {
            let (pa, pb) = (self.pose(t), other.pose(t));
            let distance = if let Some((a, b)) = boxes {
                // A closest corner pair can overestimate the gap along parallel edges.
                // Advance by a separating plane instead, as in the box manifold.
                let ab = pa.inverse() * pb;
                face_gap(a, b, &ab)
                    .0
                    .max(face_gap(b, a, &ab.inverse()).0)
                    .max(edge_gap(a, b, &ab).0)
            } else if let Ok(distance) = query::distance(&pa, a, &pb, b) {
                distance.distance
            } else {
                break;
            };
            let gap = distance - skin;
            if gap <= SLOP * 0.1 || (t == 0. && gap <= SLOP) {
                return Some(t);
            }
            // No point can close this gap in less time, regardless of spin direction.
            t += gap / speed;
            if t > dt {
                return None;
            }
        }
        match query::cast_shapes_nonlinear(&self.motion, a, &other.motion, b, t, dt, true) {
            Ok(hit) => hit.map(|hit| hit.time_of_impact),
            // A dispatcher may still support ordinary manifolds for this pair.
            Err(_) => Some(0.),
        }
    }

    pub(super) fn at(&self, pose: Pose) -> ImpactBody {
        let offset = self.shape.position_wrt_parent();
        ImpactBody {
            pose: offset.map_or(pose, |local| pose * local.inverse()),
            centre: pose * self.motion.local_center,
            linear: self.motion.linvel,
            angular: self.motion.angvel,
        }
    }
}

pub(super) struct ImpactBody {
    pub(super) pose: Pose,
    centre: Vec3,
    linear: Vec3,
    angular: Vec3,
}

impl ImpactBody {
    pub(super) fn velocity(&self, point: Vec3) -> Vec3 {
        self.linear + self.angular.cross(point - self.centre)
    }
}

//! Keep a mapped plugin joint's two material sockets within the opening.
use super::*;
use crate::doorways3::sweep::orbit_extrema;
use bevy::math::{DQuat, DVec3};
use bevy_rapier3d::rapier::math::Pose;
use blockloom_core::physics::{doorway::PLANE_EPSILON, doorway3::Opening3};
use blockloom_core::tilemap::PortalMotion;

// Pin the holder's side once. A motor change must never look up a new route.
pub(super) fn route(
    doors: &crate::doorways3::Doorways3,
    poses: &Query<(&Transform, &rp::Collider), With<rp::RigidBody>>,
    a: (&Endpoint, &MeshSocket),
    b: (&Endpoint, &MeshSocket),
) -> Result<Option<Side>, &'static str> {
    let (Ok((pa, ca)), Ok((pb, cb))) = (poses.get(a.0.entity), poses.get(b.0.entity)) else {
        return Err("Portal joint lacks a rigid body: add a collider to both members");
    };
    let (door, side) = match (
        doors.continuous(pa.translation),
        doors.continuous(pb.translation),
    ) {
        (None, None) => return Ok(None),
        (Some((_, x)), Some((_, y))) if x == y => return Ok(None),
        (Some(from), Some(_)) => from,
        _ => return Err("Portal joint has an unplaced endpoint: put both members in rooms"),
    };
    let x = pa.transform_point(a.1.anchor.into()).to_array().into();
    let y = pb.transform_point(b.1.anchor.into()).to_array().into();
    let lip = door.openings[side as usize];
    let far = door.openings[side.other() as usize];
    // A stationary member has no motion sweep. Require its entire local box on its own side.
    for (opening, pose, shape) in [(lip, pa, ca), (far, pb, cb)] {
        let bounds = shape.raw.compute_local_aabb();
        let axis = pose.rotation.inverse() * Vec3::from_array(opening.normal.to_array());
        let depth = opening.depth(pose.translation.to_array().into())
            + axis.dot(bounds.center())
            + axis.abs().dot(bounds.half_extents());
        if !depth.is_finite() || depth > PLANE_EPSILON {
            return Err("Plugin member spans the portal: keep its collider on its own side");
        }
    }
    if lip.depth(x).abs() <= PLANE_EPSILON
        && far.depth(y).abs() <= PLANE_EPSILON
        && lip.overlaps(x, default())
        && far.overlaps(y, default())
        && door.map(side).point(x).distance(y) <= PLANE_EPSILON
    {
        Ok(Some(side))
    } else {
        Err("Invalid portal joint: restart with both sockets together inside the opening")
    }
}

// Rapier translates the COM while the material socket rotates about it.
struct SocketPath {
    start: DVec3,
    travel: DVec3,
    spin: DVec3,
    spoke: DVec3,
}

impl SocketPath {
    fn new(from: Pose, to: Pose, com: Vec3, socket: Vec3) -> Self {
        let a = from.rotation.as_dquat().normalize();
        let b = to.rotation.as_dquat().normalize();
        let spin = b * a.conjugate();
        let com = com.as_dvec3();
        let start = from.translation.as_dvec3() + a * com;
        Self {
            start,
            travel: to.translation.as_dvec3() + b * com - start,
            spin: if spin.w < 0. { -spin } else { spin }.to_scaled_axis(),
            spoke: a * (socket.as_dvec3() - com),
        }
    }

    fn inside(&self, lip: Opening3) -> bool {
        let angle = self.spin.length();
        let axis = self.spin.try_normalize().unwrap_or(DVec3::X);
        let r = self.spoke;
        let start = self.start - DVec3::from_array(lip.centre.to_array().map(f64::from));
        for (n, half) in [(lip.right, lip.half.x), (lip.up, lip.half.y)] {
            let n = DVec3::from_array(n.to_array().map(f64::from));
            let c = n.dot(r - axis * r.dot(axis));
            let d = n.dot(axis.cross(r));
            let v = n.dot(self.travel);
            let inside = |t: f64| {
                let (sin, cos) = (angle * t).sin_cos();
                let value = n.dot(start + r) + v * t + c * (cos - 1.) + d * sin;
                value.abs() <= f64::from(half) + f64::from(PLANE_EPSILON)
            };
            if !orbit_extrema(angle, c, d, v).into_iter().all(inside) {
                return false;
            }
        }
        true
    }

    fn inside_moving(
        &self,
        rest: Opening3,
        motion: PortalMotion,
        owner: Side,
        start_time: f64,
        dt: f64,
    ) -> bool {
        if !(start_time.is_finite()
            && dt.is_finite()
            && start_time + dt > start_time
            && motion.period.is_finite()
            && motion.period > 0.)
        {
            return false;
        }
        let linear = DVec3::from_array(motion.linear(owner).to_array().map(f64::from));
        let angular = DVec3::from_array(motion.angular(owner).to_array().map(f64::from));
        if linear == DVec3::ZERO && angular == DVec3::ZERO {
            return self.inside(rest);
        }
        let start = self.start - DVec3::from_array(rest.centre.to_array().map(f64::from));
        let right = DVec3::from_array(rest.right.to_array().map(f64::from));
        let up = DVec3::from_array(rest.up.to_array().map(f64::from));
        let margin = |t: f64| {
            let distance = motion.segment(start_time + t * dt).displacement;
            let point =
                start + t * self.travel + DQuat::from_scaled_axis(t * self.spin) * self.spoke;
            let local = DQuat::from_scaled_axis(-distance * angular) * (point - distance * linear);
            let x = f64::from(rest.half.x) - right.dot(local).abs();
            let y = f64::from(rest.half.y) - up.dot(local).abs();
            x.min(y) + f64::from(PLANE_EPSILON)
        };

        // Bound the second derivative in the moving frame, including the mixed rotation term.
        // The shuttle has continuous velocity, even where its acceleration changes sign.
        let segment = motion.segment(start_time);
        let acceleration = if dt <= segment.duration {
            segment.acceleration.abs()
        } else {
            8. / f64::from(motion.period)
        };
        let accel = acceleration * dt * dt;
        let turn = angular.length() * dt;
        let slide = self.travel.length() + linear.length() * dt;
        let r = self.spoke.length();
        let extent = (start - segment.displacement * linear).length() + slide + r;
        let speed = slide + self.spin.length() * r;
        let curvature = self.spin.length_squared() * r
            + accel * linear.length()
            + 2. * turn * speed
            + (turn * turn + angular.length() * accel) * extent;
        // Each arc lies within max|p''| h² / 8 of its chord. Reject an unresolved interval.
        let mut error = curvature * right.length().max(up.length()) / 8.;
        let mut gap = margin(0.).min(margin(1.));
        for level in 0..=8 {
            let count = 1 << level;
            for i in (1..count).step_by(2) {
                gap = gap.min(margin(f64::from(i) / f64::from(count)));
            }
            if gap < 0. || !gap.is_finite() || !error.is_finite() {
                return false;
            }
            if gap >= error {
                return true;
            }
            error *= 0.25;
        }
        false
    }
}

pub(crate) fn check_routes(
    world: &World,
    start: &rp::RapierRigidBodySet,
    end: &rp::RapierRigidBodySet,
    dt: f32,
) -> Result<(), &'static str> {
    const STALE: &str = "Portal joint lost its member: restart and detach before replacing it";
    const OUTSIDE: &str = "Portal joint reaches the rim: shorten the travel or widen the opening";
    let Some(joints) = world.get_resource::<PluginJoints>() else {
        return Ok(());
    };
    let doors = world.resource::<crate::doorways3::Doorways3>();
    for item in joints.items.values() {
        let Some(holder) = item.holder_side else {
            continue;
        };
        let link = world.get::<rp::ImpulseJoint>(item.entity).ok_or(STALE)?;
        if link.data.as_ref().raw.second_to_first.is_none() {
            return Err(STALE);
        }
        for (member, anchor, owner) in [
            (&item.a, item.plan.frames.position_a, holder),
            (&item.b, item.plan.frames.position_b, holder.other()),
        ] {
            let id = world
                .get::<rp::RapierRigidBodyHandle>(member.entity)
                .ok_or(STALE)?
                .0;
            let body = start.bodies.get(id).ok_or(STALE)?;
            let next = end.bodies.get(id).ok_or(STALE)?;
            let (door, side) = doors.continuous(body.translation()).ok_or(OUTSIDE)?;
            let com = if body.is_dynamic() {
                body.local_center_of_mass()
            } else {
                Vec3::ZERO
            };
            let path = SocketPath::new(*body.position(), *next.position(), com, anchor.into());
            let inside = match doors.motion() {
                Some((rest, motion)) => path.inside_moving(
                    rest.openings[owner as usize],
                    motion,
                    owner,
                    doors.elapsed,
                    f64::from(dt),
                ),
                None => path.inside(door.openings[owner as usize]),
            };
            if side != owner || !inside {
                return Err(OUTSIDE);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
fn opening() -> Opening3 {
    Opening3 {
        centre: [7., -3., 2.].into(),
        right: [0., 0., -1.].into(),
        up: [0., 1., 0.].into(),
        normal: [1., 0., 0.].into(),
        half: [1., 1.].into(),
    }
}

#[test]
fn a_socket_orbit_cannot_leave_and_reenter_the_lip_between_samples() {
    let lip = opening();
    let com = Vec3::new(-0.5, 0.4, 0.7);
    let pose = |t: f32| {
        let rotation = Quat::from_rotation_x(1.6 * t - 0.8);
        let centre = Vec3::new(7., -3., 1.9 + 0.2 * t);
        Pose::from_parts(centre - rotation * com, rotation)
    };
    for radius in [0.99, 1.1] {
        let socket = com + Vec3::Y * radius;
        for t in [0., 1.] {
            assert!(SocketPath::new(pose(t), pose(t), com, socket).inside(lip));
        }
        for n in [1, 2, 7, 20] {
            let admitted = (0..n).all(|i| {
                SocketPath::new(
                    pose(i as f32 / n as f32),
                    pose((i + 1) as f32 / n as f32),
                    com,
                    socket,
                )
                .inside(lip)
            });
            assert_eq!(admitted, radius < 1., "radius {radius}, {n} segments");
        }
    }
}

#[test]
fn a_reversing_mouth_cannot_sweep_past_a_stationary_socket() {
    let motion = PortalMotion {
        period: 0.5,
        to_velocity: [0., -16., 0.],
        ..default()
    };
    let lip = opening();
    let at = Pose::from_translation(Vec3::from_array(lip.centre.to_array()));
    for y in [-0.49, -0.51] {
        let path = SocketPath::new(at, at, Vec3::ZERO, Vec3::Y * y);
        // The two ends fit. The peak at 0.125 s lies off the midpoint.
        for t in [0.11, 0.15] {
            assert!(path.inside_moving(lip, motion, Side::B, t, 1e-6));
        }
        assert!(path.inside_moving(lip, motion, Side::A, 0.11, 0.04));
        for n in [1, 2, 7, 32] {
            let dt = 0.04 / f64::from(n);
            let admitted = (0..n)
                .all(|i| path.inside_moving(lip, motion, Side::B, 0.11 + f64::from(i) * dt, dt));
            assert_eq!(admitted, y < -0.5, "socket {y}, {n} segments");
        }
    }
}

#[test]
fn a_full_turn_of_the_mouth_can_clip_a_socket_between_identical_endpoints() {
    let motion = PortalMotion {
        period: 32.,
        angular_velocity: [180., 0., 0.],
        ..default()
    };
    let lip = opening();
    let at = Pose::from_translation(Vec3::from_array(lip.centre.to_array()));
    for d in [0.68, 0.85] {
        let path = SocketPath::new(at, at, Vec3::ZERO, Vec3::new(0., d, d));
        for n in [1, 3, 16, 37] {
            let dt = 2. / f64::from(n);
            let admitted =
                (0..n).all(|i| path.inside_moving(lip, motion, Side::A, f64::from(i) * dt, dt));
            assert_eq!(admitted, d < 0.7, "socket {d}, {n} segments");
        }
    }
}

#[test]
fn an_offset_socket_can_follow_a_turning_translating_corner() {
    let motion = PortalMotion {
        velocity: [0., 0.3, -0.2],
        angular_velocity: [90., 0., 0.],
        ..default()
    };
    let lip = opening();
    let com = Vec3::new(-0.35, 0.72, 0.6);
    let socket = com + Vec3::new(0., 0.97, 0.97);
    let pose = |time: f32| {
        let turn = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2 * time);
        let centre = Vec3::from_array(lip.centre.to_array()) + time * Vec3::from(motion.velocity);
        Pose::from_parts(centre - turn * com, turn)
    };
    let path = SocketPath::new(pose(0.25), pose(1.), com, socket);
    assert!(path.inside_moving(lip, motion, Side::A, 0.25, 0.75));
    assert!(!path.inside_moving(lip, motion, Side::A, 0., 0.75));
}

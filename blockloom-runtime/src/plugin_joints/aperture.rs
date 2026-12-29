//! Keep a mapped plugin joint's two material sockets within the opening.
use super::*;
use crate::doorways3::sweep::orbit_extrema;
use bevy::math::DVec3;
use bevy_rapier3d::rapier::math::Pose;
use blockloom_core::physics::{doorway::PLANE_EPSILON, doorway3::Opening3};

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

// Project the socket orbit around the translating COM onto each aperture axis.
fn contains(lip: Opening3, from: Pose, to: Pose, com: Vec3, socket: Vec3) -> bool {
    let a = from.rotation.as_dquat().normalize();
    let b = to.rotation.as_dquat().normalize();
    let spin = b * a.conjugate();
    let spin = if spin.w < 0. { -spin } else { spin }.to_scaled_axis();
    let angle = spin.length();
    let axis = spin.try_normalize().unwrap_or(DVec3::X);
    let com = com.as_dvec3();
    let centre = DVec3::from_array(lip.centre.to_array().map(f64::from));
    let start = from.translation.as_dvec3() + a * com - centre;
    let travel = to.translation.as_dvec3() + b * com - centre - start;
    let r = a * (socket.as_dvec3() - com);
    for (n, half) in [(lip.right, lip.half.x), (lip.up, lip.half.y)] {
        let n = DVec3::from_array(n.to_array().map(f64::from));
        let c = n.dot(r - axis * r.dot(axis));
        let d = n.dot(axis.cross(r));
        let v = n.dot(travel);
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

pub(crate) fn check_routes(
    world: &World,
    start: &rp::RapierRigidBodySet,
    end: &rp::RapierRigidBodySet,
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
            if side != owner
                || !contains(
                    door.openings[side as usize],
                    *body.position(),
                    *next.position(),
                    com,
                    anchor.into(),
                )
            {
                return Err(OUTSIDE);
            }
        }
    }
    Ok(())
}

#[test]
fn a_socket_orbit_cannot_leave_and_reenter_the_lip_between_samples() {
    let lip = Opening3 {
        centre: [7., -3., 2.].into(),
        right: [0., 0., -1.].into(),
        up: [0., 1., 0.].into(),
        normal: [1., 0., 0.].into(),
        half: [1., 1.].into(),
    };
    let com = Vec3::new(-0.5, 0.4, 0.7);
    let pose = |t: f32| {
        let rotation = Quat::from_rotation_x(1.6 * t - 0.8);
        let centre = Vec3::new(7., -3., 1.9 + 0.2 * t);
        Pose::from_parts(centre - rotation * com, rotation)
    };
    for radius in [0.99, 1.1] {
        let socket = com + Vec3::Y * radius;
        for t in [0., 1.] {
            assert!(contains(lip, pose(t), pose(t), com, socket));
        }
        for n in [1, 2, 7, 20] {
            let admitted = (0..n).all(|i| {
                contains(
                    lip,
                    pose(i as f32 / n as f32),
                    pose((i + 1) as f32 / n as f32),
                    com,
                    socket,
                )
            });
            assert_eq!(admitted, radius < 1., "radius {radius}, {n} segments");
        }
    }
}

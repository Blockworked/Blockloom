//! Three-dimensional Rapier bindings and model colliders.
use super::{Actor, Visual, tilemap};
use blockloom_core::{physics::ForceMode, scene::Mode};
use rapier3d::{self as rapier, glamx::EulerRot, prelude::*};

#[path = "simulation.rs"]
mod simulation;
pub(super) use simulation::Simulation;
#[path = "terrain.rs"]
mod terrain;

const MODE: Mode = Mode::ThreeD;

fn vector(v: [f32; 3]) -> Vector {
    v.into()
}
fn xyz(v: Vector) -> [f32; 3] {
    v.to_array()
}

fn orientation(r: [f32; 4]) -> Rotation {
    Rotation::from_array(r).normalize()
}

fn quaternion(r: Rotation) -> [f32; 4] {
    r.to_array()
}

fn turn_to(up: Vector) -> Rotation {
    Rotation::from_rotation_arc(Vector::Y, up)
}

fn sync_rotation(body: &mut RigidBody, r: Rotation) {
    if body.rotation().dot(r).abs() < 0.9999999 {
        body.set_rotation(r, true);
    }
}

fn write_back(
    body: &RigidBody,
    p: &mut blockloom_core::scene::Placement,
    state: &mut super::Motion,
) {
    p.position = body.translation().to_array();
    let (x, y, z) = body.rotation().to_euler(EulerRot::XYZ);
    p.rotation = [x, y, z].map(f32::to_degrees);
    state.angular_velocity = body.angvel().to_array();
}

fn spin(body: &mut RigidBody, mode: ForceMode, torque: [f32; 3], dt: f32) {
    let inertia = &body.mass_properties().local_mprops;
    let impulse = mode.torque_impulse_3d(
        torque,
        inertia.principal_inertia().to_array(),
        inertia.principal_inertia_local_frame.to_array(),
        body.rotation().to_array(),
        dt,
    );
    body.apply_torque_impulse(impulse.into(), true);
}

fn hinge(anchor: Vector) -> GenericJoint {
    RevoluteJointBuilder::new(Vector::Z)
        .local_anchor2(anchor)
        .into()
}

fn load([x, y, z, ax, ay, az]: [f32; 6]) -> (f32, f32) {
    (
        Vector::new(x, y, z).length(),
        Vector::new(ax, ay, az).length(),
    )
}

fn cuboid(half: [f32; 3]) -> SharedShape {
    SharedShape::cuboid(half[0], half[1], half[2])
}

impl PhysicsHooks for super::native::Hooks {
    fn modify_solver_contacts(&self, ctx: &mut ContactModificationContext) {
        let surface = |handle: ColliderHandle| self.surfaces.get(&ctx.colliders[handle].user_data);
        let (Some(a), Some(b)) = (surface(ctx.collider1), surface(ctx.collider2)) else {
            return;
        };
        let Some(manifold) = ctx.rigid() else {
            return;
        };
        let Some(contact) = manifold.solver_contacts.first() else {
            return;
        };
        let point = (contact.anchor1 + contact.anchor2) * 0.5;
        let normal = *manifold.normal;
        let speed = |body: Option<RigidBodyHandle>| {
            body.map_or(Vector::ZERO, |h| ctx.bodies[h].velocity_at_point(point))
        };
        let relative = speed(ctx.rigid_body2) - speed(ctx.rigid_body1);
        let slip = (relative - normal * relative.dot(normal)).length();
        let (stuck, sliding, _) = blockloom_core::physics::PhysicsMaterial::contact(a, b);
        // Switch from grip to slide at the desktop contact speed in m/s.
        if let Some(manifold) = ctx.rigid_mut() {
            *manifold.friction = if slip < 0.02 { stuck } else { sliding };
        }
    }
}

fn axis(value: blockloom_core::physics::joints::JointAxis) -> JointAxis {
    use blockloom_core::physics::joints::JointAxis as A;
    match value {
        A::LinX => JointAxis::LinX,
        A::LinY => JointAxis::LinY,
        A::LinZ => JointAxis::LinZ,
        A::AngX => JointAxis::AngX,
        A::AngY => JointAxis::AngY,
        A::AngZ => JointAxis::AngZ,
    }
}

pub(super) fn rotation(degrees: [f32; 3]) -> Rotation {
    let [x, y, z] = degrees.map(f32::to_radians);
    Rotation::from_euler(EulerRot::XYZ, x, y, z)
}

fn collider(actor: &Actor, scale: [f32; 3]) -> Option<ColliderBuilder> {
    if let Some(spec) = actor.components.terrain() {
        return terrain::collider(spec, scale);
    }
    let [x, y, z] = scale.map(f32::abs);
    // Bound degenerate and extreme dimensions before passing them to the solver.
    let length = |v: f32| v.clamp(0.0001, 1e5);
    Some(match actor.visual()? {
        Visual::Tilemap { tilemap } => return tilemap::collider(tilemap, scale),
        Visual::Sphere { radius, .. } => ColliderBuilder::ball(length(radius * x.max(y).max(z))),
        Visual::Cuboid { size, .. } => ColliderBuilder::cuboid(
            length(size[0] * x / 2.),
            length(size[1] * y / 2.),
            length(size[2] * z / 2.),
        ),
        Visual::Capsule { radius, height, .. } => {
            ColliderBuilder::capsule_y(length(height * y / 2.), length(radius * x.max(z)))
        }
        Visual::Model { scale: size, .. } => ColliderBuilder::cuboid(
            length(size[0].abs() * x / 2.),
            length(size[1].abs() * y / 2.),
            length(size[2].abs() * z / 2.),
        ),
        Visual::Plane { size, .. } => ColliderBuilder::cuboid(
            length(size[0] * x / 2.),
            length(0.1 * y),
            length(size[1] * z / 2.),
        ),
        _ => return None,
    })
}

use crate::backend::plugins::voxel_collider as voxel;

fn primitive(shape: &blockloom_core::physics::PlannedShape) -> Option<ColliderBuilder> {
    use blockloom_core::physics::{Axis, PlannedShape, geometry::Solid3};
    let PlannedShape::Three(solid) = *shape else {
        return None;
    };
    Some(match solid {
        Solid3::Cuboid { half } => ColliderBuilder::new(cuboid(half)),
        Solid3::Ball { radius } => ColliderBuilder::ball(radius),
        Solid3::Capsule {
            axis,
            half_segment,
            radius,
        } => match axis {
            Axis::X => ColliderBuilder::capsule_x(half_segment, radius),
            Axis::Y => ColliderBuilder::capsule_y(half_segment, radius),
            Axis::Z => ColliderBuilder::capsule_z(half_segment, radius),
        },
    })
}

fn locked(c: blockloom_core::physics::Constraints) -> LockedAxes {
    use LockedAxes as L;
    let mut flags = L::empty();
    for ((linear, angular), (p, r)) in c.freeze_position.into_iter().zip(c.freeze_rotation).zip([
        (L::TRANSLATION_LOCKED_X, L::ROTATION_LOCKED_X),
        (L::TRANSLATION_LOCKED_Y, L::ROTATION_LOCKED_Y),
        (L::TRANSLATION_LOCKED_Z, L::ROTATION_LOCKED_Z),
    ]) {
        flags.set(p, linear);
        flags.set(r, angular);
    }
    flags
}

fn clamp_spin(body: &mut RigidBody, spec: &blockloom_core::physics::RigidbodySpec) {
    let mut w = body.angvel().clamp_length_max(spec.max_angular_velocity);
    for (i, freeze) in spec.constraints.freeze_rotation.iter().enumerate() {
        if *freeze {
            w[i] = 0.;
        }
    }
    body.set_angvel(w, true);
}

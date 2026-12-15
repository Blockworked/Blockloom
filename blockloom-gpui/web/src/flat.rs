//! Rapier's pixel-space bodies. Z is a drawing depth and never enters the solver.
use super::{Actor, Visual};
use blockloom_core::{physics::ForceMode, scene::Mode};
use rapier2d::{self as rapier, prelude::*};
use rapier3d::glamx::{EulerRot, Quat};

#[path = "simulation.rs"]
mod simulation;
pub(super) use simulation::Simulation;

const MODE: Mode = Mode::TwoD;

fn vector([x, y, _]: [f32; 3]) -> Vector {
    Vector::new(x, y)
}

fn xyz(v: Vector) -> [f32; 3] {
    [v.x, v.y, 0.]
}

fn rotation(r: [f32; 3]) -> Rotation {
    Rotation::new(r[2].to_radians())
}

fn orientation(r: [f32; 4]) -> Rotation {
    Rotation::new(Quat::from_array(r).normalize().to_euler(EulerRot::XYZ).2)
}

fn quaternion(r: Rotation) -> [f32; 4] {
    Quat::from_rotation_z(r.angle()).to_array()
}

fn turn_to(up: Vector) -> Rotation {
    Rotation::new((-up.x).atan2(up.y))
}

fn sync_rotation(body: &mut RigidBody, r: Rotation) {
    if *body.rotation() != r {
        body.set_rotation(r, true);
    }
}

fn write_back(
    body: &RigidBody,
    p: &mut blockloom_core::scene::Placement,
    state: &mut super::Motion,
) {
    p.position[..2].copy_from_slice(&body.translation().to_array());
    p.rotation[2] = body.rotation().angle().to_degrees();
    state.angular_velocity = [0., 0., body.angvel()];
}

fn spin(body: &mut RigidBody, mode: ForceMode, torque: [f32; 3], dt: f32) {
    let inertia = body.mass_properties().local_mprops.principal_inertia();
    body.apply_torque_impulse(mode.torque_impulse_2d(torque[2], inertia, dt), true);
}

fn axis(value: blockloom_core::physics::joints::JointAxis) -> JointAxis {
    use blockloom_core::physics::joints::JointAxis as A;
    match value {
        A::LinX => JointAxis::LinX,
        A::LinY => JointAxis::LinY,
        _ => JointAxis::AngX,
    }
}

fn hinge(anchor: Vector) -> GenericJoint {
    RevoluteJointBuilder::new().local_anchor2(anchor).into()
}

fn load(v: rapier3d::glamx::Vec3) -> (f32, f32) {
    (v.x.hypot(v.y), v.z.abs())
}

fn cuboid(half: [f32; 3]) -> SharedShape {
    SharedShape::cuboid(half[0], half[1])
}

fn collider(actor: &Actor, [x, y, _]: [f32; 3]) -> Option<ColliderBuilder> {
    let length = |v: f32| v.abs().clamp(0.0001, 1e6);
    Some(match actor.visual()? {
        Visual::Circle { radius, .. } => {
            ColliderBuilder::ball(length(radius * x.abs().max(y.abs())))
        }
        Visual::Rect { size, .. } | Visual::Image { size, .. } => {
            ColliderBuilder::cuboid(length(size[0] * x / 2.), length(size[1] * y / 2.))
        }
        Visual::Tilemap { tilemap } => {
            let parts: Vec<_> = tilemap
                .solid_rects()
                .into_iter()
                .map(|rect| {
                    let offset = Pose::translation(rect.center[0] * x, rect.center[1] * y);
                    (
                        offset,
                        SharedShape::cuboid(length(rect.half[0] * x), length(rect.half[1] * y)),
                    )
                })
                .collect();
            if parts.is_empty() {
                return None;
            }
            ColliderBuilder::compound(parts)
        }
        _ => return None,
    })
}

// Match the desktop one-way platform hook, including the rising-through case.
impl PhysicsHooks for super::native::Hooks {
    fn modify_solver_contacts(&self, context: &mut ContactModificationContext) {
        let (sign, other) = if context.colliders[context.collider1]
            .active_hooks()
            .contains(ActiveHooks::MODIFY_SOLVER_CONTACTS)
        {
            (1., context.rigid_body2)
        } else {
            (-1., context.rigid_body1)
        };
        let rising = other.is_some_and(|h| context.bodies[h].linvel().y > 0.);
        if let Some(manifold) = context.rigid_mut()
            && (manifold.normal.y * sign < 0.5 || rising)
        {
            manifold.solver_contacts.clear();
        }
    }
}

fn voxel(_: &Actor, _: [f32; 3], _: &serde_json::Value) -> Option<ColliderBuilder> {
    None
}

fn primitive(shape: &blockloom_core::physics::PlannedShape) -> Option<ColliderBuilder> {
    use blockloom_core::physics::{PlannedShape, geometry::Solid2};
    let PlannedShape::Two(solid) = shape else {
        return None;
    };
    Some(match solid {
        Solid2::Cuboid { half } => ColliderBuilder::cuboid(half[0], half[1]),
        Solid2::Ball { radius } => ColliderBuilder::ball(*radius),
        Solid2::Capsule {
            vertical,
            half_segment,
            radius,
        } => {
            if *vertical {
                ColliderBuilder::capsule_y(*half_segment, *radius)
            } else {
                ColliderBuilder::capsule_x(*half_segment, *radius)
            }
        }
        Solid2::Segment { a, b } => ColliderBuilder::segment((*a).into(), (*b).into()),
        Solid2::Polyline { points, closed } => {
            let mut vertices: Vec<_> = points.iter().copied().map(Vector::from).collect();
            if *closed {
                vertices.push(*vertices.first()?);
            }
            ColliderBuilder::polyline(vertices, None)
        }
        Solid2::Convex { points } => ColliderBuilder::convex_hull(
            &points.iter().copied().map(Vector::from).collect::<Vec<_>>(),
        )?,
    })
}

fn locked(c: blockloom_core::physics::Constraints) -> LockedAxes {
    use LockedAxes as L;
    let mut flags = L::empty();
    flags.set(L::TRANSLATION_LOCKED_X, c.freeze_position[0]);
    flags.set(L::TRANSLATION_LOCKED_Y, c.freeze_position[1]);
    flags.set(L::ROTATION_LOCKED, c.freeze_rotation[2]);
    flags
}

fn clamp_spin(body: &mut RigidBody, spec: &blockloom_core::physics::RigidbodySpec) {
    let max = spec.max_angular_velocity;
    let w = if spec.constraints.freeze_rotation[2] {
        0.
    } else {
        body.angvel().clamp(-max, max)
    };
    body.set_angvel(w, true);
}

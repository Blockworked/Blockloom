//! Maximum departure from the linear centre and shortest-arc collider sweep.
use super::*;

pub(super) const RESOLUTION: f32 = 0.0000125;

pub(super) fn deviation(
    obstacle: &Collider,
    before: &Bodies,
    after: &Bodies,
    from: Pose,
    to: Pose,
    route: Option<portal::Route>,
    time: f64,
    dt: f32,
) -> f32 {
    let mut offset = 0_f32;
    let mut turn = 0_f32;
    let mut travel = from.translation.distance(to.translation);
    if let Some(h) = obstacle.parent() {
        let a = &before.bodies[h];
        let b = &after.bodies[h];
        let local = obstacle
            .position_wrt_parent()
            .map_or(Vec3::ZERO, |pose| pose.translation);
        offset = local.length().max(local.distance(a.local_center_of_mass()));
        travel = travel
            .max(a.translation().distance(b.translation()))
            .max(a.center_of_mass().distance(b.center_of_mass()));
        turn = short_spin(from.rotation, to.rotation).length();
        let bound = dt * a.angvel().length().max(b.angvel().length());
        if bound > std::f32::consts::PI && obstacle.shape().as_ball().is_none_or(|_| offset != 0.) {
            // The two endpoint rotations alone cannot identify this winding.
            return f32::INFINITY;
        }
    }
    let Some((link, m)) = route.and_then(|r| Some((r.binding, r.binding.motion?))) else {
        return offset * turn * turn / 8.;
    };
    let side = link.side;
    let far = side.other();
    let a = m.angular(side).length();
    let b = m.angular(far).length();
    let w = (a + b) * dt;
    let leg = m.segment(time);
    let dd = if f64::from(dt) <= leg.duration + 1e-10 {
        leg.acceleration.abs() as f32
    } else {
        8. / m.period
    };
    let linear = dt * dt * dd * (m.linear(side).length() + m.linear(far).length());
    if w == 0. {
        return (linear + offset * turn * turn) / 8.;
    }
    let lip = link.rest.sample(Some(m), time).door.openings[far as usize];
    let centre = Vec3::from_array(lip.centre.to_array());
    let shape = obstacle.shape();
    let radius = if shape.as_ball().is_some() {
        0.
    } else if let Some(cap) = shape.as_capsule() {
        cap.segment.a.length().max(cap.segment.b.length())
    } else {
        let bounds = shape.compute_local_aabb();
        bounds.center().length() + bounds.half_extents().length()
    };
    let body_radius = radius + offset;
    let speed = travel + turn * body_radius + dt * m.linear(far).length();
    let range = from.translation.distance(centre) + radius + speed;
    let alpha = dt * dt * (dd * (a + b) + a * b);
    // For every material support point, bound both curves relative to their common chord.
    let real = linear + turn * turn * body_radius + 2. * w * speed + (w * w + alpha) * range;
    let interpolated = (w + turn).powi(2) * radius;
    (real + interpolated) / 8.
}

#[test]
fn offset_primitive_cannot_clear_on_its_endpoint_chord_alone() {
    use bevy_rapier3d::rapier::prelude::{ColliderBuilder, RigidBodyBuilder};
    use sweep::Outcome;
    let mut before = Bodies::default();
    let mut colliders = Shapes::default();
    let parent = before.bodies.insert(
        RigidBodyBuilder::kinematic_position_based()
            .translation(Vec3::Z * 0.1808)
            .rotation(Vec3::Y * -0.17),
    );
    let h = colliders.colliders.insert_with_parent(
        ColliderBuilder::ball(0.02).translation(Vec3::NEG_Z * 0.16),
        parent,
        &mut before.bodies,
    );
    let mut after = before.clone();
    after.bodies[parent].set_rotation(Quat::from_rotation_y(0.17), true);
    let co = &colliders.colliders[h];
    let a = obstacle_pose(co, &before);
    let b = obstacle_pose(co, &after);
    let face = [Vec3::new(-1., -1., 0.), Vec3::new(1., -1., 0.), Vec3::Y];
    let cast = |a, b, pad| sweep::padded(&face, &face, &[[0, 1, 2]], 0.001, co.shape(), a, b, pad);
    assert_eq!(cast(a, b, 0.), Outcome::Clear);
    let mid = Pose::from_translation(Vec3::Z * 0.0208);
    assert_eq!(cast(mid, mid, 0.), Outcome::Touching);
    let pad = deviation(co, &before, &after, a, b, None, 0., 1. / 120.);
    assert!(pad >= a.translation.z - mid.translation.z);
    assert!(matches!(
        cast(a, b, pad),
        Outcome::Refine(_) | Outcome::Hit(_)
    ));
}

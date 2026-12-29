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
    let Some(link) = route.map(|r| r.binding).filter(|b| b.motion.is_some()) else {
        return offset * turn * turn / 8.;
    };
    let shape = obstacle.shape();
    let radius = if shape.as_ball().is_some() {
        0.
    } else if let Some(cap) = shape.as_capsule() {
        cap.segment.a.length().max(cap.segment.b.length())
    } else {
        let bounds = shape.compute_local_aabb();
        bounds.center().length() + bounds.half_extents().length()
    };
    let curve = Projection::new(link, link.side.other(), time, dt);
    let body_radius = radius + offset;
    let speed = travel + turn * body_radius + curve.travel;
    let range = from.translation.distance(curve.centre) + radius + speed;
    // Compare both curves against their common chord for every rigid support point.
    let real = curve.bend(speed, range) + turn * turn * body_radius;
    let interpolated = if curve.w == 0. {
        0.
    } else {
        (curve.w + turn).powi(2) * radius
    };
    (real + interpolated) / 8.
}

struct Projection {
    centre: Vec3,
    travel: f32,
    linear: f32,
    w: f32,
    alpha: f32,
}

impl Projection {
    fn new(link: portal::Binding, from: Side, time: f64, dt: f32) -> Self {
        let m = link.motion.unwrap();
        let a = m.angular(from).length();
        let b = m.angular(from.other()).length();
        let leg = m.segment(time);
        let scale = dt
            * dt
            * if f64::from(dt) <= leg.duration + 1e-10 {
                leg.acceleration.abs() as f32
            } else {
                8. / m.period
            };
        let lip = link.rest.sample(Some(m), time).door.openings[from as usize];
        Self {
            centre: lip.centre.to_array().into(),
            travel: dt * m.linear(from).length(),
            linear: scale * (m.linear(from).length() + m.linear(from.other()).length()),
            w: (a + b) * dt,
            alpha: scale * (a + b) + dt * dt * a * b,
        }
    }

    fn bend(&self, speed: f32, range: f32) -> f32 {
        self.linear + 2. * self.w * speed + (self.w * self.w + self.alpha) * range
    }
}

// Only points seen outside their stepping room need a curved sweep.
// Bound each excursion there before enclosing a whole material face.
pub(super) fn particles(
    route: portal::Route,
    chords: &Chords,
    mapped: bool,
    time: f64,
    dt: f32,
    start: &[Vec3],
    end: &[Vec3],
) -> f32 {
    let link = route.binding;
    if link.motion.is_none() || dt == 0. {
        return 0.;
    }
    let from = if mapped { link.side } else { link.side.other() };
    let curve = Projection::new(link, from, time, dt);
    let poses = (!mapped).then(|| {
        (
            route.frame(time).pose,
            route.frame(time + f64::from(dt)).pose,
        )
    });
    start
        .iter()
        .zip(end)
        .enumerate()
        .filter(|(i, _)| chords.far(*i) != mapped)
        .map(|(_, (&p, &q))| {
            let (p, q) = poses.map_or((p, q), |(a, b)| (a * p, b * q));
            let speed = p.distance(q) + curve.travel;
            curve.bend(speed, p.distance(curve.centre) + speed) / 8.
        })
        .fold(0., f32::max)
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

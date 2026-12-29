//! Maximum departure from the linear centre and shortest-arc collider sweep.
use super::*;
use blockloom_core::{physics::doorway3::Doorway3, tilemap::PortalMotion};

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
    let shape = obstacle.shape();
    let radius = if shape.as_ball().is_some() {
        0.
    } else if let Some(cap) = shape.as_capsule() {
        cap.segment.a.length().max(cap.segment.b.length())
    } else {
        let bounds = shape.compute_local_aabb();
        bounds.center().length() + bounds.half_extents().length()
    };
    let curve = Projection::new(link.rest, m, link.side.other(), time, dt);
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
    fn new(rest: Doorway3, m: PortalMotion, from: Side, time: f64, dt: f32) -> Self {
        let to = from.other();
        let (a, b) = (m.angular(from).length(), m.angular(to).length());
        // R(s) = B(s) R0 A(-s). Its angular generator is B(s) (b - R0 a).
        let base = rest.sample(Some(m), 0.).drift(from);
        let rounding = 8. * f32::EPSILON;
        let turn = (base.angular.length() + rounding * (a + b)).min(a + b);
        let start = m.linear(from).length();
        let both = start + m.linear(to).length();
        let leg = m.segment(time);
        let scale = dt
            * dt
            * if f64::from(dt) <= leg.duration + 1e-10 {
                leg.acceleration.abs() as f32
            } else {
                8. / m.period
            };
        let lip = rest.sample(Some(m), time).door.openings[from as usize];
        let excursion = leg.displacement.abs() as f32 + dt;
        let shift = base.linear.length() + rounding * both + turn * excursion * start;
        Self {
            centre: lip.centre.to_array().into(),
            travel: dt * start,
            linear: scale * shift.min(both),
            w: turn * dt,
            alpha: scale * turn + dt * dt * a.min(turn) * b,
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
    let Some(m) = link.motion.filter(|_| dt != 0.) else {
        return 0.;
    };
    let from = if mapped { link.side } else { link.side.other() };
    let curve = Projection::new(link.rest, m, from, time, dt);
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

#[test]
fn relative_curvature_bounds_the_chord_even_when_both_mouths_turn() {
    use bevy::math::{DMat3, DQuat, DVec3};
    use blockloom_core::tilemap::{ContinuousPortal, RoomBounds, RoomDoorway3};
    let room = |x: f32| RoomBounds {
        min: [x - 4., -3., -2.],
        max: [x + 4., 3., 2.],
    };
    let link = RoomDoorway3 {
        continuous: Some(ContinuousPortal {
            rotation: [7., -12., 61.],
            to_rotation: [-31., 14., 3.],
            ..default()
        }),
        ..default()
    };
    let door = Doorway3::new(room(-4.), room(12.), &link).unwrap();
    let r = bevy::math::Mat3::from_cols_array(&door.map(Side::A).rotation.to_cols_array());
    let v = [1.3, -1.2, 0.4];
    let spin = [64., -17., 22.];
    let mut m = PortalMotion {
        velocity: v,
        angular_velocity: spin,
        to_velocity: (r * Vec3::from_array(v)).to_array(),
        to_angular_velocity: (r * Vec3::from_array(spin)).to_array(),
        period: 2.,
    };
    let dt = 1_f32 / 120.;
    for shared in [true, false] {
        if !shared {
            m.to_velocity = [-0.4, 1.2, 1.];
            m.to_angular_velocity = [15., 28., 82.];
        }
        for side in [Side::A, Side::B] {
            let rest =
                DMat3::from_cols_array(&door.map(side).rotation.to_cols_array().map(f64::from));
            let turn = DQuat::from_mat3(&rest).normalize();
            let v = |s| Vec3::from_array(m.linear(s).into()).as_dvec3();
            let w = |s| Vec3::from_array(m.angular(s).into()).as_dvec3();
            let other = side.other();
            let at = |s: Side, t: f64| {
                Vec3::from_array(door.openings[s as usize].centre.into()).as_dvec3() + v(s) * t
            };
            // Cross both acceleration changes and both reversals in the two-second shuttle.
            for time in [0., 0.248, 0.496, 0.75, 0.99, 1.249, 1.5, 1.748, 1.88] {
                let h = f64::from(dt);
                let start = at(side, m.segment(time).displacement) + DVec3::new(-0.2, 1.3, -0.7);
                let delta = DVec3::new(2.5, -4., 7.) * h;
                let image = |f: f64| {
                    let t = m.segment(time + h * f).displacement;
                    let r = DQuat::from_scaled_axis(w(other) * t)
                        * turn
                        * DQuat::from_scaled_axis(-w(side) * t);
                    at(other, t) + r * (start + f * delta - at(side, t))
                };
                let (a, b) = (image(0.), image(1.));
                let curve = Projection::new(door, m, side, time, dt);
                let speed = delta.length() as f32 + curve.travel;
                let bound = curve.bend(speed, start.as_vec3().distance(curve.centre) + speed) / 8.;
                if shared {
                    assert!(bound < 1e-8);
                }
                for i in 1..32 {
                    let f = i as f64 / 32.;
                    let error = image(f).distance(a.lerp(b, f));
                    assert!(
                        error <= f64::from(bound) + 1e-12,
                        "{side:?}, t={time}, f={f}: {error} > {bound}"
                    );
                }
            }
        }
    }
}

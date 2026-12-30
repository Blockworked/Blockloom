//! Parry's nonlinear cast has no target distance. Offset one surface for the sweep.
use super::*;
use bevy_rapier3d::rapier::parry::shape::{Ball, Capsule, RoundCuboid, Shape};

pub(super) fn cast(
    left: &NonlinearRigidMotion,
    ca: &dyn Shape,
    right: &NonlinearRigidMotion,
    cb: &dyn Shape,
    skin: f32,
) -> Result<Option<query::ShapeCastHit>, &'static str> {
    let cast = |a: &dyn Shape, b: &dyn Shape| {
        query::cast_shapes_nonlinear(left, a, right, b, 0., 1., true)
            .map_err(|_| "Unsupported portal sweep: use convex primitives")
    };
    if skin == 0. {
        return cast(ca, cb);
    }
    // Keep Parry's exact sphere or capsule features before rounding a box.
    // Only the event search sees this shape. The original colliders own the row.
    let grow_ball = |b: &Ball| Ball::new(b.radius + skin);
    let grow_cap = |c: &Capsule| Capsule {
        radius: c.radius + skin,
        ..*c
    };
    let grow_box = |inner_shape| RoundCuboid {
        inner_shape,
        border_radius: skin,
    };
    if let Some(a) = ca.as_ball() {
        cast(&grow_ball(a), cb)
    } else if let Some(b) = cb.as_ball() {
        cast(ca, &grow_ball(b))
    } else if let Some(a) = ca.as_capsule() {
        cast(&grow_cap(a), cb)
    } else if let Some(b) = cb.as_capsule() {
        cast(ca, &grow_cap(b))
    } else if let Some(a) = ca.as_cuboid() {
        cast(&grow_box(*a), cb)
    } else if let Some(b) = cb.as_cuboid() {
        cast(ca, &grow_box(*b))
    } else {
        Err("Unsupported rotating contact offset: use a ball, box or capsule on one side")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_rapier3d::rapier::geometry::ColliderBuilder;

    #[derive(Debug, Clone, Copy)]
    enum Tip {
        Sphere,
        Box,
        Capsule,
    }

    impl Tip {
        fn collider(self) -> ColliderBuilder {
            match self {
                Self::Sphere => ColliderBuilder::ball(0.1),
                Self::Box => ColliderBuilder::cuboid(0.1, 0.02, 0.04),
                Self::Capsule => ColliderBuilder::capsule_z(0.1, 0.1),
            }
        }

        // Work in the spinning tip's coordinates. Its centre is one metre from the axis.
        fn entry(self, orbit: f32, skin: f32) -> f64 {
            let radius = f64::from(orbit);
            let gap = |t: f64| {
                let (s, c) = ((0.5 - t) * std::f64::consts::FRAC_PI_2).sin_cos();
                let (x, y) = (radius * c - 1., radius * s);
                let distance = match self {
                    Self::Sphere | Self::Capsule => x.hypot(y) - 0.1,
                    Self::Box => (x.abs() - 0.1).max(0.).hypot((y.abs() - 0.02).max(0.)),
                };
                distance - 0.1 - f64::from(skin)
            };
            assert!(gap(0.) > 0. && gap(0.5) < 0.);
            let (mut lo, mut hi) = (0., 0.5);
            for _ in 0..60 {
                let mid = (lo + hi) * 0.5;
                if gap(mid) > 0. {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            hi
        }
    }

    // A pass midway through a quarter turn. The visible surfaces never meet.
    #[test]
    fn rotating_skin_has_its_own_time_of_impact() {
        for tip in [Tip::Sphere, Tip::Capsule, Tip::Box] {
            for yaw in [0., 0.87] {
                for reverse in [false, true] {
                    for (radius, skin, contact) in
                        [(1.21, 0.02, true), (1.21, 0., false), (1.221, 0.02, false)]
                    {
                        let tilt = Quat::from_rotation_y(yaw);
                        let a = tip.collider().contact_skin(skin * 0.4).build();
                        let b = ColliderBuilder::ball(0.1).contact_skin(skin * 0.6).build();
                        let angle = std::f32::consts::FRAC_PI_2;
                        let orbit = NonlinearRigidMotion::new(
                            Pose::from_parts(tilt * Vec3::X, tilt),
                            Vec3::NEG_X,
                            Vec3::ZERO,
                            tilt * Vec3::Z * angle,
                        );
                        let at = tilt * (Vec3::new(1., 1., 0.).normalize() * radius);
                        let pole = NonlinearRigidMotion::new(
                            Pose::from_translation(at),
                            Vec3::ZERO,
                            Vec3::ZERO,
                            Vec3::ZERO,
                        );
                        let (ma, ca, mb, cb) = if reverse {
                            (&pole, &b, &orbit, &a)
                        } else {
                            (&orbit, &a, &pole, &b)
                        };
                        let mut events = Events::default();
                        casts::cut(ma, ca, mb, cb, 1. / 60., &mut events, |f, _| f).unwrap();
                        assert_eq!(
                            events.limit.is_some(),
                            contact,
                            "{tip:?}, r={radius}, skin={skin}, yaw={yaw}, reverse={reverse}"
                        );
                        if let Some(time) = events.limit {
                            let expected = tip.entry(radius, skin);
                            let error = (f64::from(time) - expected).abs();
                            assert!(
                                error < 0.00006,
                                "{tip:?}, yaw={yaw}, reverse={reverse}, got {time}, expected {expected}"
                            );
                        }
                    }
                }
            }
        }
    }
}

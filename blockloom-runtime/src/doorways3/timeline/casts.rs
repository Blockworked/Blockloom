//! Cut at the earliest candidate, then solve at the accepted pose.
use super::*;
use bevy_rapier3d::rapier::geometry::Collider;

// Both the unconstrained path and the result of this trial can cause a new contact.
struct Paths {
    legs: [NonlinearRigidMotion; 2],
    centre: Vec3,
    half: Vec3,
}
impl Paths {
    fn new(
        legs: [NonlinearRigidMotion; 2],
        collider: &Collider,
        moving: Option<(&moving::SweptFrame, usize)>,
    ) -> Self {
        let first = legs[0];
        debug_assert_eq!(first.start, legs[1].start);
        debug_assert_eq!(first.local_center, legs[1].local_center);
        let (centre, half, arm) = if let Some((frame, k)) = moving {
            let radii = legs.each_ref().map(|path| frame.reach(k, path, collider));
            (
                first.start * first.local_center,
                Vec3::splat(radii[0].max(radii[1])),
                first.local_center.length(),
            )
        } else {
            let shape = collider.shape();
            let bounds = shape.compute_aabb(&first.start);
            let local = shape.compute_local_aabb();
            let arm =
                (local.center() - first.local_center).length() + local.half_extents().length();
            // No point moves farther from its starting offset than its arc or diameter.
            let travel = legs
                .each_ref()
                .map(|p| p.linvel.abs() + Vec3::splat(arm * p.angvel.length().min(2.)));
            (
                bounds.center(),
                bounds.half_extents()
                    + travel[0].max(travel[1])
                    + Vec3::splat(collider.contact_skin()),
                arm,
            )
        };
        let roundoff = 16. * f32::EPSILON * (centre.abs().max_element() + arm + half.max_element());
        let half = if centre.is_finite()
            && half.is_finite()
            && roundoff.is_finite()
            && legs
                .iter()
                .all(|p| p.angvel.is_finite() && p.linvel.is_finite())
        {
            half + Vec3::splat(CONTACT_TOLERANCE + roundoff)
        } else {
            Vec3::splat(f32::INFINITY)
        };
        Self { legs, centre, half }
    }

    fn separated(&self, other: &Self) -> bool {
        (self.centre - other.centre)
            .abs()
            .cmpgt(self.half + other.half)
            .any()
    }
}

struct Participant<'a> {
    side: usize,
    body: RigidBodyHandle,
    handle: bevy_rapier3d::rapier::geometry::ColliderHandle,
    collider: &'a Collider,
    local: Paths,
    lifted: Paths,
}

// Bound both the original trajectory and motion acquired in the tentative solve.
// A TOI only cuts time. The next pass must find a clipped manifold to apply a row.
pub(super) fn contacts(
    doors: &Doorways3,
    start: &Checkpoint,
    simulation: &RapierContextSimulation,
    end: &RapierRigidBodySet,
    copies: &[moving::Mirror],
    dt: f32,
    events: &mut Events,
) -> Result<(), &'static str> {
    let link = doors.pair().unwrap();
    let bodies = &start.bodies.bodies;
    let colliders = &start.colliders;
    let frame = moving::SweptFrame::new(link, doors.elapsed, dt);
    // A local row can already have arrested the free path. Always certify the solved path.
    let resolved = |a, b| {
        simulation
            .narrow_phase
            .contact_pair(a, b)
            .is_some_and(|pair| {
                pair.has_any_active_contact() && pair.total_impulse_magnitude() > 0.
            })
    };
    let images: HashMap<_, _> = copies.iter().map(|image| (image.body, image)).collect();
    let mut all = Vec::new();
    for (k, sources) in doors.sources[0].iter().enumerate() {
        for src in sources {
            let Some(&handle) = colliders.entity2collider().get(&src.entity) else {
                continue;
            };
            let c = &colliders.colliders[handle];
            let Some(h) = c.parent() else { continue };
            if !src.dynamic || !c.is_enabled() || c.is_sensor() {
                continue;
            }
            let body = &bodies[h];
            let local = c.position_wrt_parent().copied().unwrap_or_default();
            let origin = *body.position() * local;
            let centre = local.inverse_transform_point(body.local_center_of_mass());
            let motion = |start: Pose, finish: Pose| {
                NonlinearRigidMotion::new(
                    start,
                    centre,
                    finish * centre - start * centre,
                    short_spin(start.rotation, finish.rotation),
                )
            };
            let endpoints = [
                body.predict_position_using_velocity(dt) * local,
                *end.bodies[h].position() * local,
            ];
            // Same-room casts use the exact coordinates of Rapier's local manifold.
            let paths = endpoints.map(|to| motion(origin, to));
            let across = paths.map(|path| lift(link, k, path));
            for (other_handle, other) in colliders.colliders.iter() {
                if !other.is_enabled()
                    || other.is_sensor()
                    || other.parent().is_some_and(|p| bodies[p].is_dynamic())
                    || !c.collision_groups().test(other.collision_groups())
                    || !c.solver_groups().test(other.solver_groups())
                {
                    continue;
                }
                let first = usize::from(resolved(handle, other_handle));
                if let Some(image) = other.parent().and_then(|h| images.get(&h)) {
                    if image.side as usize == k {
                        continue;
                    }
                    let source = &colliders.colliders[image.source];
                    let raw = prescribed(source, &start.bodies, end);
                    let remote = (lift(link, 1 - k, raw), source);
                    for &path in &across[first..] {
                        let local = (path, c);
                        let (left, right) = if k == 0 {
                            (local, remote)
                        } else {
                            (remote, local)
                        };
                        through(link, frame.as_ref(), left, right, dt, events)?;
                    }
                } else {
                    let fixed = prescribed(other, &start.bodies, end);
                    for path in &paths[first..] {
                        cut(path, c, &fixed, other, dt, events, |t, _| t)?;
                    }
                }
            }
            all.push(Participant {
                side: k,
                body: h,
                handle,
                collider: c,
                local: Paths::new(paths, c, None),
                lifted: Paths::new(across, c, frame.as_ref().map(|f| (f, k))),
            });
        }
    }
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            let same = a.side == b.side;
            let (ma, mb) = if same {
                (&a.local, &b.local)
            } else {
                (&a.lifted, &b.lifted)
            };
            let (ca, cb) = (a.collider, b.collider);
            if ma.separated(mb)
                || a.body == b.body
                || !ca.collision_groups().test(cb.collision_groups())
                || !ca.solver_groups().test(cb.solver_groups())
            {
                continue;
            }
            let first = usize::from(same && resolved(a.handle, b.handle));
            for (left, right) in ma.legs.iter().zip(&mb.legs).skip(first) {
                if same {
                    cut(left, ca, right, cb, dt, events, |t, _| t)?;
                } else {
                    debug_assert_eq!((a.side, b.side), (0, 1));
                    through(link, frame.as_ref(), (*left, ca), (*right, cb), dt, events)?;
                }
            }
        }
    }
    Ok(())
}

// Lift the original owner path into A at the start of the interval.
fn lift(link: Link, k: usize, mut path: NonlinearRigidMotion) -> NonlinearRigidMotion {
    if k == 0 {
        return path;
    }
    let map = as_pose(link.door.map(Side::B));
    let start = path.start;
    // Use the same lip-relative subtraction as the contact manifold.
    path.start = Pose::from_parts(
        link.contact_point(Side::B, start.translation),
        (map.rotation * start.rotation).normalize(),
    );
    path.linvel = map.rotation * path.linvel;
    path.angvel = map.rotation * path.angvel;
    path
}

// A position target turns about the root. A prescribed velocity turns about the COM.
fn prescribed(
    shape: &Collider,
    before: &RapierRigidBodySet,
    end: &RapierRigidBodySet,
) -> NonlinearRigidMotion {
    let Some(h) = shape.parent() else {
        return NonlinearRigidMotion::new(*shape.position(), Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
    };
    let offset = shape.position_wrt_parent().copied().unwrap_or_default();
    let body = &before.bodies[h];
    let a = *body.position() * offset;
    let b = *end.bodies[h].position() * offset;
    let spin = short_spin(a.rotation, b.rotation);
    let pivot = if spin != Vec3::ZERO && body.is_kinematic() {
        let centre = if body.body_type() == RigidBodyType::KinematicVelocityBased {
            body.local_center_of_mass()
        } else {
            Vec3::ZERO
        };
        offset.inverse_transform_point(centre)
    } else {
        Vec3::ZERO
    };
    NonlinearRigidMotion::new(a, pivot, b * pivot - a * pivot, spin)
}

fn through(
    link: Link,
    frame: Option<&moving::SweptFrame>,
    a: (NonlinearRigidMotion, &Collider),
    b: (NonlinearRigidMotion, &Collider),
    dt: f32,
    events: &mut Events,
) -> Result<(), &'static str> {
    let (mut left, ca) = a;
    let (mut right, cb) = b;
    if let Some(frame) = frame {
        let distance = (left.start * left.local_center).distance(right.start * right.local_center);
        if distance > frame.reach(0, &left, ca) + frame.reach(1, &right, cb) + CONTACT_TOLERANCE {
            return Ok(());
        }
        frame.freeze(0, &mut left, ca, events);
        frame.freeze(1, &mut right, cb, events);
    }
    cut(&left, ca, &right, cb, dt, events, |t, range| {
        frame.map_or(t, |f| f.refine((&a.0, ca), (&b.0, cb), t, range))
    })?;
    if let Some(f) = sweep::prism_entry(link.door.openings[0], &left, ca, &right, cb)? {
        events.shorten(f);
    }
    Ok(())
}

pub(super) fn cut(
    left: &NonlinearRigidMotion,
    ca: &Collider,
    right: &NonlinearRigidMotion,
    cb: &Collider,
    dt: f32,
    events: &mut Events,
    refine: impl Fn(f32, f32) -> f32,
) -> Result<(), &'static str> {
    let skin = ca.contact_skin() + cb.contact_skin();
    let travel = |m: &NonlinearRigidMotion,
                  shape: &dyn bevy_rapier3d::rapier::parry::shape::Shape| {
        let bounds = shape.compute_local_aabb();
        let radius = (bounds.center() - m.local_center).length() + bounds.half_extents().length();
        m.angvel.length() * radius
    };
    let range = (left.linvel - right.linvel).length()
        + travel(left, ca.shape())
        + travel(right, cb.shape());
    if range <= CONTACT_TOLERANCE {
        return Ok(());
    }
    let a = ca.shape().compute_aabb(&left.start);
    let b = cb.shape().compute_aabb(&right.start);
    if ((a.center() - b.center()).abs() - a.half_extents() - b.half_extents()).max_element()
        > range + skin
    {
        return Ok(());
    }
    let distance = query::distance(&left.start, ca.shape(), &right.start, cb.shape())
        .map_err(|_| "Unsupported portal contact: use convex primitives")?
        .distance;
    if distance <= skin + CONTACT_TOLERANCE || distance > range + skin {
        return Ok(());
    }
    let time = if left.angvel.length_squared() + right.angvel.length_squared() < 1e-12 {
        let options = query::ShapeCastOptions {
            max_time_of_impact: 1.,
            target_distance: skin,
            ..default()
        };
        query::cast_shapes(
            &left.start,
            left.linvel,
            ca.shape(),
            &right.start,
            right.linvel,
            cb.shape(),
            options,
        )
        .map_err(|_| "Unsupported portal sweep: use convex primitives")?
    } else {
        skin::cast(left, ca.shape(), right, cb.shape(), skin)?
    };
    if let Some(hit) = time {
        if !hit.time_of_impact.is_finite() || hit.time_of_impact < 0. {
            return Err("Unresolved portal contact: reduce speed or increase the fixed rate");
        }
        // A near-zero nonlinear TOI can precede the fastest possible closure of this gap.
        let earliest = (distance - skin - CONTACT_TOLERANCE) / range;
        let f = refine(hit.time_of_impact.max(earliest), range).max(earliest);
        if f < 1.
            && (dt * (1. - f) > TIME_TOLERANCE || range * (1. - f) > CONTACT_TOLERANCE)
            && events.limit.is_none_or(|old| f < old)
        {
            events.shorten(f);
            events.impact = Some(Impact {
                colliders: [ca.user_data, cb.user_data],
                range,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_rapier3d::rapier::prelude::ColliderBuilder;

    #[test]
    fn the_contact_envelope_covers_the_free_and_solved_orbits() {
        for shape in [
            ColliderBuilder::ball(0.2),
            ColliderBuilder::cuboid(0.4, 0.15, 0.1),
            ColliderBuilder::capsule_y(0.3, 0.07),
        ] {
            let body = shape.contact_skin(0.025).build();
            for x in [0., 20., -1580.] {
                for angle in [0., 0.05, 0.9, std::f32::consts::PI] {
                    let origin = Pose::from_parts(
                        Vec3::new(x, -3., 0.2),
                        Quat::from_euler(EulerRot::XYZ, 0.8, -0.2, 0.25),
                    );
                    let centre = Vec3::new(-0.5, 2., 1.);
                    let free = NonlinearRigidMotion::new(origin, centre, Vec3::X, Vec3::Z * angle);
                    let solved = NonlinearRigidMotion::new(
                        origin,
                        centre,
                        Vec3::Y * (-2.),
                        Vec3::X * (-angle),
                    );
                    let sweep = Paths::new([free, solved], &body, None);
                    for path in [free, solved] {
                        for tick in 0..=64 {
                            let pose = path.position_at_time(tick as f32 / 64.);
                            let bounds = body.shape().compute_aabb(&pose);
                            let reach = (bounds.center() - sweep.centre).abs()
                                + bounds.half_extents()
                                + Vec3::splat(body.contact_skin());
                            assert!(
                                reach.cmple(sweep.half).all(),
                                "{x} {angle} {tick}: {reach} vs {}",
                                sweep.half
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn moving_orbits_stay_in_bounds_through_both_reversals() {
        use blockloom_core::tilemap::RoomFace;
        let a = RoomBounds {
            min: [-5.; 3],
            max: [5.; 3],
        };
        let b = RoomBounds {
            min: [17., -3., 3.],
            max: [27., 7., 13.],
        };
        let rest = Doorway3::new(
            a,
            b,
            &RoomDoorway3 {
                face: RoomFace::Right,
                to_face: RoomFace::Back,
                size: [3.; 2],
                ..default()
            },
        )
        .unwrap();
        let motion = PortalMotion {
            period: 1.,
            velocity: [-0.5, 0.8, -1.],
            to_velocity: [2., -1., 0.6],
            angular_velocity: [-48., 90., 2.],
            to_angular_velocity: [40., -60., -120.],
        };
        let link = Link {
            rooms: [a, b],
            door: rest,
            rest,
            continuous: true,
            motion: Some(motion),
        };
        let c = ColliderBuilder::cuboid(0.24, 0.1, 0.35)
            .contact_skin(0.022)
            .build();
        let dt = 1. / 30.;
        for t in [0., 0.116, 0.24, 0.37, 0.5, 0.743, 0.99] {
            let pair = link.at(t);
            let frame = moving::SweptFrame::new(pair, t, dt).unwrap();
            let centre = Vec3::from_array(pair.door.openings[0].centre.to_array());
            for side in [Side::A, Side::B] {
                let k = side as usize;
                let lip = Vec3::from_array(pair.door.openings[k].centre.to_array());
                let physical = NonlinearRigidMotion::new(
                    Pose::from_parts(lip + Vec3::new(-0.07, 1., 1.5), Quat::from_rotation_y(0.72)),
                    Vec3::new(0.2, -0.5, 0.8),
                    Vec3::new(-0.3, 0.04, 0.),
                    Vec3::Z * 0.65,
                );
                let leg = lift(pair, k, physical);
                let sweep = Paths::new([leg; 2], &c, Some((&frame, k)));
                let basis = if k == 0 {
                    Quat::IDENTITY
                } else {
                    as_pose(pair.door.map(side)).rotation
                };
                for step in 0..=64 {
                    let u = step as f32 / 64.;
                    let sample = link.at(t + f64::from(u * dt));
                    let here = Vec3::from_array(sample.door.openings[k].centre.to_array());
                    let ds = motion.segment(t + f64::from(u * dt)).displacement
                        - motion.segment(t).displacement;
                    let axis = Vec3::from_array(motion.angular(side).to_array());
                    let rotation = basis * Quat::from_scaled_axis(-axis * ds as f32);
                    let actual = physical.position_at_time(u);
                    let held = Pose::from_parts(
                        centre + rotation * (actual.translation - here),
                        rotation * actual.rotation,
                    );
                    let bounds = c.shape().compute_aabb(&held);
                    let reach = (bounds.center() - sweep.centre).abs()
                        + bounds.half_extents()
                        + Vec3::splat(c.contact_skin());
                    assert!(
                        reach.cmple(sweep.half).all(),
                        "{t} {k} {step}: {reach} vs {}",
                        sweep.half
                    );
                }
            }
        }
    }

    #[test]
    fn only_separate_paths_can_skip_the_exact_cast() {
        let c = ColliderBuilder::ball(0.05).contact_skin(0.01).build();
        let motion = |x: f32, v: f32| {
            NonlinearRigidMotion::new(
                Pose::from_translation(Vec3::X * x),
                Vec3::ZERO,
                Vec3::X * v,
                Vec3::ZERO,
            )
        };
        let probe = Paths::new([motion(0., 0.), motion(0., 1.)], &c, None);
        let obstacle = |x| Paths::new([motion(x, 0.); 2], &c, None);
        assert!(!probe.separated(&obstacle(1.12)));
        assert!(probe.separated(&obstacle(1.13)));
    }
}

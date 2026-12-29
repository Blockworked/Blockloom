//! Cut at the earliest candidate, then solve at the accepted pose.
use super::*;
use bevy_rapier3d::rapier::geometry::Collider;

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
            all.push((k, h, handle, c, paths, across));
        }
    }
    for (i, &(a, ha, ia, ca, local_a, across_a)) in all.iter().enumerate() {
        for &(b, hb, ib, cb, local_b, across_b) in &all[i + 1..] {
            if ha == hb
                || !ca.collision_groups().test(cb.collision_groups())
                || !ca.solver_groups().test(cb.solver_groups())
            {
                continue;
            }
            let first = usize::from(a == b && resolved(ia, ib));
            let (ma, mb) = if a == b {
                (local_a, local_b)
            } else {
                (across_a, across_b)
            };
            for (left, right) in ma.into_iter().zip(mb).skip(first) {
                if a == b {
                    cut(&left, ca, &right, cb, dt, events, |t, _| t)?;
                } else {
                    debug_assert_eq!((a, b), (0, 1));
                    through(link, frame.as_ref(), (left, ca), (right, cb), dt, events)?;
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
    path.start = if link.motion.is_some() {
        Pose::from_parts(
            link.contact_point(Side::B, start.translation),
            map.rotation * start.rotation,
        )
    } else {
        map * start
    };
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

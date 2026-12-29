//! Study 455. One contact island with each body responding in its own axes.
use rapier3d::prelude::*;

// Metres, kg, seconds. This fixture compares one frozen impact before free flight.
const EPS: f32 = 1.0e-4;

fn world() -> PhysicsWorld {
    PhysicsWorld {
        gravity: Vector::ZERO,
        integration_parameters: IntegrationParameters {
            num_solver_iterations: 1,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn map(rotation: Rotation) -> Pose {
    Pose::from_parts(Vector::new(3., 4., -5.), rotation)
}

fn row(
    w: &mut PhysicsWorld,
    [a, b]: [RigidBodyHandle; 2],
    map: Pose,
    point: Vector,
    normal: Vector,
    friction: f32,
) -> ImpulseJointHandle {
    let da = w.bodies[a].position().inverse_transform_point(point);
    let db = w.bodies[b]
        .position()
        .inverse_transform_point(map.inverse_transform_point(point));
    let mut contact = MappedContact {
        normal,
        friction,
        max_correction: 0.,
        impact_time: 0.,
        points: Default::default(),
        len: 1,
    };
    contact.points[0] = (da, db, 0.);
    let mut data = GenericJoint::new(JointAxesMask::empty());
    data.second_to_first = Some(map);
    data.mapped_contact = Some(contact);
    w.insert_impulse_joint(a, b, data)
}

fn near(actual: Vector, expected: Vector) {
    assert!(
        actual.distance(expected) < EPS,
        "{actual:?} vs {expected:?}"
    );
}

fn turns() -> impl Iterator<Item = Rotation> {
    [0_f32, 1., 37., 45., 90., 179.]
        .map(|deg| Rotation::from_rotation_z(deg.to_radians()))
        .into_iter()
        .chain([Rotation::from_scaled_axis(Vector::new(-0.51, 0.78, 1.08))])
}

#[test]
fn off_center_impact_uses_each_owners_locked_response() {
    for r in turns() {
        for locked in [false, true] {
            let mut w = world();
            let link = map(r);
            let face = Rotation::from_scaled_axis(Vector::new(0.3, -0.21, 0.16));
            let normal = face * Vector::X;
            let box_pose = [face, r.inverse() * face * Rotation::from_rotation_x(0.4)];
            let witness = [Vector::ZERO, link.inverse_transform_point(Vector::ZERO)];
            let offsets = [
                Vector::new(0.35, 0.2, -0.12),
                Vector::new(-0.46, -0.19, 0.075),
            ];
            let ids = [0, 1].map(|i| {
                let center = witness[i] - box_pose[i] * offsets[i];
                let local = Pose::from_parts(
                    Vector::new(0.05, -0.12, 0.03),
                    Rotation::from_rotation_y(0.6),
                );
                let root = Pose::from_parts(center, box_pose[i]) * local.inverse();
                let mut body = RigidBodyBuilder::dynamic().pose(root);
                if i == 0 {
                    body = body.linvel(normal * 3.);
                } else if locked {
                    body = body.locked_axes(
                        LockedAxes::TRANSLATION_LOCKED_Y | LockedAxes::ROTATION_LOCKED_Z,
                    );
                }
                w.insert(
                    body,
                    ColliderBuilder::cuboid(offsets[i].x.abs(), 0.31, 0.22)
                        .position(local)
                        .mass([1.25, 4.5][i]),
                )
                .0
            });
            let edge = row(&mut w, ids, link, Vector::ZERO, normal, 0.);
            // Use Rapier's point-impulse API to measure the two unmodified owner responses.
            let axes = [-normal, r.inverse() * normal];
            let states = ids.map(|id| w.bodies[id].clone());
            let apply = |i: usize, load: f32| {
                let mut body = states[i].clone();
                body.apply_impulse_at_point(axes[i] * load, witness[i], false);
                body
            };
            let mut inv_mass = 0.;
            for i in 0..2 {
                let delta = apply(i, 1.).velocity_at_point(witness[i])
                    - states[i].velocity_at_point(witness[i]);
                inv_mass += delta.dot(axes[i]);
            }
            let load = 3. / inv_mass;
            w.step();
            let measured = -w.impulse_joints.get(edge).unwrap().impulses[0];
            assert!(
                (load - measured).abs() < EPS,
                "expected {load}, got {measured}, {r:?}, lock {locked}"
            );
            for (i, id) in ids.into_iter().enumerate() {
                let expected = apply(i, load);
                let actual = &w.bodies[id];
                near(actual.linvel(), expected.linvel());
                near(actual.angvel(), expected.angvel());
            }
            if locked {
                assert_eq!(w.bodies[ids[1]].linvel().y, 0.);
                assert_eq!(w.bodies[ids[1]].angvel().z, 0.);
            }
        }
    }
}

#[test]
fn friction_disk_transmits_only_the_projected_impulse() {
    let v = Vector::new(2., 3., -4.);
    for r in turns() {
        let mut w = world();
        let link = map(r);
        let body = RigidBodyBuilder::dynamic().lock_rotations();
        let ball = ColliderBuilder::ball(0.5);
        let a = w
            .insert(
                body.clone().translation(-Vector::X * 0.5).linvel(v),
                ball.clone().mass(1.),
            )
            .0;
        let b = w
            .insert(
                body.translation(link.inverse_transform_point(Vector::X * 0.5)),
                ball.mass(3.),
            )
            .0;
        row(&mut w, [a, b], link, Vector::ZERO, Vector::X, 0.5);
        w.step();
        let impulse = 1.5 * Vector::X + 0.75 * Vector::new(0., 0.6, -0.8);
        near(w.bodies[a].linvel(), v - impulse);
        near(r * w.bodies[b].linvel(), impulse / 3.);
    }
}

// The far contact starts separating. An impulse at the seam can still activate it.
fn chain(link: Option<Pose>, far_speed: f32) -> [Vector; 3] {
    let mut w = world();
    w.integration_parameters.num_internal_pgs_iterations = 32;
    w.integration_parameters
        .num_internal_stabilization_iterations = 32;
    let ids = [0, 1, 2].map(|i| {
        let p = Vector::X * (i as f32 - 0.5);
        let v = Vector::X * [2., 0., far_speed][i];
        let pose = if i == 0 {
            Pose::IDENTITY
        } else {
            link.unwrap_or_default()
        };
        let body = RigidBodyBuilder::dynamic()
            .translation(pose.inverse_transform_point(p))
            .linvel(pose.rotation.inverse() * v);
        w.insert(
            body,
            ColliderBuilder::ball(0.5)
                .mass([2., 1., 3.][i])
                .friction(0.),
        )
        .0
    });
    if let Some(frame) = link {
        row(&mut w, [ids[0], ids[1]], frame, Vector::ZERO, Vector::X, 0.);
    }
    w.step();
    assert_eq!(w.bodies.len(), 3);
    let mut velocities = ids.map(|id| w.bodies[id].linvel());
    if let Some(frame) = link {
        velocities[1] = frame.rotation * velocities[1];
        velocities[2] = frame.rotation * velocities[2];
    }
    velocities
}

#[test]
fn simultaneous_local_and_mapped_rows_match_an_unfolded_island() {
    for speed in [0.1, 1.9] {
        let reference = chain(None, speed);
        let shared = (4. + 3. * speed) / 6.;
        let active = speed < shared;
        let first = if active { shared } else { 4. / 3. };
        for r in turns() {
            let actual = chain(Some(map(r)), speed);
            for i in 0..3 {
                near(actual[i], reference[i]);
                near(
                    actual[i],
                    Vector::X * if i == 2 && !active { speed } else { first },
                );
            }
            near(
                actual[0] * 2. + actual[1] + actual[2] * 3.,
                Vector::X * (4. + 3. * speed),
            );
        }
    }
}

// Drive an offset hinge to its upper stop with both bodies free.
fn hinge(link: Option<Pose>) -> (Vector, Vector, Vector) {
    let mut w = PhysicsWorld {
        gravity: Vector::ZERO,
        ..Default::default()
    };
    w.integration_parameters.warmstart_joints = true;
    let frames = [Pose::IDENTITY, link.unwrap_or_default()];
    let ids = [0, 1].map(|i| {
        let frame = frames[i];
        let p = Vector::X * (i as f32 - 0.5);
        let body = RigidBodyBuilder::dynamic().pose(Pose::from_parts(
            frame.inverse_transform_point(p),
            frame.rotation.inverse(),
        ));
        w.insert(
            body,
            ColliderBuilder::cuboid(0.4, 0.2, 0.3).mass([2., 1.][i]),
        )
        .0
    });
    let mut joint: GenericJoint = RevoluteJointBuilder::new(Vector::Z)
        .local_anchor1(Vector::X * 0.5)
        .local_anchor2(-Vector::X * 0.5)
        .motor_velocity(1.8, 8.)
        .motor_max_force(10.)
        .limits([-0.3, 0.3])
        .into();
    joint.second_to_first = link;
    w.insert_impulse_joint(ids[0], ids[1], joint);
    let mut free_rate = Vector::ZERO;
    for tick in 0..30 {
        w.step();
        if tick == 6 {
            free_rate = frames[1].rotation * w.bodies[ids[1]].angvel() - w.bodies[ids[0]].angvel();
        }
    }
    let [a, b] = [0, 1].map(|i| frames[i] * *w.bodies[ids[i]].position());
    near(
        a.transform_point(Vector::X * 0.5),
        b.transform_point(-Vector::X * 0.5),
    );
    let angle = (a.rotation.inverse() * b.rotation).to_scaled_axis();
    assert!((angle.z - 0.3).abs() < 0.001);
    (free_rate, angle, b.translation)
}

#[test]
fn mapped_hinge_matches_unfolded_motor_speed_and_stop() {
    let reference = hinge(None);
    assert!(reference.0.z > 0.5);
    for r in turns() {
        let actual = hinge(Some(map(r)));
        near(actual.0, reference.0);
        assert!(actual.1.distance(reference.1) < 0.001);
        near(actual.2, reference.2);
    }
}

#[test]
fn a_locked_normal_cannot_accelerate_the_owner_along_a_free_axis() {
    for r in turns() {
        let mut w = world();
        let n = r * Vector::Y;
        let link = map(r);
        let ball = ColliderBuilder::ball(0.5);
        let a = w
            .insert(
                RigidBodyBuilder::kinematic_velocity_based()
                    .translation(-n * 0.5)
                    .linvel(n),
                ball.clone(),
            )
            .0;
        let b = w
            .insert(
                RigidBodyBuilder::dynamic()
                    .translation(link.inverse_transform_point(n * 0.5))
                    .locked_axes(LockedAxes::TRANSLATION_LOCKED_Y | LockedAxes::ROTATION_LOCKED),
                ball,
            )
            .0;
        row(&mut w, [a, b], link, Vector::ZERO, n, 0.);
        w.step();
        near(w.bodies[b].linvel(), Vector::ZERO);
    }
}

// Regenerate the real sphere/box witnesses as the target face turns.
fn turning_face(link: Option<Pose>) -> Vec<[Vector; 5]> {
    let mut w = world();
    let params = &mut w.integration_parameters;
    params.num_internal_pgs_iterations = 32;
    params.num_internal_stabilization_iterations = 0;
    params.contact_recycling = false;
    params.contact_softness.natural_frequency = 1e6;
    let frame = link.unwrap_or_default();
    let tilt = Rotation::from_rotation_y(13_f32.to_radians());
    let (a, ball) = w.insert(
        RigidBodyBuilder::dynamic()
            .translation(tilt * Vector::new(-0.25, 0.2, 0.13))
            .linvel(tilt * (2. * Vector::X)),
        ColliderBuilder::ball(0.25).mass(1.).friction(0.),
    );
    let (b, cube) = w.insert(
        RigidBodyBuilder::dynamic()
            .pose(frame.inverse() * Pose::from_parts(tilt * (0.5 * Vector::X), tilt)),
        ColliderBuilder::cuboid(0.5, 0.4, 0.3).mass(3.).friction(0.),
    );
    let mut handle = None;
    let mut trace = Vec::new();
    for _ in 0..12 {
        if let Some(link) = link {
            let first = *w.bodies[a].position();
            let second = link * *w.bodies[b].position();
            let hit = rapier3d::parry::query::contact(
                &first,
                w.colliders[ball].shape(),
                &second,
                w.colliders[cube].shape(),
                0.001,
            )
            .unwrap()
            .expect("sphere left the face");
            let edge = *handle
                .get_or_insert_with(|| row(&mut w, [a, b], link, hit.point1, hit.normal1, 0.));
            let data = &mut w.impulse_joints.get_mut(edge, false).unwrap().data;
            data.event_time_contact = true;
            let contact = data.mapped_contact.as_mut().unwrap();
            contact.max_correction = 3.;
            contact.normal = hit.normal1;
            contact.points[0] = (
                first.inverse_transform_point(hit.point1),
                second.inverse_transform_point(hit.point2),
                0.,
            );
        }
        w.step();
        let (sphere, target) = (&w.bodies[a], &w.bodies[b]);
        let center = frame.transform_point(target.center_of_mass());
        let axis = frame.rotation * (*target.rotation() * Vector::X);
        let gap = (center - sphere.center_of_mass()).dot(axis) - 0.75;
        assert!(gap.abs() < 0.001, "gap {gap}");
        trace.push([
            sphere.center_of_mass(),
            center,
            sphere.linvel(),
            frame.rotation * target.linvel(),
            frame.rotation * target.angvel(),
        ]);
    }
    trace
}

#[test]
fn event_time_correction_follows_the_unfolded_turning_face() {
    let reference = turning_face(None);
    let mapped = turning_face(Some(map(Rotation::from_scaled_axis(Vector::new(
        -0.51, 0.78, 1.08,
    )))));
    for (tick, (actual, expected)) in mapped.into_iter().zip(reference).enumerate() {
        for (i, (a, b)) in actual.into_iter().zip(expected).enumerate() {
            let limit = if i < 2 { 0.001 } else { 0.01 };
            assert!(a.distance(b) < limit, "tick {tick}, {a:?} vs {b:?}");
        }
    }
}

#[test]
fn event_time_contact_softness_is_opt_in() {
    let depth = 1. / 512.;
    for event in [false, true] {
        let mut w = world();
        w.integration_parameters
            .num_internal_stabilization_iterations = 0;
        let frame = map(Rotation::IDENTITY);
        let body = RigidBodyBuilder::dynamic().lock_rotations();
        let ball = ColliderBuilder::ball(0.5);
        let a = w
            .insert(
                body.clone()
                    .translation(-0.5 * Vector::X)
                    .linvel(2. * Vector::X),
                ball.clone().mass(1.),
            )
            .0;
        let b = w
            .insert(
                body.translation(frame.inverse_transform_point((0.5 - depth) * Vector::X)),
                ball.mass(3.),
            )
            .0;
        let edge = row(&mut w, [a, b], frame, Vector::ZERO, Vector::X, 0.);
        let data = &mut w.impulse_joints.get_mut(edge, false).unwrap().data;
        assert!(!data.event_time_contact);
        data.event_time_contact = event;
        let contact = data.mapped_contact.as_mut().unwrap();
        contact.max_correction = 3.;
        contact.points[0].1 -= Vector::X * depth;
        let dt = w.integration_parameters.dt;
        let k = w.integration_parameters.contact_softness;
        let speed = if event {
            (2. + k.erp_inv_dt(dt) * depth) * k.cfm_factor(dt)
        } else {
            2. + 0.25 * depth / dt
        };
        w.step();
        let impulse = -w.impulse_joints.get(edge).unwrap().impulses[0];
        assert!(
            (impulse - 0.75 * speed).abs() < EPS,
            "load {impulse}, speed {speed}"
        );
    }
}

// Unfolding a translation adds the drift to body two's velocity in the reference room.
fn translating_pair(link: Option<Pose>, incoming: Vector, drift: Vector) -> (Vector, Vector, f32) {
    let mut w = world();
    let params = &mut w.integration_parameters;
    params.num_internal_pgs_iterations = 32;
    params.num_internal_stabilization_iterations = 0;
    params.contact_softness.natural_frequency = 1e6;
    let frame = link.unwrap_or_default();
    let body = RigidBodyBuilder::dynamic().lock_rotations();
    let ball = ColliderBuilder::ball(0.5).friction(0.5);
    let a = w
        .insert(
            body.clone().translation(-0.5 * Vector::X).linvel(incoming),
            ball.clone().mass(1.),
        )
        .0;
    let b = w
        .insert(
            body.translation(frame.inverse_transform_point(0.5 * Vector::X))
                .linvel(if link.is_none() { drift } else { Vector::ZERO }),
            ball.mass(3.),
        )
        .0;
    let edge = link.map(|link| {
        let edge = row(&mut w, [a, b], link, Vector::ZERO, Vector::X, 0.5);
        let data = &mut w.impulse_joints.get_mut(edge, false).unwrap().data;
        assert!(data.second_to_first_motion.is_none());
        data.event_time_contact = true;
        data.second_to_first_motion = Some(MappedMotion {
            origin: frame.translation,
            linear: drift,
            angular: Vector::ZERO,
        });
        edge
    });
    w.step();
    let va = w.bodies[a].linvel();
    let vb = frame.rotation * w.bodies[b].linvel();
    if let Some(edge) = edge {
        let work = w.impulse_joints.get(edge).unwrap().mapped_work;
        (va, vb, work)
    } else {
        (va, vb - drift, 0.)
    }
}

#[test]
fn translating_portal_matches_unfolded_impact_and_accounts_for_sliding_work() {
    let x = Vector::X;
    let slip = Vector::new(0., 3., -4.);
    // Reduced mass is 0.75 kg. Sliding slows from 5 to 4 m/s at the friction cap.
    for (incoming, drift, impulse, loss) in [
        (Vector::ZERO, -2. * x, 1.5 * x, 1.5),
        (Vector::ZERO, 2. * x + slip, Vector::ZERO, 0.),
        (Vector::ZERO, -2. * x + slip, 1.5 * x - 0.15 * slip, 4.875),
        (3. * x, x, 1.5 * x, 1.5),
        (2. * x, Vector::ZERO, 1.5 * x, 1.5),
    ] {
        let (ref_a, ref_b, _) = translating_pair(None, incoming, drift);
        near(ref_a, incoming - impulse);
        near(ref_b, impulse / 3.);
        for turn in turns() {
            let (a, b, work) = translating_pair(Some(map(turn)), incoming, drift);
            near(a, ref_a);
            near(b, ref_b);
            near(a + 3. * b, incoming);
            let measured = 3. * b;
            let expected = -drift.dot(measured);
            assert!((work - expected).abs() < EPS, "work {work} vs {expected}");
            let delta =
                0.5 * (a.length_squared() + 3. * b.length_squared() - incoming.length_squared());
            assert!(
                (delta + loss - work).abs() < EPS,
                "kinetic change {delta}, loss {loss}, work {work}"
            );
        }
    }
}

#[test]
fn translating_work_excludes_speculative_gap_and_resets_on_the_next_solve() {
    for event in [false, true] {
        let mut w = world();
        let frame = map(Rotation::IDENTITY);
        let body = RigidBodyBuilder::dynamic().lock_rotations();
        let ball = ColliderBuilder::ball(0.5);
        let a = w
            .insert(
                body.clone().translation(-0.5 * Vector::X),
                ball.clone().mass(1.),
            )
            .0;
        let b = w
            .insert(
                body.translation(frame.inverse_transform_point(0.5 * Vector::X)),
                ball.mass(3.),
            )
            .0;
        let edge = row(&mut w, [a, b], frame, Vector::ZERO, Vector::X, 0.);
        let data = &mut w.impulse_joints.get_mut(edge, false).unwrap().data;
        data.event_time_contact = event;
        data.second_to_first_motion = Some(MappedMotion {
            linear: -2. * Vector::X,
            ..Default::default()
        });
        data.mapped_contact.as_mut().unwrap().points[0].1 +=
            w.integration_parameters.dt * Vector::X;
        w.step();
        let expected = if event { 1.5 } else { 0. };
        let work = w.impulse_joints.get(edge).unwrap().mapped_work;
        assert!((work - expected).abs() < EPS, "event {event}, work {work}");
        let data = &mut w.impulse_joints.get_mut(edge, false).unwrap().data;
        data.second_to_first_motion = None;
        w.step();
        assert_eq!(w.impulse_joints.get(edge).unwrap().mapped_work, 0.);
    }
}

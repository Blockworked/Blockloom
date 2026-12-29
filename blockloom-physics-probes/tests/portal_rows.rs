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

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
        gaps: None,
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

#[test]
fn rotating_portal_drives_both_tangents_at_the_second_witness() {
    for turn in turns() {
        for lead in [0., 1.] {
            let mut w = world();
            let params = &mut w.integration_parameters;
            params.dt = 1. / 64.;
            params.num_internal_pgs_iterations = 32;
            params.num_internal_stabilization_iterations = 0;
            params.contact_softness.natural_frequency = 1e6;
            let gap = lead * params.dt;
            let frame = map(turn);
            let center = (0.5 + gap) * Vector::X;
            let incoming = (2. + lead) * Vector::X;
            let body = RigidBodyBuilder::dynamic().lock_rotations();
            let ball = ColliderBuilder::ball(0.5);
            let a = w
                .insert(
                    body.clone().translation(-0.5 * Vector::X).linvel(incoming),
                    ball.clone().mass(1.),
                )
                .0;
            let b = w
                .insert(
                    body.translation(frame.inverse_transform_point(center)),
                    ball.mass(3.),
                )
                .0;
            let edge = row(&mut w, [a, b], frame, Vector::ZERO, Vector::X, 0.5);
            let data = &mut w.impulse_joints.get_mut(edge, false).unwrap().data;
            data.event_time_contact = true;
            data.mapped_contact.as_mut().unwrap().points[0].1 = turn.inverse() * (-0.5 * Vector::X);
            data.second_to_first_motion = Some(MappedMotion {
                origin: center,
                linear: Vector::ZERO,
                angular: Vector::new(0., -8., -6.),
            });
            w.step();
            // The center is still. The second witness slips at (0, 3, -4) m/s even across a gap.
            let impulse = Vector::new(1.5, -0.45, 0.6);
            near(w.bodies[a].linvel(), incoming - impulse);
            near(turn * w.bodies[b].linvel(), impulse / 3.);
            let work = w.impulse_joints.get(edge).unwrap().mapped_work;
            assert!(
                (work - 3.75).abs() < EPS,
                "gap {gap}, work {work}, turn {turn:?}"
            );
        }
    }
}

// Compare the instantaneous response with the same box spinning in an ordinary room.
fn spinning_box(link: Option<Pose>) -> ([Vector; 3], f32) {
    let mut w = world();
    let params = &mut w.integration_parameters;
    params.num_internal_pgs_iterations = 32;
    params.num_internal_stabilization_iterations = 0;
    params.contact_softness.natural_frequency = 1e6;
    let frame = link.unwrap_or_default();
    let face = Rotation::from_scaled_axis(Vector::new(0.31, -0.4, 0.6));
    let offset = Vector::new(-0.5, 0.25, 0.125);
    let local = Pose::from_parts(Vector::new(0.1, 0.2, -0.3), Rotation::from_rotation_y(0.37));
    let spin = face * (8. * Vector::Z);
    let a = w
        .insert(
            RigidBodyBuilder::dynamic().translation(face * (offset - 0.25 * Vector::X)),
            ColliderBuilder::ball(0.25).mass(1.).friction(0.),
        )
        .0;
    let b = w
        .insert(
            RigidBodyBuilder::dynamic()
                .pose(frame.inverse() * Pose::from_parts(Vector::ZERO, face) * local.inverse())
                .angvel(if link.is_none() { spin } else { Vector::ZERO }),
            ColliderBuilder::cuboid(0.5, 0.375, 0.25)
                .position(local)
                .mass(3.)
                .friction(0.),
        )
        .0;
    let edge = link.map(|link| {
        let edge = row(&mut w, [a, b], link, face * offset, face * Vector::X, 0.);
        let data = &mut w.impulse_joints.get_mut(edge, false).unwrap().data;
        data.event_time_contact = true;
        data.second_to_first_motion = Some(MappedMotion {
            angular: spin,
            ..Default::default()
        });
        edge
    });
    let initial = w.bodies[b].angvel();
    w.step();
    let to_face = face.inverse() * frame.rotation;
    let state = [
        face.inverse() * w.bodies[a].linvel(),
        to_face * w.bodies[b].linvel(),
        to_face * (w.bodies[b].angvel() - initial),
    ];
    let work = edge.map_or(0., |edge| w.impulse_joints.get(edge).unwrap().mapped_work);
    (state, work)
}

#[test]
fn rotating_portal_matches_an_unfolded_off_center_box_and_its_angular_work() {
    // A 3 kg cuboid has I_y = 0.3125 and I_z = 0.390625 about its center.
    let inv_mass = 1. + 1. / 3. + 0.125 * 0.125 / 0.3125 + 0.25 * 0.25 / 0.390625;
    let load = 2. / inv_mass;
    let (reference, _) = spinning_box(None);
    near(reference[0], -load * Vector::X);
    near(reference[1], (load / 3.) * Vector::X);
    near(
        reference[2],
        load * Vector::new(0., 0.125 / 0.3125, -0.25 / 0.390625),
    );
    for turn in turns() {
        let (actual, work) = spinning_box(Some(map(turn)));
        for i in 0..3 {
            near(actual[i], reference[i]);
        }
        let [a, b, omega] = actual;
        let kinetic = 0.5
            * (a.length_squared()
                + 3. * b.length_squared()
                + 0.3125 * omega.y.powi(2)
                + 0.390625 * omega.z.powi(2));
        assert!((work - 2. * load).abs() < EPS, "work {work}, load {load}");
        assert!(
            (work - kinetic - load).abs() < EPS,
            "kinetic {kinetic}, work {work}"
        );
    }
}

fn joint_world() -> PhysicsWorld {
    let mut w = world();
    let p = &mut w.integration_parameters;
    p.dt = 1. / 64.;
    p.num_internal_pgs_iterations = 32;
    p.num_internal_stabilization_iterations = 2;
    p.warmstart_joints = true;
    w
}

#[test]
fn translating_weld_tracks_signed_work_under_reversing_loads() {
    for turn in turns() {
        let mut w = joint_world();
        let dt = w.integration_parameters.dt;
        let mut frame = Pose::from_parts(Vector::ZERO, turn);
        let ball = ColliderBuilder::ball(0.5);
        let a = w
            .insert(RigidBodyBuilder::dynamic(), ball.clone().mass(1.))
            .0;
        let b = w
            .insert(
                RigidBodyBuilder::dynamic().pose(frame.inverse()),
                ball.mass(3.),
            )
            .0;
        let mut data = GenericJoint::new(JointAxesMask::LOCKED_FIXED_AXES);
        data.set_contacts_enabled(false);
        data.softness.natural_frequency = 1e6;
        let edge = w.insert_impulse_joint(a, b, data);
        // The pose starts coincident. The velocity constraint already sees the moving map.
        for (speed, force) in [(1., 0.), (1., 192.), (1., -64.), (-1., 0.), (0., 64.)] {
            let drift = speed * Vector::X;
            let data = &mut w.impulse_joints.get_mut(edge, true).unwrap().data;
            data.second_to_first = Some(frame);
            data.second_to_first_motion = (speed != 0.).then_some(MappedMotion {
                linear: drift,
                ..Default::default()
            });
            w.bodies[a].reset_forces(true);
            w.bodies[a].add_force(force * Vector::X, true);
            let free = w.bodies[a].linvel() + force * dt * Vector::X;
            let other = turn * w.bodies[b].linvel();
            let load = 0.75 * (other + drift - free);
            w.step();
            let solved = w.impulse_joints.get(edge).unwrap();
            near(w.bodies[a].linvel(), free + load);
            near(turn * w.bodies[b].linvel(), other - load / 3.);
            assert!((solved.impulses[0] - load.x).abs() < EPS);
            assert!((solved.mapped_work - drift.dot(load)).abs() < EPS);
            frame.translation += drift * dt;
            near(
                frame.transform_point(w.bodies[b].center_of_mass()),
                w.bodies[a].center_of_mass(),
            );
        }
    }
}

fn moving_weld(link: Option<Pose>, motion: MappedMotion) -> ([Vector; 4], f32) {
    let mut w = joint_world();
    let frame = link.unwrap_or_default();
    let centers = [Vector::new(-0.4, 0.2, 0.1), Vector::new(0.35, -0.25, 0.1)];
    let k = motion.linear + motion.angular.cross(centers[1] - motion.origin);
    let axis = Rotation::from_scaled_axis(Vector::new(0.2, -0.8, 0.4));
    let ids = [0, 1].map(|i| {
        let pose = Pose::from_parts(centers[i], Rotation::IDENTITY);
        let mut body =
            RigidBodyBuilder::dynamic().pose(if i == 0 { pose } else { frame.inverse() * pose });
        if i == 1 && link.is_none() {
            body = body.linvel(k).angvel(motion.angular);
        }
        w.insert(body, ColliderBuilder::ball(0.5).mass([1., 3.][i]))
            .0
    });
    let mut data = GenericJoint::new(JointAxesMask::LOCKED_FIXED_AXES);
    data.set_contacts_enabled(false);
    data.set_local_frame1(Pose::from_parts(-centers[0], axis));
    data.set_local_frame2(Pose::from_parts(-centers[1], axis));
    data.second_to_first = link;
    data.second_to_first_motion = link.map(|_| motion);
    let [a, b] = ids;
    let edge = w.insert_impulse_joint(a, b, data);
    let before = (w.bodies[b].linvel(), w.bodies[b].angvel());
    w.step();
    let state = [
        w.bodies[a].linvel(),
        w.bodies[a].angvel(),
        frame.rotation * (w.bodies[b].linvel() - before.0),
        frame.rotation * (w.bodies[b].angvel() - before.1),
    ];
    (state, w.impulse_joints.get(edge).unwrap().mapped_work)
}

#[test]
fn prescribed_weld_matches_an_unfolded_off_center_twist() {
    let motion = MappedMotion {
        origin: Vector::new(-0.25, 0.12, -0.5),
        linear: Vector::new(0.25, -0.4, 0.6),
        angular: Vector::new(1.1, -0.7, 1.3),
    };
    let reference = moving_weld(None, motion).0;
    for turn in turns() {
        let (state, work) = moving_weld(Some(map(turn)), motion);
        for i in 0..4 {
            near(state[i], reference[i]);
        }
        // Sphere two has mass 3 kg and moment of inertia 0.3 kg m^2.
        let k = Vector::new(0.311, -0.28, 0.613);
        let expected = -3. * k.dot(state[2]) - 0.3 * motion.angular.dot(state[3]);
        assert!(
            expected > 0.1 && (work - expected).abs() < EPS,
            "work {work}, expected {expected}"
        );
        near(state[0] + 3. * state[2], Vector::ZERO);
        near(state[1] - state[3], motion.angular);
    }
}

#[test]
fn prescribed_hinge_counts_motor_and_stop_reactions_once() {
    for turn in turns() {
        for (target, stopped, substeps) in [(0., false, 1), (4., false, 4), (4., true, 1)] {
            let mut w = joint_world();
            w.integration_parameters.num_solver_iterations = substeps;
            let frame = map(turn);
            let ball = ColliderBuilder::ball(0.5);
            let a = w
                .insert(RigidBodyBuilder::dynamic(), ball.clone().mass(1.))
                .0;
            let b = w
                .insert(
                    RigidBodyBuilder::dynamic().pose(frame.inverse()),
                    ball.mass(3.),
                )
                .0;
            let mut hinge = RevoluteJointBuilder::new(Vector::Z)
                .motor_velocity(target, 1e3)
                .motor_max_force(3.);
            if stopped {
                hinge = hinge.limits([-0.5, -0.05]);
            }
            let mut data: GenericJoint = hinge.into();
            data.set_contacts_enabled(false);
            data.softness.natural_frequency = 1e6;
            data.second_to_first = Some(frame);
            data.second_to_first_motion = Some(MappedMotion {
                angular: 2. * Vector::Z,
                ..Default::default()
            });
            let edge = w.insert_impulse_joint(a, b, data);
            w.step();
            let solved = w.impulse_joints.get(edge).unwrap();
            let axis = JointAxis::AngX as usize;
            let motor = solved.data.motors[axis].impulse;
            let stop = solved.data.limits[axis].impulse;
            let cap = 3. * w.integration_parameters.dt;
            let requested = if target > 2. { -cap } else { cap };
            // Raw motor and stop impulses describe the last substep. Work spans the solve.
            assert!(
                (motor * substeps as f32 - requested).abs() < EPS,
                "motor {motor}, cap {cap}"
            );
            // At the stop the full reaction cancels 2 rad/s of prescribed angular drift.
            let load = if stopped {
                2. / (1. / 0.1 + 1. / 0.3)
            } else {
                requested
            };
            assert!(
                ((motor + stop) * substeps as f32 - load).abs() < EPS,
                "motor {motor}, stop {stop}, load {load}"
            );
            near(w.bodies[a].angvel(), (load / 0.1) * Vector::Z);
            near(turn * w.bodies[b].angvel(), (-load / 0.3) * Vector::Z);
            assert!((solved.mapped_work - 2. * load).abs() < EPS);
        }
    }
}

#[test]
fn a_short_step_uses_the_clipped_gap_before_roundtripping_world_anchors() {
    let frame = Pose::from_parts(
        Vector::new(256., -140., 73.),
        Rotation::from_rotation_y(0.731),
    );
    for (gap, expected) in [(0.0_f32, 0.75_f32), (0.00025, 0.375), (0.00075, 0.)] {
        let mut w = world();
        w.integration_parameters.dt = 0.0005;
        let body = RigidBodyBuilder::dynamic().lock_rotations();
        let a = w
            .insert(
                body.clone().translation(-0.5 * Vector::X),
                ColliderBuilder::ball(0.5).mass(1.),
            )
            .0;
        let b = w
            .insert(
                body.translation(frame.inverse_transform_point((0.5 + gap) * Vector::X)),
                ColliderBuilder::ball(0.5).mass(3.),
            )
            .0;
        let id = row(&mut w, [a, b], frame, 0.5 * gap * Vector::X, Vector::X, 0.);
        let data = &mut w.impulse_joints.get_mut(id, false).unwrap().data;
        data.event_time_contact = true;
        data.second_to_first_motion = Some(MappedMotion {
            linear: -Vector::X,
            ..Default::default()
        });
        let contact = data.mapped_contact.as_mut().unwrap();
        contact.points[0].0 -= 0.5 * gap * Vector::X;
        contact.points[0].1 += frame.rotation.inverse() * (0.5 * gap * Vector::X);
        contact.gaps = Some([gap, 0., 0., 0.]);
        w.step();
        near(w.bodies[a].linvel(), -expected * Vector::X);
        near(
            frame.rotation * w.bodies[b].linvel(),
            (expected / 3.) * Vector::X,
        );
        assert!((w.impulse_joints.get(id).unwrap().mapped_work - expected).abs() < EPS);
    }
}

#[test]
fn a_short_trial_preserves_point_velocity_and_the_next_move_uses_its_own_target() {
    let run = |link: Option<Pose>, prescribed: bool| {
        let mut w = world();
        let params = &mut w.integration_parameters;
        params.dt = 0.00000025;
        params.num_internal_stabilization_iterations = 0;
        params.num_internal_pgs_iterations = 32;
        params.contact_softness.natural_frequency = 1e6;
        let start = 20. * Vector::X;
        let point = start + Vector::new(0.25, 0.125, 0.);
        let rate = 5. * Vector::X;
        let spin = 2. * Vector::Z;
        let drive = if prescribed {
            RigidBodyBuilder::kinematic_position_based()
        } else {
            RigidBodyBuilder::kinematic_velocity_based()
                .linvel(rate)
                .angvel(spin)
        };
        let (a, _) = w.insert(
            drive.translation(start),
            ColliderBuilder::cuboid(0.25, 0.25, 0.25).friction(0.),
        );
        let pose = link.unwrap_or_default();
        let (b, _) = w.insert(
            RigidBodyBuilder::dynamic()
                .translation(pose.inverse_transform_point(point + 0.25 * Vector::X)),
            ColliderBuilder::ball(0.25).mass(3.).friction(0.),
        );
        let dt = w.integration_parameters.dt;
        let target = Pose::from_parts(start + dt * rate, Rotation::from_scaled_axis(dt * spin));
        assert!(((target.translation - start) / dt - rate).length() > 2.);
        if prescribed {
            w.bodies[a].set_next_kinematic_position_with_velocity(target, rate, spin);
        }
        if let Some(frame) = link {
            row(&mut w, [a, b], frame, point, Vector::X, 0.);
        }
        w.step();
        let velocity = pose.rotation * w.bodies[b].linvel();
        if prescribed {
            assert_eq!(w.bodies[a].position(), &target);
            near(w.bodies[a].linvel(), rate);
            near(w.bodies[a].angvel(), spin);
            w.step();
            near(w.bodies[a].linvel(), Vector::ZERO);
            near(w.bodies[a].angvel(), Vector::ZERO);
        }
        velocity
    };
    let expected = run(None, false);
    assert!(expected.x > 4.);
    near(run(None, true), expected);
    for r in turns() {
        let frame = Some(map(r));
        let reference = run(frame, false);
        assert!(reference.x > 4.);
        near(run(frame, true), reference);
    }
}

// With one solver iteration the legacy quaternion step turns by 2 atan(angle / 2).
#[test]
fn constant_twist_preserves_the_com_arc_when_events_split_a_tick() {
    let axis = Vector::new(0.3, -0.7, 0.4).normalize();
    let start = Pose::from_parts(Vector::new(-2., 0.5, 1.), Rotation::from_rotation_y(0.71));
    let local = Vector::new(0.7, 0.1, -0.2);
    let v = Vector::new(-0.2, 0.45, 1.1);
    for hz in [30., 60., 120.] {
        for pieces in [1, 2, 7] {
            for (exact, gyro) in [(false, false), (true, false), (false, true), (true, true)] {
                let mut w = world();
                assert!(!w.bodies.set_exact_angular_integration(exact));
                w.integration_parameters.dt = 1. / (pieces as f32 * hz);
                let id = w
                    .insert(
                        RigidBodyBuilder::dynamic()
                            .pose(start)
                            .gyroscopic_forces_enabled(gyro),
                        ColliderBuilder::ball(0.13).mass(3.).translation(local),
                    )
                    .0;
                let omega = axis * (0.75 * hz);
                w.bodies[id].set_linvel(v, true);
                w.bodies[id].set_angvel(omega, true);
                for _ in 0..pieces {
                    w.step();
                }
                let delta = 0.75_f32 / pieces as f32;
                let angle = if exact {
                    0.75
                } else {
                    2. * (delta * 0.5).atan() * pieces as f32
                };
                let rotation = Rotation::from_scaled_axis(axis * angle) * start.rotation;
                let com = start * local + v / hz;
                let rb = &w.bodies[id];
                near(rb.center_of_mass(), com);
                near(rb.translation(), com - rotation * local);
                near(rb.linvel(), v);
                if gyro {
                    // Isotropic inertia makes normalized momentum independent of orientation.
                    near(rb.angvel() / omega.length(), axis);
                } else {
                    near(rb.angvel(), omega);
                }
                for dir in [Vector::X, Vector::Y, Vector::Z] {
                    near(*rb.rotation() * dir, rotation * dir);
                }
                assert_eq!(w.bodies.set_exact_angular_integration(false), exact);
            }
        }
    }
}

#[test]
fn a_powered_hinge_reaches_both_stops_without_overrun_or_an_early_brake() {
    for turn in turns() {
        for sign in [-1., 1.] {
            for (hz, speed, swept) in [
                (64., 6., false),
                (30., 6., true),
                (64., 0.5, true),
                (64., 6., true),
                (120., 6., true),
                (240., 0.5, true),
            ] {
                let mut w = joint_world();
                w.integration_parameters.dt = 1. / hz;
                w.bodies.set_exact_angular_integration(swept);
                let f = map(turn);
                let ball = ColliderBuilder::ball(0.5);
                let a = w
                    .insert(RigidBodyBuilder::dynamic(), ball.clone().mass(1.))
                    .0;
                let b = w
                    .insert(RigidBodyBuilder::dynamic().pose(f.inverse()), ball.mass(3.))
                    .0;
                // Starting closer to the opposite stop still permits exactly 1 rad/s toward the target.
                let h = w.integration_parameters.dt;
                let limits = if sign > 0. {
                    [-0.25 * h, h]
                } else {
                    [-h, 0.25 * h]
                };
                let mut j: GenericJoint = RevoluteJointBuilder::new(Vector::Z)
                    .motor_velocity(sign * speed, 1e9)
                    .motor_max_force(1e5)
                    .limits(limits)
                    .into();
                j.set_contacts_enabled(false);
                j.softness.natural_frequency = 1e6;
                j.second_to_first = Some(f);
                j.second_to_first_motion = Some(MappedMotion {
                    angular: Vector::Z * 0.25 * sign,
                    ..Default::default()
                });
                let edge = w.insert_impulse_joint(a, b, j);
                w.step();
                let axis = JointAxis::AngX as usize;
                let joint = w.impulse_joints.get(edge).unwrap();
                let aa = w.bodies[a].angvel();
                let ab = turn * w.bodies[b].angvel();
                let relative = (ab - aa).z + 0.25 * sign;
                let stop = joint.data.limits[axis].impulse;
                let load = joint.data.motors[axis].impulse + stop;
                let expected = sign * if swept { speed.min(1.) } else { speed };
                assert!(
                    (relative - expected).abs() < EPS,
                    "{relative} vs {expected}, stop {stop}"
                );
                assert_eq!(stop.abs() > EPS, swept && speed > 1.);
                near(aa + 3. * ab, Vector::ZERO);
                near(aa, Vector::Z * (load / 0.1));
                assert!((joint.mapped_work - 0.25 * sign * load).abs() < EPS);
            }
        }
    }
}

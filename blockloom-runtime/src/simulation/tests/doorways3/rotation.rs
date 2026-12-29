//! Rotating prescribed openings. The reference uses inertial trajectories in both rooms.
use super::*;
use crate::doorways3::Doorways3;
use blockloom_core::{
    physics::{ColliderShape, ColliderSpec, MassSource, RigidbodySpec, doorway::Side},
    tilemap::{ContinuousPortal, PortalMotion},
};

const RATES: [f32; 3] = [30., 60., 120.];
const TIME: f32 = 1e-4;
const POSITION: f32 = 0.0005;
const SPEED: f32 = 1e-4;
const MASS: f32 = 2.5;
const RADIUS: f32 = 0.14;
const COM: Vec3 = Vec3::new(0.055, 0.08, -0.045);
const DEST: Vec3 = Vec3::new(5., 0., 0.);

fn turn() -> Quat {
    Quat::from_rotation_y((-90_f32 + 37.).to_radians())
}

fn z_drive(degrees: f32) -> PortalMotion {
    PortalMotion {
        period: 4.,
        angular_velocity: [0., 0., degrees],
        ..default()
    }
}

fn scene(rate: f32, motion: Option<PortalMotion>) -> Project {
    let mut project = rooms(RoomFace::Back);
    project.world.fixed_rate = rate;
    project
        .actor_mut("vault")
        .unwrap()
        .components
        .placement_mut()
        .position = (DEST + 4. * Vec3::Z).to_array();
    let hall = project.actor_mut("hall").unwrap();
    let mut room = hall.components.room().unwrap().clone();
    if motion.is_some() {
        room.doorway_3d.continuous = Some(ContinuousPortal {
            to_rotation: [0., 37., 0.],
            motion,
            ..default()
        });
    } else {
        room.doorway_3d.to.clear();
    }
    hall.components.insert(ActorComponent::Room { room });
    project
}

#[track_caller]
fn close(actual: Vec3, expected: Vec3, tolerance: f32) {
    assert!(
        actual.distance(expected) <= tolerance,
        "{actual:?} vs {expected:?}, limit {tolerance}"
    );
}

#[track_caller]
fn energy(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() <= 1e-3 * expected.abs().max(0.1),
        "{actual} vs {expected} J"
    );
}

// Compute the reference turn in double precision at absolute phase.
fn native_turn(omega: Vec3, rate: f32, ticks: usize, partial: f32) -> Quat {
    let time = ticks as f64 / f64::from(rate) + f64::from(partial);
    let axis = omega.as_dvec3();
    if axis == bevy::math::DVec3::ZERO {
        return Quat::IDENTITY;
    }
    bevy::math::DQuat::from_axis_angle(axis.normalize(), axis.length() * time).as_quat()
}

#[track_caller]
fn pose_matches(
    measured: Transform,
    com: Vec3,
    rotation: Quat,
    exact_com: Vec3,
    exact_rotation: Quat,
) {
    // Native parity checks orientation and pivot after the actual split integration.
    close(measured.translation, com - rotation * COM, POSITION);
    for axis in [Vec3::X, Vec3::Y] {
        close(measured.rotation * axis, rotation * axis, SPEED);
    }
    // Bound the analytic error of every material point by COM drift plus its chord.
    close(
        measured.translation,
        exact_com - exact_rotation * COM,
        POSITION,
    );
    let delta = measured.rotation * exact_rotation.inverse();
    let chord = 2. * RADIUS * Vec3::new(delta.x, delta.y, delta.z).length();
    let error = measured.transform_point(COM).distance(exact_com) + chord;
    assert!(error < POSITION, "material point error bound {error} m");
}

fn traveller(project: &mut Project, start: Vec3) {
    project.add_actor(cuboid(
        "traveller",
        start.to_array(),
        [2. * RADIUS; 3],
        BodyKind::None,
    ));
    let library = project.physics.materials.clone();
    let scene = project.active_scene_mut();
    let body = RigidbodySpec {
        mass: MassSource::Explicit { mass: MASS },
        angular_damping: 0.,
        ..default()
    };
    scene.set_rigidbody("traveller", body, &library).unwrap();
    let mut shape = ColliderSpec::new(ColliderShape::Sphere { radius: RADIUS });
    shape.center = COM.to_array();
    scene.add_collider("traveller", shape, &library).unwrap();
}

struct Flight {
    motion: PortalMotion,
    on_return: bool,
    witness: Vec3,
    velocity: Vec3,
    omega: Vec3,
}

impl Flight {
    fn run(&self, rate: f32) {
        // The two straight legs of the four-second shuttle have opposite derivatives.
        let (hit, s, ds) = if self.on_return {
            (2.113, -0.113, -1.)
        } else {
            (0.113, 0.113, 1.)
        };
        let [a, b] = [self.motion.velocity, self.motion.to_velocity].map(Vec3::from_array);
        let [wa, wb] = [
            self.motion.angular_velocity,
            self.motion.to_angular_velocity,
        ]
        .map(|v| Vec3::from_array(v.map(f32::to_radians)));
        // Set the initial COM from the exact exponential trajectory at the chosen hit.
        let exact_in = Quat::from_scaled_axis(self.omega * hit);
        let exact_a = Quat::from_scaled_axis(wa * s);
        let exact_b = Quat::from_scaled_axis(wb * s) * turn();
        let exact_out = exact_b * exact_a.inverse() * exact_in;
        let exact_before = s * a + exact_a * self.witness + exact_in * COM;
        let exact_after = DEST + s * b + exact_b * self.witness + exact_out * COM;
        let start_com = exact_before - self.velocity * hit;
        let lift = |s: f32, rotate: Quat, from: Vec3, to: Vec3| {
            let at_a = ds * (a + wa.cross(from - s * a));
            let at_b = ds * (b + wb.cross(to - DEST - s * b));
            let linear = at_b + rotate * (self.velocity - at_a);
            let angular = ds * wb + rotate * (self.omega - ds * wa);
            (linear, angular, at_b - rotate * at_a)
        };
        let (exact_v, exact_w, _) = lift(s, exact_b * exact_a.inverse(), exact_before, exact_after);

        // Solve the discrete pivot crossing in its known bracket without using a receipt.
        let cut = (hit * rate).ceil() as usize;
        let start = (cut - 1) as f32 / rate;
        let distance = |t: f32| s + ds * (t - hit);
        let orient = |t: f32| native_turn(self.omega, rate, cut - 1, t - start);
        let depth = |t: f32| {
            let normal = Quat::from_scaled_axis(wa * distance(t)) * Vec3::X;
            let pivot = start_com + t * self.velocity - orient(t) * COM;
            normal.dot(pivot - a * distance(t))
        };
        let (mut left, mut right) = (start, cut as f32 / rate);
        assert!(depth(left) < 0. && depth(right) > 0.);
        for _ in 0..24 {
            let t = (left + right) * 0.5;
            if depth(t) < 0. {
                left = t;
            } else {
                right = t;
            }
        }
        let native_hit = right;
        let displacement = distance(native_hit);
        let entry = Quat::from_scaled_axis(wa * displacement);
        let exit = Quat::from_scaled_axis(wb * displacement) * turn();
        let rotate = exit * entry.inverse();
        let initial_turn = orient(native_hit);
        let final_turn = rotate * initial_turn;
        let incoming_com = start_com + self.velocity * native_hit;
        let outgoing_com = DEST + b * displacement + rotate * (incoming_com - a * displacement);
        let (linear, angular, bias) = lift(displacement, rotate, incoming_com, outgoing_com);
        let inertia = 0.4 * MASS * RADIUS.powi(2);
        let kinetic =
            |v: Vec3, w: Vec3| 0.5 * (MASS * v.length_squared() + inertia * w.length_squared());
        let work = kinetic(linear, angular) - kinetic(self.velocity, self.omega);
        let asleep = self.velocity == Vec3::ZERO && self.omega == Vec3::ZERO;
        let mut project = scene(rate, Some(self.motion));
        traveller(&mut project, start_com - COM);
        let mut app = run(project);
        let owner = id(&app, "traveller");
        launch(&mut app, "traveller", self.velocity);
        spin(&mut app, "traveller", self.omega);
        let mut handles = None;
        for tick in 1..=cut + 2 {
            if asleep && tick == 2 {
                app.world_mut().entity_mut(owner).insert(rp::Sleeping {
                    sleeping: true,
                    ..default()
                });
            }
            app.update();
            let now = tick as f32 / rate;
            let doors = app.world().resource::<Doorways3>();
            assert_eq!(doors.stopped, None, "{rate} Hz, tick {tick}");
            assert!((doors.elapsed - f64::from(now)).abs() < 2e-6);
            assert_eq!(
                doors.receipts.len(),
                usize::from(tick == cut),
                "{rate} Hz, tick {tick}"
            );
            energy(doors.contact_work, 0.);
            if tick == cut {
                let event = &doors.receipts[&owner];
                let at = (tick as f32 - 1. + event.fraction) / rate;
                assert!((at - hit).abs() < TIME, "crossed at {at}, expected {hit}");
                assert_eq!(event.side, Side::A);
                assert!((at - native_hit).abs() < TIME);
                pose_matches(
                    event.before,
                    incoming_com,
                    initial_turn,
                    exact_before,
                    exact_in,
                );
                pose_matches(
                    event.after,
                    outgoing_com,
                    final_turn,
                    exact_after,
                    exact_out,
                );
                close(event.incoming.linear, self.velocity, SPEED);
                close(event.incoming.angular, self.omega, SPEED);
                close(event.outgoing.linear, linear, SPEED);
                close(event.outgoing.angular, angular, SPEED);
                close(event.outgoing.linear, exact_v, SPEED);
                close(event.outgoing.angular, exact_w, SPEED);
                close(event.linear_bias, bias, SPEED);
                close(event.angular_bias, ds * (wb - rotate * wa), SPEED);
                energy(event.transport_work, work);
                // The pivot and the COM have different tangent velocities at the cut.
                let v_pivot =
                    event.outgoing.linear - event.outgoing.angular.cross(final_turn * COM);
                let local =
                    entry.inverse() * (incoming_com - initial_turn * COM - a * displacement);
                let relative = self.velocity
                    - self.omega.cross(initial_turn * COM)
                    - ds * (a + wa.cross(entry * local));
                close(
                    v_pivot,
                    rotate * relative + ds * (b + wb.cross(exit * local)),
                    SPEED,
                );
            }
            let (com, rotation, exact_com, exact_rotation, v, w) = if tick < cut {
                (
                    start_com + now * self.velocity,
                    native_turn(self.omega, rate, tick, 0.),
                    start_com + now * self.velocity,
                    Quat::from_scaled_axis(now * self.omega),
                    self.velocity,
                    self.omega,
                )
            } else {
                let remainder = cut as f32 / rate - native_hit;
                (
                    outgoing_com + (now - native_hit) * linear,
                    native_turn(angular, rate, tick - cut, remainder) * final_turn,
                    exact_after + (now - hit) * exact_v,
                    Quat::from_scaled_axis((now - hit) * exact_w) * exact_out,
                    linear,
                    angular,
                )
            };
            assert_eq!(id(&app, "traveller"), owner);
            let pose = app.world().get::<PhysicsPose>(owner).unwrap().0;
            pose_matches(pose, com, rotation, exact_com, exact_rotation);
            close(speed(&app, "traveller").linear, v, SPEED);
            close(speed(&app, "traveller").angular, w, SPEED);
            if tick >= cut {
                close(speed(&app, "traveller").linear, exact_v, SPEED);
                close(speed(&app, "traveller").angular, exact_w, SPEED);
            }
            let world = app.world_mut();
            let handle = world.get::<rp::RapierRigidBodyHandle>(owner).unwrap().0;
            let set = world
                .query::<&rp::RapierRigidBodySet>()
                .single(world)
                .unwrap();
            let body = &set.bodies[handle];
            let ids = (handle, body.colliders()[0]);
            assert_eq!(*handles.get_or_insert(ids), ids);
            assert_eq!(body.colliders().len(), 1);
            close(body.center_of_mass(), com, POSITION);
            close(body.local_center_of_mass(), COM, SPEED);
            if asleep && tick >= 2 {
                assert_eq!(body.is_sleeping(), tick < cut, "{rate} Hz, tick {tick}");
            }
        }
    }
}

#[test]
fn a_rotating_plane_sweeps_an_offset_sleeping_body_on_either_stroke() {
    for rate in RATES {
        for on_return in [false, true] {
            Flight {
                motion: z_drive(120.),
                on_return,
                witness: Vec3::new(0., if on_return { -0.55 } else { 0.55 }, 0.1),
                velocity: Vec3::ZERO,
                omega: Vec3::ZERO,
            }
            .run(rate);
        }
    }
}

#[test]
fn two_translating_noncoaxial_rotors_lift_the_com_and_release_a_spinner() {
    let flight = Flight {
        motion: PortalMotion {
            period: 4.,
            velocity: [0.3, 0.35, -0.2],
            to_velocity: [-0.5, 0.25, 0.4],
            angular_velocity: [43., 18., 72.],
            to_angular_velocity: [-54., 92., 11.],
        },
        on_return: false,
        witness: Vec3::new(0., 0.37, -0.21),
        velocity: Vec3::new(2., -0.2, 0.1),
        omega: Vec3::new(0.7, -0.5, 2.),
    };
    for rate in RATES {
        flight.run(rate);
    }
}

fn sphere(name: &str, at: Vec3, radius: f32, mass: f32) -> Actor {
    let mut actor = cuboid(name, at.to_array(), [2. * radius; 3], BodyKind::Dynamic);
    actor.components.set_visual(Visual::Sphere {
        radius,
        color: "#ffffff".into(),
    });
    actor.components.set_physics(Physics {
        mass: Some(mass),
        ..actor.physics()
    });
    actor
}

fn ordinary_impact(project: Project) -> App {
    // Match the opt-in Rapier impact settings in the ordinary no-link world.
    let mut app = run(project);
    crate::doorways3::configure_reference(app.world_mut());
    app
}

#[test]
fn an_off_axis_rotor_can_supply_or_absorb_work_during_a_glancing_impact() {
    // At t=0 the same inertial witness can be used in the near and unfolded rooms.
    let point = Vec3::new(0., 0.55, -0.02);
    let face = Quat::from_rotation_y(13_f32.to_radians());
    let normal = face * Vec3::X;
    let offset = Vec3::new(0., 0.12, 0.09);
    let lever = face * (offset - 0.5 * Vec3::X);
    let ball = point - 0.25 * normal;
    let target = point - lever;
    let inertia = Vec3::new(0.8 * 0.8 + 0.6 * 0.6, 1. + 0.6 * 0.6, 1. + 0.8 * 0.8) * (3. / 12.);
    let inverse_mass = 1. + 1. / 3. + offset.z.powi(2) / inertia.y + offset.y.powi(2) / inertia.z;
    let closing = 0.5;
    let expected = closing / inverse_mass;
    for sign in [1., -1.] {
        let drive = 60. * sign;
        let omega = Vec3::Z * f32::to_radians(drive);
        let drift = omega.cross(point);
        // The tangential speed takes the sphere off the turning face after one impulse.
        let incoming = normal * (closing + drift.dot(normal)) - sign * 6. * Vec3::Y;
        let trial = |moving: bool| {
            let mut project = scene(120., moving.then(|| z_drive(drive)));
            let frame = if moving {
                Transform::from_translation(DEST).with_rotation(turn())
            } else {
                Transform::IDENTITY
            };
            let mut cube = cuboid(
                "box",
                frame.transform_point(target).to_array(),
                [1., 0.8, 0.6],
                BodyKind::Dynamic,
            );
            let (x, y, z) = (frame.rotation * face).to_euler(EulerRot::XYZ);
            cube.components.placement_mut().rotation = [x, y, z].map(f32::to_degrees);
            cube.components.set_physics(Physics {
                mass: Some(3.),
                ..cube.physics()
            });
            project.add_actor(sphere("ball", ball, 0.25, 1.));
            project.add_actor(cube);
            let mut app = if moving {
                run(project)
            } else {
                ordinary_impact(project)
            };
            let spin_shift = if moving { Vec3::ZERO } else { omega };
            let com_shift = spin_shift.cross(ball);
            // Freeze the unfolding at impact. Transform the full twist of the sphere.
            launch(&mut app, "ball", incoming - com_shift);
            spin(&mut app, "ball", -spin_shift);
            app.update();
            let doors = app.world().resource::<Doorways3>();
            assert_eq!(doors.stopped, None);
            assert!(doors.receipts.is_empty());
            let work = doors.contact_work;
            let a = speed(&app, "ball");
            let b = speed(&app, "box");
            let linear_a = a.linear + com_shift;
            let linear_b = frame.rotation.inverse() * b.linear;
            let spin_b = frame.rotation.inverse() * b.angular;
            // The ordinary control samples only the impact. The rotating link can
            // sample a later separation in the same tick. Check the last left endpoint.
            let mut separated = false;
            if moving {
                let (_, earlier) = doors.accepted_intervals.split_last().unwrap();
                let h: f32 = earlier.iter().sum();
                let turn = Quat::from_scaled_axis(h * omega);
                let torque = lever.cross(expected * normal);
                let spin = face * ((face.inverse() * torque) / inertia);
                let pose = turn * Quat::from_scaled_axis(h * spin) * face;
                let centre = turn * (target + h * expected * normal / 3.);
                let relative =
                    pose.inverse() * (ball + h * (incoming - normal * expected) - centre);
                let gap = (relative.abs() - Vec3::new(0.5, 0.4, 0.3))
                    .max(Vec3::ZERO)
                    .length()
                    - 0.25;
                separated = gap > 0.0001;
                eprintln!("rotor {drive} deg/s, final sample {h} s, expected gap {gap} m");
                assert_eq!(doors.contacts.current.is_empty(), separated);
            }
            let events = app
                .world_mut()
                .non_send_mut::<Engine>()
                .contacts
                .deliver(u64::MAX);
            assert_eq!(events.len(), 1 + usize::from(separated), "{events:?}");
            assert_eq!(events[0].phase, ContactPhase::Enter);
            if separated {
                assert_eq!(events[1].phase, ContactPhase::Exit);
                assert_eq!(events[1].tick, events[0].tick);
            }
            let hit = events[0].seen_by("ball").unwrap().payload.unwrap();
            assert!(
                (hit.impulse - expected).abs() < SPEED,
                "{hit:?}, expected {expected}"
            );
            close(hit.normal.into(), normal, SPEED);
            if moving {
                close(hit.relative_velocity.into(), drift - incoming, SPEED);
                close(hit.points[0].point.into(), point, POSITION);
                // Torque on the rotating opening is the negative of the ball's torque.
                let torque = point.cross(expected * normal);
                energy(work, -omega.dot(torque));
                assert!(sign * work > 0.);
            } else {
                energy(work, 0.);
            }
            close(a.angular + spin_shift, Vec3::ZERO, SPEED);
            close(linear_a, incoming - normal * expected, SPEED);
            close(3. * linear_b, normal * expected, SPEED);
            let angular_momentum = face * (inertia * (face.inverse() * spin_b));
            close(angular_momentum, lever.cross(expected * normal), SPEED);
            if moving {
                let before = 0.5 * incoming.length_squared();
                let after = 0.5
                    * (linear_a.length_squared()
                        + 3. * linear_b.length_squared()
                        + spin_b.dot(angular_momentum));
                energy(before + work - after, 0.5 * closing * expected);
            }
            [linear_a, linear_b, spin_b]
        };
        let reference = trial(false);
        for (actual, ordinary) in trial(true).into_iter().zip(reference) {
            close(actual, ordinary, SPEED);
        }
    }
}

#[test]
fn a_turning_map_can_activate_then_release_an_apparently_separating_pair() {
    let hit = 0.013;
    let omega = std::f32::consts::FRAC_PI_2;
    let entry = Quat::from_rotation_z(omega * hit);
    let point = Vec3::new(0., 0.65, 0.08);
    let normal = entry * Vec3::X;
    let incoming = entry * Vec3::new(-0.2, -6., 0.);
    let start = entry * (point - 0.25 * Vec3::X) - hit * incoming;
    let remote = DEST + turn() * (point + 0.25 * Vec3::X);
    let drift = omega * Vec3::Z.cross(entry * point);
    let closing = normal.dot(incoming - drift);
    let impulse = 0.75 * closing;
    assert!(incoming.dot(normal) < 0. && closing > 0.);
    for rate in RATES {
        let mut project = scene(rate, Some(z_drive(90.)));
        project.add_actor(sphere("near", start, 0.25, 1.));
        project.add_actor(sphere("far", remote, 0.25, 3.));
        let mut app = run(project);
        launch(&mut app, "near", incoming);
        let mut phases = Vec::new();
        let mut work = 0.;
        let mut delivered = 0.;
        for tick in 1..=(rate / 15.) as usize {
            app.update();
            let time = tick as f32 / rate;
            let doors = app.world().resource::<Doorways3>();
            assert_eq!(doors.stopped, None, "{rate} Hz, tick {tick}");
            assert!(doors.receipts.is_empty());
            work += doors.contact_work;
            let near = speed(&app, "near").linear;
            let far = speed(&app, "far").linear;
            let events = app
                .world_mut()
                .non_send_mut::<Engine>()
                .contacts
                .deliver(u64::MAX);
            if time < hit {
                close(near, incoming, SPEED);
                close(far, Vec3::ZERO, SPEED);
                energy(work, 0.);
                assert!(events.is_empty());
                continue;
            }
            for event in events {
                phases.push(event.phase);
                if event.phase == ContactPhase::Exit {
                    continue;
                }
                let payload = event.seen_by("near").unwrap().payload.unwrap();
                delivered += payload.impulse;
                if event.phase == ContactPhase::Enter {
                    assert_eq!(tick, (hit * rate).ceil() as usize);
                    close(payload.normal.into(), normal, SPEED);
                    close(payload.relative_velocity.into(), drift - incoming, SPEED);
                    close(payload.points[0].point.into(), entry * point, POSITION);
                    let other = event.seen_by("far").unwrap().payload.unwrap();
                    close(
                        other.points[0].point.into(),
                        DEST + turn() * point,
                        POSITION,
                    );
                }
            }
            assert!(
                (delivered - impulse).abs() < SPEED,
                "{delivered} vs {impulse} Ns"
            );
            close(near, incoming - normal * impulse, SPEED);
            close(far, turn() * Vec3::X * (impulse / 3.), SPEED);
            let at = pos(&app, "near");
            let recovered = normal.dot(at - start - time * near) / normal.dot(incoming - near);
            assert!(
                (recovered - hit).abs() < TIME,
                "hit at {recovered}, expected {hit}"
            );
            close(at, start + hit * incoming + (time - hit) * near, POSITION);
            close(pos(&app, "far"), remote + (time - hit) * far, POSITION);
            energy(work, -impulse * normal.dot(drift));
            let loss = work
                + 0.5
                    * (incoming.length_squared()
                        - near.length_squared()
                        - 3. * far.length_squared());
            energy(loss, 0.5 * impulse * closing);
        }
        assert_eq!(phases.first(), Some(&ContactPhase::Enter));
        assert_eq!(phases.last(), Some(&ContactPhase::Exit));
        assert!(
            phases[1..phases.len() - 1]
                .iter()
                .all(|p| *p == ContactPhase::Stay)
        );
    }
}

#[test]
fn rotation_can_open_a_gap_that_a_frozen_map_would_close() {
    let point = Vec3::new(0., 0.65, 0.08);
    let start = point - 0.252 * Vec3::X;
    let remote = DEST + turn() * (point + 0.252 * Vec3::X);
    let incoming = 0.6 * Vec3::X;
    for rate in RATES {
        let mut project = scene(rate, Some(z_drive(-90.)));
        project.add_actor(sphere("near", start, 0.25, 1.));
        project.add_actor(sphere("far", remote, 0.25, 3.));
        let mut app = run(project);
        launch(&mut app, "near", incoming);
        for tick in 1..=(rate / 30.) as usize {
            app.update();
            let doors = app.world().resource::<Doorways3>();
            assert_eq!(doors.stopped, None);
            assert!(doors.receipts.is_empty() && doors.contacts.current.is_empty());
            energy(doors.contact_work, 0.);
            close(speed(&app, "near").linear, incoming, SPEED);
            close(speed(&app, "far").linear, Vec3::ZERO, SPEED);
            close(
                pos(&app, "near"),
                start + tick as f32 / rate * incoming,
                POSITION,
            );
            close(pos(&app, "far"), remote, POSITION);
            assert!(
                app.world_mut()
                    .non_send_mut::<Engine>()
                    .contacts
                    .deliver(u64::MAX)
                    .is_empty()
            );
        }
    }
}

#[test]
fn a_rotating_jamb_cannot_sweep_through_a_ball_between_clear_endpoints() {
    let motion = PortalMotion {
        angular_velocity: [180., 0., 0.],
        ..z_drive(0.)
    };
    let radius = 0.025_f32;
    let omega = std::f32::consts::PI;
    for depth in [0.01, 0.03] {
        let mut project = scene(30., Some(motion));
        let at = Vec3::new(-depth, -1.25, 0.95);
        // Both endpoint poses clear the vertical edge. Only the swept rim can hit.
        assert!(at.z < 1. - radius);
        assert!((Quat::from_rotation_x(-omega / 30.) * at).z > 1. + radius);
        project.add_actor(sphere("ball", at, radius, 1.));
        let mut app = run(project);
        app.update();
        let doors = app.world().resource::<Doorways3>();
        assert!(doors.receipts.is_empty());
        energy(doors.contact_work, 0.);
        close(pos(&app, "ball"), at, POSITION);
        close(speed(&app, "ball").linear, Vec3::ZERO, SPEED);
        if depth < radius {
            // At first touch z cos(theta) - y sin(theta) equals the rim minus the section radius.
            let target = 1. - (radius * radius - depth * depth).sqrt();
            let angle = (target / at.y.hypot(at.z)).asin() - at.z.atan2(-at.y);
            let hit = angle / omega;
            assert!(
                doors.stopped.is_some_and(|why| why.contains("rim")),
                "{:?}",
                doors.stopped
            );
            assert!(
                (doors.elapsed as f32 - hit).abs() < TIME,
                "advanced to {}, expected {hit}",
                doors.elapsed
            );
        } else {
            assert_eq!(doors.stopped, None);
            assert!((doors.elapsed - 1. / 30.).abs() < 2e-6);
        }
    }
}

#[test]
fn moving_images_of_static_surfaces_supply_the_witness_velocity_and_work() {
    let point = Vec3::new(0.125, 0.5, 0.);
    for rate in RATES {
        for turn_speed in [0., 60.] {
            let motion = PortalMotion {
                velocity: [-0.25, 0., 0.],
                ..z_drive(turn_speed)
            };
            let mut project = scene(rate, Some(motion));
            project.add_actor(sphere("ball", point - 0.25 * Vec3::X, 0.25, 1.));
            let wall_centre = DEST + turn() * (point + 0.1 * Vec3::X);
            let mut wall = cuboid(
                "wall",
                wall_centre.to_array(),
                [0.2, 0.7, 0.5],
                BodyKind::Static,
            );
            wall.components.placement_mut().rotation = [0., -53., 0.];
            project.add_actor(wall);
            let mut app = run(project);
            app.update();
            let doors = app.world().resource::<Doorways3>();
            assert_eq!(doors.stopped, None);
            assert!(doors.receipts.is_empty());
            // A turning wall can keep pushing. Project onto its instantaneous normal,
            // closing the small gap or penetration from the last tangent step.
            use bevy::math::DVec3;
            let mut at = point.as_dvec3() - 0.25 * DVec3::X;
            let mut velocity = DVec3::ZERO;
            let mut work = 0.;
            let mut t = 0.;
            let omega = f64::from(turn_speed).to_radians();
            let drive = -0.25 * DVec3::X;
            for &step in &doors.accepted_intervals {
                let (s, c) = (omega * t).sin_cos();
                let axis = DVec3::new(c, s, 0.);
                let wall = drive + omega * DVec3::Z.cross(at - t * drive);
                let gap = -0.125 - (at - t * drive).dot(axis);
                let impulse = ((wall - velocity).dot(axis) + gap / f64::from(step)).min(0.);
                work += impulse * wall.dot(axis);
                velocity += impulse * axis;
                at += f64::from(step) * velocity;
                t += f64::from(step);
            }
            assert!((t - f64::from(rate).recip()).abs() < 1e-7);
            eprintln!(
                "wall {rate} {turn_speed}, intervals {:?}, measured {:?}, work {} expected {work}",
                doors.accepted_intervals,
                speed(&app, "ball").linear,
                doors.contact_work
            );
            close(speed(&app, "ball").linear, velocity.as_vec3(), SPEED);
            close(pos(&app, "ball"), at.as_vec3(), SPEED);
            energy(doors.contact_work, work as f32);
            // In the moving basis the tangent coordinate obeys y'' = omega^2 y.
            let angle = omega * t;
            let tangent = 0.5 * angle.cosh() + 0.125 * angle.sinh();
            let (s, c) = angle.sin_cos();
            let exact =
                t * drive + DVec3::new(-0.125 * c - tangent * s, -0.125 * s + tangent * c, 0.);
            close(pos(&app, "ball"), exact.as_vec3(), 0.0001);
            close(pos(&app, "wall"), wall_centre, POSITION);
            assert!(
                app.world()
                    .non_send::<Engine>()
                    .contacts
                    .is_touching("ball", "wall")
            );
        }
    }
}

#[test]
fn a_change_of_quaternion_sign_does_not_add_a_revolution_to_a_sweep() {
    use crate::doorways3::short_spin;
    let expected = Vec3::Y * (3.5_f32 / 120.).to_radians();
    for yaw in [-180_f32, -90., 0., 90., 180.] {
        let from = Quat::from_rotation_y(yaw.to_radians() - expected.y * 0.5);
        let to = Quat::from_scaled_axis(expected) * from;
        for a in [from, -from] {
            for b in [to, -to] {
                assert!(short_spin(a, b).distance(expected) < 5e-7);
                assert!(short_spin(b, a).distance(-expected) < 5e-7);
            }
        }
    }
}

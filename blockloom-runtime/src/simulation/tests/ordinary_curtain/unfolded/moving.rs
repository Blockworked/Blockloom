//! Give the outlet its own inertial observer. Check the physical room state after transport.
use super::*;
use blockloom_core::tilemap::PortalMotion;

mod pin;
mod tilted;

pub(super) fn moving(project: &mut Project, motion: PortalMotion) {
    let hall = project.actor_mut("hall").unwrap();
    let mut room = hall.components.room().unwrap().clone();
    room.doorway_3d.continuous.as_mut().unwrap().motion = Some(motion);
    hall.components.insert(ActorComponent::Room { room });
}

fn position(app: &mut App, p: Vec3, turn: f32, velocity: impl Fn(Vec3) -> Vec3) {
    let mut query = app.world_mut().query::<&mut rp::RapierRigidBodySet>();
    let mut set = query.single_mut(app.world_mut()).unwrap();
    let (_, sb) = set.soft_bodies.iter_mut().next().unwrap();
    let spec = free_sheet();
    for i in 0..sb.num_particles() {
        let x = p + Quat::from_rotation_y(turn) * Vec3::from(spec.rest(i as u32));
        sb.set_particle_position(i, x);
        sb.set_particle_velocity(i, velocity(x));
    }
}

fn check_image(app: &mut App) -> (Vec<Vec3>, Vec<Vec3>) {
    let doors = app.world().resource::<Doorways3>();
    let (rest, motion) = doors.motion().unwrap();
    let sample = rest.sample(Some(motion), doors.elapsed);
    let map = crate::doorways3::as_pose(sample.door.map(Side::A));
    let drift = sample.drift(Side::A);
    let mut q = app
        .world_mut()
        .query::<(&rp::RapierRigidBodySet, &rp::RapierContextColliders)>();
    let (set, shapes) = q.single(app.world()).unwrap();
    let s = set.soft_bodies.iter().next().unwrap().1;
    let mesh = s.meshes().nth(1).unwrap();
    let co = &shapes.colliders[mesh.collider()];
    let vertices = co.shape().as_trimesh().unwrap().vertices();
    let mut points = Vec::new();
    let mut speeds = Vec::new();
    for (i, &vert) in vertices.iter().enumerate() {
        let p = map * s.particle_position(i);
        let v = map.rotation * s.particle_velocity(i)
            + Vec3::from_array(drift.at(p.to_array().into()).to_array());
        assert!(mesh.vertex(s, i).distance(p) < 1e-5);
        assert!((*co.position() * vert).distance(p) < 1e-5);
        assert!(mesh.vertex_velocity(s, i).distance(v) < 1e-5);
        points.push(p);
        speeds.push(v);
    }
    (points, speeds)
}

#[test]
fn sweeping_a_stationary_sheet_transports_each_material_point_once() {
    for hz in [30, 60, 120] {
        let spec = free_sheet();
        let (mut p, _) = rooms(&spec, hz, 0., Some(0.));
        let start = -0.54 * Vec3::X;
        p.actor_mut("cloth")
            .unwrap()
            .components
            .placement_mut()
            .position = start.to_array();
        let motion = PortalMotion {
            velocity: [-0.8, 0., 0.],
            to_velocity: [0., 0.15, 0.1],
            ..default()
        };
        moving(&mut p, motion);
        let mut app = play(p);
        let speed = Vec3::new(0., 0.15, 0.9);
        let particle = spec.density * 0.95 * 0.95 / 100.;
        let mut work = 0.;
        let mut exchange = 0.;
        let mut count = 0;
        let mut peak = 0_f32;
        for _ in 0..hz {
            advance(&mut app);
            let report = measurement(&app);
            work += report.transport_work;
            exchange += report.frame_work;
            count += report.crossings;
            let (points, speeds) = check_image(&mut app);
            let time = app.world().resource::<Doorways3>().elapsed as f32;
            let mut n = 0;
            for (i, &v) in speeds.iter().enumerate() {
                let x = start + Vec3::from(spec.rest(i as u32));
                let crossing = -x.x / 0.8;
                let far = crossing <= time + 1e-5;
                let y = frame(&app, "cloth").current[i];
                peak = peak.max(y.distance(x));
                if far {
                    n += 1;
                    let at = VAULT + Vec3::Y * (x.y + 0.15 * crossing) + Vec3::Z * 0.1 * crossing;
                    peak = peak.max(points[i].distance(at + speed * (time - crossing)));
                    assert!(v.distance(speed) < 0.0001, "{v}");
                }
            }
            assert_eq!(count, n);
            assert!((work - 0.5 * particle * n as f32 * speed.length_squared()).abs() < 1e-5);
        }
        eprintln!(
            "sweep {hz} Hz, {count} crossings, peak {peak} m, work {work} J, force residual {exchange} J"
        );
        assert_eq!(count, 70);
        assert!(peak < 0.0001 && exchange.abs() < 1e-5);
    }
}

#[test]
fn a_turning_exit_launches_one_free_sheet_into_inertial_flight() {
    for (rate, gravity, damping) in [(0., 0., 0.), (24., -2., 0.), (-21., -2., 0.25)] {
        for hz in [30, 60, 120] {
            let spec = DeformableSurface {
                damping,
                ..free_sheet()
            };
            let (mut p, _) = rooms(&spec, hz, gravity, Some(0.));
            p.actor_mut("cloth")
                .unwrap()
                .components
                .placement_mut()
                .rotation[1] = 90.;
            let motion = PortalMotion {
                velocity: [-0.6, 0., 0.],
                to_angular_velocity: [0., rate, 0.],
                period: 2.,
                ..default()
            };
            moving(&mut p, motion);
            let mut linked = play(p);
            let mut crossings = 0;
            let mut work = 0.;
            for _ in 0..hz / 5 {
                advance(&mut linked);
                crossings += measurement(&linked).crossings;
                work += measurement(&linked).transport_work;
            }
            let t0 = linked.world().resource::<Doorways3>().elapsed as f32;
            assert!((t0 - 0.2).abs() < 1e-6);
            assert_eq!(crossings, 100);
            let mut f = one(spec.clone());
            f.world.fixed_rate = hz as f32;
            f.world.gravity = [0., gravity, 0.];
            let mut flat = play(f);
            advance(&mut flat);
            // The plane reaches every point at 0.2 s. Gravity is uniform until that event.
            let (mut y, mut vy) = (0., 0.);
            for _ in 0..24 {
                vy += gravity / 120.;
                y += vy / 120.;
                vy /= 1. + damping / 120.;
            }
            let angle = rate.to_radians() * 0.2;
            let origin = VAULT + Vec3::Y * y;
            let linear = Vec3::Y * vy + Quat::from_rotation_y(angle) * Vec3::Z * 0.6;
            let spin = Vec3::Y * rate.to_radians();
            position(&mut flat, origin, angle, |x| {
                linear + spin.cross(x - origin)
            });
            let (mut peak, mut velocity, mut stretch) = (0_f32, 0_f32, 0_f32);
            let mut energy = 0.;
            for t in 0..=hz / 3 {
                if t > 0 {
                    advance(&mut flat);
                    advance(&mut linked);
                    assert_eq!(measurement(&linked).crossings, 0);
                }
                let (px, vx) = check_image(&mut linked);
                let set = physical(&mut flat);
                let s = set.soft_bodies.iter().next().unwrap().1;
                for (i, p) in s.particles().iter().enumerate() {
                    peak = peak.max(p.position().distance(px[i]));
                    velocity = velocity.max(p.velocity().distance(vx[i]));
                    if t == 0 {
                        energy += 0.5 * p.mass() * (p.velocity().length_squared() - vy * vy);
                    }
                }
                let q = s.particle_positions().collect::<Vec<_>>();
                stretch = stretch.max((strain(&spec, &px) - strain(&spec, &q)).abs());
            }
            eprintln!(
                "launch {hz} Hz, {rate} deg/s, peak {peak} m, velocity {velocity} m/s, strain {stretch}, work {work} vs {energy} J"
            );
            assert!((work - energy).abs() < 1e-4);
            assert!(peak < 0.001 && velocity < 0.01 && stretch < 0.01);
        }
    }
}

#[test]
fn the_outlet_carries_fabric_onto_a_stationary_ball_with_one_measured_load() {
    let spec = DeformableSurface {
        damping: 0.,
        ..default()
    };
    for hz in [30, 60, 120] {
        let (mut flat, _) = scene(&spec, hz, -9.81, None, START);
        let (mut p, map) = rooms(&spec, hz, -9.81, Some(37.));
        let drive = Vec3::Z * 0.38;
        moving(
            &mut p,
            PortalMotion {
                to_velocity: (map.rotation * -drive).to_array(),
                period: 4.,
                ..default()
            },
        );
        let mut b = ball("ball", map.transform_point(START), RADIUS, MASS);
        b.components.set_physics(Physics {
            body: BodyKind::Kinematic,
            mass: None,
            ..b.physics()
        });
        p.add_actor(b);
        let mut app = play(p);
        let (mut peak, mut penetration) = (0_f32, 0_f32);
        let (mut j, mut k) = (Vec3::ZERO, Vec3::ZERO);
        let mut work = 0.;
        let mut first = None;
        for tick in 1..=hz / 3 {
            let p = START + drive * (tick as f32 / hz as f32);
            flat.world_mut().resource_mut::<Target>().0 = p;
            advance(&mut flat);
            advance(&mut app);
            let m = measurement(&app);
            let r = measurement(&flat);
            if let Some(start) = m.first_contact {
                first.get_or_insert((tick - 1) as f32 / hz as f32 + start);
            }
            j += m.surface_impulse;
            k += r.surface_impulse;
            work += m.contact_work;
            let a = frame(&app, "cloth");
            let b = frame(&flat, "cloth");
            for (u, v) in a.current.iter().zip(&b.current) {
                peak = peak.max(u.distance(*v));
            }
            penetration = penetration.max(sphere_depth(&spec.triangles(), &a.current, p, RADIUS));
            check_image(&mut app);
        }
        eprintln!(
            "moving pressure {hz} Hz, first {first:?}, peak {peak} m, penetration {penetration} m, impulses {j} vs {k}, load work {work} J"
        );
        assert!(peak < 0.001 && penetration < 0.001);
        assert!(
            (first.unwrap() * drive.length() - (START.z.abs() - spec.margin - RADIUS)).abs()
                < 0.0001
        );
        assert!(work > 0. && k.length() > 0.005 && j.distance(k) < 0.02 * k.length());
    }
}

#[test]
fn a_turning_exit_launches_a_sheet_against_a_finite_mass_sphere() {
    for hz in [30, 60, 120] {
        for rate in [24_f32, -21.] {
            let spec = free_sheet();
            let target = VAULT + Vec3::new(0.083, -0.401, 0.153);
            let mut probe = ball("ball", target, RADIUS, MASS);
            crate::contacts::listen_for_stays(&mut probe);
            let (mut p, _) = rooms(&spec, hz, 0., Some(0.));
            p.actor_mut("cloth")
                .unwrap()
                .components
                .placement_mut()
                .rotation[1] = 90.;
            p.add_actor(probe.clone());
            moving(
                &mut p,
                PortalMotion {
                    velocity: [-0.6, 0., 0.],
                    to_angular_velocity: [0., rate, 0.],
                    period: 2.,
                    ..default()
                },
            );
            let mut linked = play(p);
            let mut crossed = 0;
            for _ in 0..hz / 5 {
                advance(&mut linked);
                let m = measurement(&linked);
                crossed += m.crossings;
                assert!(m.first_contact.is_none());
            }
            assert_eq!(crossed, 100);
            let mut f = one(spec.clone());
            f.world.fixed_rate = hz as f32;
            f.world.gravity = [0.; 3];
            f.add_actor(probe);
            let mut flat = play(f);
            advance(&mut flat);
            let turn = rate.to_radians() * 0.2;
            let v = Quat::from_rotation_y(turn) * Vec3::Z * 0.6;
            let spin = Vec3::Y * rate.to_radians();
            position(&mut flat, VAULT, turn, |x| v + spin.cross(x - VAULT));
            let initial = momentum(dynamics(&mut flat, "ball").0);
            let mut impulses = [0.; 2];
            let mut first = [None; 2];
            let (mut peak, mut depth, mut stretch, mut balance, mut reaction) =
                (0_f32, 0_f32, 0_f32, 0_f32, 0_f32);
            let mut delivered = false;
            for t in 0..hz / 3 {
                for (i, app) in [&mut linked, &mut flat].into_iter().enumerate() {
                    advance(app);
                    let m = measurement(app);
                    if let Some(when) = m.first_contact {
                        first[i].get_or_insert(t as f32 / hz as f32 + when);
                    }
                    impulses[i] += m.normal_impulse;
                }
                let (px, vx) = check_image(&mut linked);
                let (sheet, actual) = dynamics(&mut linked, "ball");
                let (reference, expected) = dynamics(&mut flat, "ball");
                let mut sum = actual.linvel() * actual.mass();
                let mut plain = Vec::new();
                for (i, p) in reference.particles().iter().enumerate() {
                    peak = peak.max(p.position().distance(px[i]));
                    plain.push(p.position());
                    sum += p.mass() * vx[i];
                }
                balance = balance.max(sum.distance(initial));
                depth = depth.max(sphere_depth(
                    sheet.boundary(),
                    &px,
                    actual.translation(),
                    RADIUS,
                ));
                stretch = stretch.max((strain(&spec, &px) - strain(&spec, &plain)).abs());
                peak = peak.max(actual.translation().distance(expected.translation()));
                reaction = reaction.max(actual.linvel().distance(expected.linvel()));
                let events = linked
                    .world_mut()
                    .non_send_mut::<Engine>()
                    .contacts
                    .deliver(u64::MAX);
                for e in events {
                    use blockloom_core::physics::ContactPhase;
                    if e.phase == ContactPhase::Exit {
                        continue;
                    }
                    let payload = e.seen_by("ball").unwrap().payload.unwrap();
                    assert!(payload.other_frame_3d.is_some());
                    assert!((payload.impulse - measurement(&linked).normal_impulse).abs() < 1e-5);
                    if !delivered {
                        let p = Vec3::from(payload.points[0].point);
                        let n = Vec3::from(payload.normal);
                        let rel = Vec3::from(payload.relative_velocity);
                        assert!(
                            n.z < -0.9 && (p.distance(target) - RADIUS).abs() < 1e-4,
                            "{p} {n}"
                        );
                        // The free sheet has already left the moving pivot and can deform.
                        let before = flat
                            .world_mut()
                            .non_send_mut::<Engine>()
                            .contacts
                            .deliver(u64::MAX)
                            .into_iter()
                            .find(|hit| hit.phase == ContactPhase::Enter)
                            .unwrap()
                            .seen_by("ball")
                            .unwrap()
                            .payload
                            .unwrap();
                        let u = Vec3::from(before.relative_velocity);
                        assert!(rel.distance(u) < 0.001, "{p} {rel} vs {u}");
                        assert!(n.distance(Vec3::from(before.normal)) < 0.001);
                        assert!(p.distance(Vec3::from(before.points[0].point)) < 1e-4);
                        delivered = true;
                    }
                }
            }
            eprintln!(
                "turning impact {hz} Hz, {rate} deg/s, peak {peak} m, penetration {depth} m, strain {stretch}, reaction {reaction} m/s, balance {balance} N s, impulses {impulses:?}, times {first:?}"
            );
            assert!(delivered && (first[0].unwrap() - first[1].unwrap()).abs() < 0.0001);
            assert!(
                peak < 0.001
                    && depth < 0.001
                    && stretch < 0.01
                    && balance < 1e-4
                    && reaction < 0.005
            );
            assert!(impulses[1] > 0.001 && (impulses[0] - impulses[1]).abs() < 0.02 * impulses[1]);
        }
    }
}

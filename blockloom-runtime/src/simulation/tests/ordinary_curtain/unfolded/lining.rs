//! Compare a second layer across a moving link with two ordinary free sheets.
use super::*;

const SPEED_IN: f32 = 0.51;
const GAP: f32 = 0.046;
const LEFT: Vec3 = Vec3::new(-0.045, -0.183, -GAP);
const RIGHT: Vec3 = Vec3::new(0.185, -0.183, -GAP);

fn layer(hz: u32, at: Vec3, angle: Option<f32>, drive: Vec3) -> (App, Transform) {
    let first = DeformableSurface {
        grid: [8, 7],
        ..free_sheet()
    };
    let (mut p, mut map) = rooms(&first, hz, 0., angle);
    if drive != Vec3::ZERO {
        moving::moving(
            &mut p,
            blockloom_core::tilemap::PortalMotion {
                period: 6.,
                to_velocity: drive.to_array(),
                ..default()
            },
        );
    }
    if at.x < 0. {
        map = Transform::IDENTITY;
    }
    let mut b = curtain(DeformableSurface {
        grid: [6; 2],
        size: [0.26, 0.48],
        density: 0.7,
        ..free_sheet()
    });
    b.id = "lining".into();
    b.name = "Lining".into();
    crate::contacts::listen_for_stays(&mut b);
    let t = b.components.placement_mut();
    t.position = (map.transform_point(at) + drive / (hz as f32)).to_array();
    t.rotation[1] = if at.x > 0. {
        angle.map_or(0., |a| a - 90.)
    } else {
        0.
    };
    p.add_actor(b);
    let mut app = play(p);
    advance(&mut app);
    let mut q = app.world_mut().query::<&mut rp::RapierRigidBodySet>();
    let mut set = q.single_mut(app.world_mut()).unwrap();
    let (_, b) = set
        .soft_bodies
        .iter_mut()
        .find(|(_, s)| s.num_particles() == 36)
        .unwrap();
    for i in 0..36 {
        b.set_particle_velocity(i, map.rotation * Vec3::Z * SPEED_IN + drive);
    }
    (app, map)
}

fn check(hz: u32, at: Vec3, drive: Vec3) {
    let (mut linked, map) = layer(hz, at, Some(37.), drive);
    let (mut plain, _) = layer(hz, at, None, Vec3::ZERO);
    let mut error = 0_f32;
    let mut balance = 0_f32;
    let mut hits = [0.; 2];
    let mut first = None;
    let mut heard = 0;
    let mut joined = 0;
    let mut measured = [Vec3::ZERO; 2];
    for tick in 0..hz / 5 {
        advance(&mut linked);
        advance(&mut plain);
        let doors = linked.world().resource::<Doorways3>();
        let time = doors.elapsed as f32;
        let pairs = linked
            .world()
            .non_send::<Engine>()
            .contacts
            .pairs_between("cloth", "lining");
        assert!(pairs <= 1);
        joined += pairs;
        let inv = map.rotation.inverse();
        for (i, name) in ["cloth", "lining"].into_iter().enumerate() {
            let a = frame(&linked, name);
            let b = frame(&plain, name);
            assert_eq!(
                a.side,
                Some(if i == 0 || at.x < 0. {
                    Side::A
                } else {
                    Side::B
                })
            );
            for (&x, &y) in a.current.iter().zip(&b.current) {
                let here = if i == 0 {
                    x
                } else {
                    inv * (x - map.translation - drive * time)
                };
                error = error.max(here.distance(y));
            }
            let m = linked
                .world()
                .get::<crate::cloth::Measurement>(who(&linked, name))
                .unwrap();
            measured[i] += if i == 0 {
                m.surface_impulse
            } else {
                inv * m.surface_impulse
            };
        }
        if let Some(start) = measurement(&linked).first_contact {
            first.get_or_insert(tick as f32 / hz as f32 + start);
        }
        hits[0] += measurement(&linked).normal_impulse;
        hits[1] += measurement(&plain).normal_impulse;
        let delivered = linked
            .world_mut()
            .non_send_mut::<Engine>()
            .contacts
            .deliver(u64::MAX);
        for event in delivered {
            use blockloom_core::physics::ContactPhase;
            if event.phase == ContactPhase::Exit {
                continue;
            }
            let a = event.seen_by("cloth").unwrap().payload.unwrap();
            let b = event.seen_by("lining").unwrap().payload.unwrap();
            assert!(!a.points.is_empty() && a.points.len() == b.points.len());
            assert_eq!(a.other_frame_3d.is_some(), at.x > 0.);
            let v = Vec3::from(a.relative_velocity);
            let normal = Vec3::from(a.normal);
            assert!(normal.length() > 0.99 && normal.is_finite());
            assert!(normal.distance(-(inv * Vec3::from(b.normal))) < 1e-5);
            assert!(v.distance(-(inv * Vec3::from(b.relative_velocity))) < 1e-5);
            if heard == 0 {
                assert!(matches!(event.phase, ContactPhase::Enter));
                assert!(v.distance(Vec3::Z * SPEED_IN) < 1e-4, "relative {v}");
                assert!(normal.dot(Vec3::NEG_Z) > 0.99, "normal {normal}");
                let t = first.unwrap() + 1. / hz as f32;
                let p = Vec3::from(a.points[0].point);
                let q = Vec3::from(b.points[0].point);
                assert!(
                    q.distance(map.transform_point(p) + drive * t) < 1e-4,
                    "{p} -> {q}, contact {t}"
                );
                assert!((p.z + 0.005).abs() < 1e-4);
            }
            assert!((a.impulse - measurement(&linked).normal_impulse).abs() < 1e-5);
            heard += 1;
        }
        let set = physical(&mut linked);
        assert_eq!(set.soft_bodies.len(), 2);
        let mut sums = [Vec3::ZERO; 2];
        for (_, s) in set.soft_bodies.iter() {
            assert_eq!(s.meshes().count(), 2);
            if s.num_particles() == 36 {
                sums[1] = inv * (momentum(s) - drive * s.mass()) - Vec3::Z * SPEED_IN * s.mass();
            } else {
                sums[0] = momentum(s);
            }
        }
        balance = balance.max((sums[0] + sums[1]).length());
        for i in 0..2 {
            balance = balance.max(measured[i].distance(sums[i]));
        }
    }
    eprintln!(
        "lining {hz} Hz, at {at}, drift {drive}: peak {error} m, balance {balance} N s, impulses {hits:?}, {joined} ticks joined, first {first:?}"
    );
    assert!(joined > 0 && heard >= joined);
    assert!((first.unwrap() * SPEED_IN - (GAP - 0.01)).abs() < 0.0001);
    assert!(error < 0.001 && balance < 1e-4);
    assert!(hits[1] > 0.001 && (hits[0] - hits[1]).abs() < 0.02 * hits[1]);
}

#[test]
fn both_contact_images_of_two_sheets_produce_one_reaction() {
    check(60, LEFT, Vec3::ZERO);
}

#[test]
fn layers_bound_in_opposite_rooms_exchange_equal_and_opposite_impulses() {
    for hz in [30, 60, 120] {
        check(hz, RIGHT, Vec3::ZERO);
        check(hz, RIGHT, Vec3::new(-0.12, 0.05, 0.08));
    }
}

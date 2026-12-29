//! Slide the load across the seam while the original material triangles are in contact.
use super::*;
use blockloom_core::physics::ContactPhase;

#[test]
fn a_loaded_probe_changes_charts_without_a_second_enter() {
    let spec = DeformableSurface::default();
    let start = Vec3::new(0.168, -0.275, -0.13);
    let (mut flat, _) = scene(&spec, 60, -9.81, None, start);
    let (mut linked, map) = scene(&spec, 60, -9.81, Some(37.), start);
    let mut phases = [Vec::new(), Vec::new()];
    let mut far = true;
    let mut peak = 0_f32;
    let mut penetration = 0_f32;
    let mut impulses = [0_f32; 2];
    let mut hands = 0;
    let mut continuous = 0;
    for tick in 0..180 {
        let t = tick as f32;
        let x = start.x - 0.003 * (t - 40.).clamp(0., 100.);
        let point = Vec3::new(
            x,
            start.y,
            start.z + 0.098 * t.min(179. - t).clamp(0., 24.) / 24.,
        );
        flat.world_mut().resource_mut::<Target>().0 = point;
        linked.world_mut().resource_mut::<Target>().0 = if far {
            map.transform_point(point)
        } else {
            point
        };
        advance(&mut flat);
        advance(&mut linked);
        let carrier = who(&linked, "ball");
        if let Some(cut) = linked
            .world()
            .resource::<Doorways3>()
            .receipts
            .get(&carrier)
        {
            assert!(far && cut.side == Side::B);
            far = false;
            hands += 1;
        }
        let result = pose(&linked, "ball").translation;
        let unfolded = if far {
            map.rotation.inverse() * (result - map.translation)
        } else {
            result
        };
        assert!(
            point.distance(unfolded) < 1e-5,
            "tick {tick}, {point} vs {unfolded}"
        );
        let a = frame(&flat, "cloth");
        let b = frame(&linked, "cloth");
        for (p, q) in a.current.iter().zip(&b.current) {
            peak = peak.max(p.distance(*q));
        }
        penetration = penetration.max(sphere_depth(&spec.triangles(), &b.current, point, RADIUS));
        for (i, app) in [&mut flat, &mut linked].into_iter().enumerate() {
            let j = measurement(app).normal_impulse;
            impulses[i] += j;
            let mut engine = app.world_mut().non_send_mut::<Engine>();
            let pairs = engine.contacts.pairs_between("ball", "cloth");
            assert!(pairs <= 1);
            if (93..=99).contains(&tick) && pairs == 1 {
                continuous += 1;
            }
            for event in engine.contacts.deliver(u64::MAX) {
                phases[i].push((tick, event.phase));
                if event.phase == ContactPhase::Stay && (30..=146).contains(&tick) {
                    let load = event.seen_by("ball").unwrap().payload.unwrap();
                    let canvas = event.seen_by("cloth").unwrap().payload.unwrap();
                    assert_eq!(load.points.len(), canvas.points.len());
                    assert!(
                        !load.points.is_empty(),
                        "no witnesses at tick {tick} in scene {i}"
                    );
                    if i == 1 && (tick < 92 || tick > 100) {
                        assert_eq!(load.other_frame_3d.is_some(), far);
                    }
                    if load.other_frame_3d.is_some() {
                        for (p, q) in load.points.iter().zip(&canvas.points) {
                            assert!(
                                map.transform_point(q.point.into()).distance(p.point.into()) < 1e-5
                            );
                        }
                    }
                }
            }
        }
    }
    assert_eq!(
        phases[0], phases[1],
        "collision events differ from the unfolded run"
    );
    let edges = phases.map(|p| {
        p.into_iter()
            .filter(|(_, phase)| *phase != ContactPhase::Stay)
            .collect::<Vec<_>>()
    });
    eprintln!(
        "press over seam: peak {peak} m, penetration {penetration} m, impulses {impulses:?} N s, active samples {continuous}, edges {edges:?}"
    );
    assert_eq!(hands, 1);
    assert_eq!(continuous, 14);
    assert_eq!(edges[0], edges[1]);
    // Withdrawal can cause a second real touch in both rooms. Keep that event.
    assert_eq!(edges[0].first().unwrap().1, ContactPhase::Enter);
    assert_eq!(edges[0].last().unwrap().1, ContactPhase::Exit);
    assert!(edges[0][0].0 < 24 && edges[0][1].0 >= 155);
    assert!(peak < 0.001 && penetration < 0.001);
    assert!(impulses[0] > 0.005 && (impulses[1] - impulses[0]).abs() < 0.02 * impulses[0]);
}

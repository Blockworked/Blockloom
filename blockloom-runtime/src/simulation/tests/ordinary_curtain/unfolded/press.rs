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
                    if i == 1 && !(92..=100).contains(&tick) {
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

#[test]
fn a_moving_cut_passes_twice_through_one_stationary_loaded_contact() {
    use crate::controller::KinematicPath;
    use blockloom_core::tilemap::PortalMotion;
    #[derive(Resource)]
    struct Samples(Vec<(f32, Vec3)>);
    fn apply(mut commands: Commands, engine: NonSend<Engine>, cuts: Res<Samples>) {
        commands
            .entity(engine.entities["ball"])
            .insert(KinematicPath(cuts.0.clone()));
    }

    let spec = DeformableSurface::default();
    let start = Vec3::new(0.101, -0.275, -0.13);
    let yaw = 37_f32;
    // Both lips move in the same unfolded frame. Only the cut should move.
    let rotation = Quat::from_rotation_y((yaw - 90.).to_radians());
    let v = Vec3::X * 0.16;
    let spin = Vec3::X * 11.;
    let motion = PortalMotion {
        velocity: v.to_array(),
        to_velocity: (rotation * v).to_array(),
        angular_velocity: spin.to_array(),
        to_angular_velocity: (rotation * spin).to_array(),
        period: 6.,
    };
    for hz in [30, 60, 120] {
        let (mut flat, _) = scene(&spec, hz, -9.81, None, start);
        let (mut linked, map) = scene_with_motion(&spec, hz, -9.81, Some(yaw), start, Some(motion));
        // A second unfolded control replays the ball on exactly the accepted time grid.
        let (mut matched, _) = scene(&spec, hz, -9.81, None, start);
        matched.add_systems(
            FixedUpdate,
            apply
                .after(crate::world::SimulationSet)
                .before(crate::doorways3::sync),
        );
        let mut prev = start;
        let mut crossings = Vec::new();
        let mut matched_drift = 0f32;
        let mut steps = [0; 3];
        let mut far = true;
        let mut peak = 0_f32;
        let mut depth = 0_f32;
        let mut stretch = 0_f32;
        let mut impulses = [0_f32; 3];
        let mut work = 0_f32;
        let mut histories = [Vec::new(), Vec::new(), Vec::new()];
        let mut original = None;
        let faces = spec.triangles();
        for tick in 0..3 * hz {
            let t = tick as f32 / hz as f32;
            let point = start + Vec3::Z * (0.098 * t.min(3. - t).clamp(0., 0.4) / 0.4);
            flat.world_mut().resource_mut::<Target>().0 = point;
            linked.world_mut().resource_mut::<Target>().0 = if far {
                map.transform_point(point)
            } else {
                point
            };
            advance(&mut flat);
            advance(&mut linked);
            let mut times = Vec::new();
            let mut elapsed = 0.;
            let intervals = &linked.world().resource::<Doorways3>().accepted_intervals;
            let (_, cuts) = intervals.split_last().unwrap();
            for &dt in cuts {
                elapsed += dt;
                let f = elapsed * hz as f32;
                times.push((f, prev.lerp(point, f)));
            }
            matched.insert_resource(Samples(times));
            matched.world_mut().resource_mut::<Target>().0 = point;
            advance(&mut matched);
            prev = point;
            let carrier = who(&linked, "ball");
            if let Some(cut) = linked
                .world()
                .resource::<Doorways3>()
                .receipts
                .get(&carrier)
            {
                assert_eq!(cut.side, if far { Side::B } else { Side::A });
                far = !far;
                crossings.push(tick);
            }
            let result = pose(&linked, "ball").translation;
            let want = if far {
                map.transform_point(point)
            } else {
                point
            };
            assert!(result.distance(want) < 1e-5, "at {t}: {result} vs {want}");
            let a = frame(&flat, "cloth");
            let b = frame(&linked, "cloth");
            for (p, q) in a.current.iter().zip(&b.current) {
                peak = peak.max(p.distance(*q));
            }
            depth = depth.max(sphere_depth(&faces, &b.current, point, RADIUS));
            stretch = stretch.max((strain(&spec, &a.current) - strain(&spec, &b.current)).abs());
            let m = measurement(&linked);
            work += m.transport_work.abs() + m.frame_work.abs();
            let set = physical(&mut linked);
            let (handle, body) = set.soft_bodies.iter().next().unwrap();
            assert_eq!(handle, *original.get_or_insert(handle));
            assert_eq!(body.boundary(), faces);
            assert_eq!(body.meshes().count(), 2);
            for (p, q) in frame(&matched, "cloth")
                .current
                .iter()
                .zip(&frame(&linked, "cloth").current)
            {
                matched_drift = matched_drift.max(p.distance(*q));
            }
            for (i, app) in [&mut flat, &mut linked, &mut matched]
                .into_iter()
                .enumerate()
            {
                let value = measurement(app);
                steps[i] += value.segments;
                impulses[i] += value.normal_impulse;
                let mut engine = app.world_mut().non_send_mut::<Engine>();
                let pairs = engine.contacts.pairs_between("ball", "cloth");
                assert!(pairs <= 1);
                if (0.5..2.5).contains(&t) {
                    assert_eq!(pairs, 1, "at {t}, scene {i}");
                }
                for e in engine.contacts.deliver(u64::MAX) {
                    histories[i].push((tick, e.phase));
                }
            }
        }
        eprintln!(
            "moving cut {hz} Hz crossings {crossings:?}, drift {peak} m, penetration {depth} m, strain {stretch}, impulses {impulses:?} N s, work {work} J"
        );
        assert_eq!(
            crossings,
            [0.101 / 0.16, 3. - 0.101 / 0.16].map(|t| (t * hz as f32).floor() as u32)
        );
        let edges = histories[0]
            .iter()
            .filter(|(_, p)| *p != ContactPhase::Stay)
            .collect::<Vec<_>>();
        eprintln!("intervals {steps:?}, matched drift {matched_drift} m, edges {edges:?}");
        assert_eq!(
            edges.len(),
            4,
            "two distinct contacts during push and withdrawal"
        );
        assert_eq!(histories[0], histories[1], "{hz} Hz, independent clock");
        assert_eq!(histories[1], histories[2], "{hz} Hz, matched clock");
        assert_eq!(steps[1], steps[0] + 2, "one cut per ball transfer");
        assert_eq!(steps[1], steps[2]);
        assert!(peak < 0.001 && matched_drift < 0.0001 && depth < 0.001);
        assert!(stretch < 0.01 && work < 0.0001);
        assert!(impulses[0] > 0.005);
        for reference in [impulses[0], impulses[2]] {
            assert!((reference - impulses[1]).abs() < 0.02 * reference);
        }
    }
}

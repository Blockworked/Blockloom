use super::*;

const SOURCE: Vec3 = Vec3::new(-2., 2., 0.);
const EAR: Vec3 = Vec3::new(2., 2., 0.);

fn blocker(id: u64, center: Vec3, half: Vec3) -> Obstacle {
    Obstacle {
        id,
        center,
        rotation: Quat::IDENTITY,
        half,
        material: None,
    }
}

fn panel(id: u64, center: Vec3, half: Vec3, absorption: [f32; 3]) -> Obstacle {
    Obstacle {
        material: Some(Material { absorption }),
        ..blocker(id, center, half)
    }
}

fn floor() -> Obstacle {
    panel(1, Vec3::NEG_Y * 0.125, Vec3::new(3., 0.125, 3.), [0.64; 3])
}

fn ceiling() -> Obstacle {
    Obstacle {
        id: 2,
        center: Vec3::Y * 4.125,
        ..floor()
    }
}

fn snapshot(obstacles: &[Obstacle]) -> Snapshot<'_> {
    Snapshot {
        revision: 13,
        covered: true,
        obstacles,
    }
}

fn paths(obstacles: &[Obstacle], mode: Mode) -> Paths {
    solve(snapshot(obstacles), SOURCE, EAR, mode).unwrap()
}

fn ordered(paths: &Paths, a: u64, b: u64) -> Option<&Arrival> {
    paths
        .reflected
        .iter()
        .find(|path| path.bounces.map(|p| p.map_or(0, |hit| hit.obstacle)) == [a, b])
}

#[test]
fn pilot_uses_excess_time_and_the_last_leg() {
    let pilot = paths(&[floor()], Mode::Pilot);
    let direct = pilot.direct.unwrap();
    assert_eq!(pilot.rays, 3);
    assert_eq!(direct.key(), 1);
    assert_eq!(direct.delay_seconds, 0.);
    assert_eq!(direct.direction, Vec3::NEG_X);
    let tap = pilot.reflected[0];
    assert_eq!(tap.bounces[0].unwrap().point, DVec3::ZERO);
    assert_eq!(tap.distance, 32_f32.sqrt());
    assert!((tap.delay_seconds - 0.004830479).abs() < 1e-8);
    assert!((tap.gain() * tap.response[0] - 0.5245753).abs() < 1e-6);
    assert!(tap.direction.abs_diff_eq((-EAR).normalize(), 1e-6));

    let timed = paths(&[floor()], Mode::Full);
    let onset = timed.direct.unwrap().delay_seconds;
    assert_eq!(onset, 4. / SOUND_SPEED);
    assert!((timed.reflected[0].delay_seconds - onset - tap.delay_seconds).abs() < 1e-8);
}

#[test]
fn direct_is_required_for_pilot_only_and_each_reflected_leg_must_clear() {
    let wall = |x, y| blocker(3, Vec3::new(x, y, 0.), Vec3::splat(0.01));
    let shut = [floor(), wall(0., 2.)];
    let pilot = paths(&shut, Mode::Pilot);
    assert_eq!(pilot.rays, 1);
    assert!(pilot.direct.is_none() && pilot.reflected.is_empty());
    let full = paths(&shut, Mode::Full);
    assert!(full.direct.is_none() && full.reflected.len() == 1);
    for x in [-1., 1.] {
        let hit = [floor(), wall(x, 1.)];
        for mode in [Mode::Pilot, Mode::Full] {
            let result = paths(&hit, mode);
            assert!(result.direct.is_some() && result.reflected.is_empty());
        }
    }
    // A distinct surface less than 5 cm away must still intercept the path.
    assert!(
        paths(&[floor(), wall(-1.98, 1.98)], Mode::Pilot)
            .reflected
            .is_empty()
    );
    assert!(paths(&[wall(-1.98, 2.)], Mode::Full).direct.is_none());
}

#[test]
fn a_pair_of_equal_time_orders_survives_unless_one_of_its_three_legs_is_blocked() {
    let open = paths(&[floor(), ceiling()], Mode::Full);
    assert_eq!(open, paths(&[ceiling(), floor()], Mode::Full));
    assert_eq!(open.reflected.len(), 4);
    let up = ordered(&open, 1, 2).unwrap();
    let down = ordered(&open, 2, 1).unwrap();
    assert_eq!(up.delay_seconds, down.delay_seconds);
    assert_ne!(up.key(), down.key());
    assert!(up.direction.y > 0. && down.direction.y < 0.);
    assert_eq!(up.distance, 80_f32.sqrt());
    for (x, y) in [(-1.5, 1.), (0., 2.), (1.5, 3.)] {
        let screen = blocker(3, Vec3::new(x, y, 0.), Vec3::splat(0.01));
        let result = paths(&[floor(), ceiling(), screen], Mode::Full);
        assert!(ordered(&result, 1, 2).is_none());
        assert_eq!(ordered(&result, 2, 1).is_some(), x != 0.);
    }
}

#[test]
fn ordered_hits_match_the_finite_parallel_wall_oracle() {
    // Unfold the vertical run. Allocate horizontal displacement in proportion
    // to the vertical distances, independently of the image intersections.
    for sx in -3..=3 {
        for ex in -3..=3 {
            for sy in 1..=3 {
                for ey in 1..=3 {
                    if (sx, sy) == (ex, ey) {
                        continue;
                    }
                    let s = Vec3::new(sx as f32, sy as f32, 0.);
                    let e = Vec3::new(ex as f32, ey as f32, 0.);
                    let run = f64::from(sy + 8 - ey);
                    let x = |y| f64::from(sx) + y * f64::from(ex - sx) / run;
                    let a = DVec3::new(x(f64::from(sy)), 0., 0.);
                    let b = DVec3::new(x(f64::from(sy + 4)), 4., 0.);
                    for width in [1.5, 3.5, 6.] {
                        let walls = [floor(), ceiling()].map(|mut o| {
                            o.half.x = width;
                            o
                        });
                        let solved = solve(snapshot(&walls), s, e, Mode::Full).unwrap();
                        let path = ordered(&solved, 1, 2);
                        let fits = a.x.abs().max(b.x.abs()) < f64::from(width) - EPS;
                        assert_eq!(path.is_some(), fits, "{s:?} {e:?} {width}");
                        if let Some(path) = path {
                            let [p, q] = path.bounces.map(|hit| hit.unwrap().point);
                            assert!(p.abs_diff_eq(a, 1e-10));
                            assert!(q.abs_diff_eq(b, 1e-10));
                            assert_eq!(path.distance, run.hypot(f64::from(ex - sx)) as f32);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn oblique_corner_is_reciprocal_and_preserves_its_owner_under_a_rigid_change_of_frame() {
    let s = Vec3::new(1., 3., 1.);
    let e = Vec3::new(3., 1., -1.);
    let sides = [
        panel(7, Vec3::NEG_X * 0.125, Vec3::new(0.125, 4., 4.), [0.; 3]),
        floor(),
    ];
    let solve_pair = |sides: &[Obstacle], s, e, a, b| {
        let result = solve(snapshot(sides), s, e, Mode::Full).unwrap();
        *ordered(&result, a, b).unwrap()
    };
    let forward = solve_pair(&sides, s, e, 7, 1);
    let back = solve_pair(&sides, e, s, 1, 7);
    let [p, q] = forward.bounces;
    assert_eq!(back.bounces, [q, p]);
    assert_eq!(p.unwrap().point, DVec3::new(0., 2., 0.5));
    assert_eq!(q.unwrap().point, DVec3::new(2., 0., -0.5));
    let frame = Frame3 {
        rotation: Mat3::from_axis_angle(Vec3::ONE.normalize(), 0.77),
        translation: Vec3::new(12., 7., 3.),
    };
    let moved = sides.map(|o| o.in_frame(frame).unwrap());
    let rotated = solve_pair(&moved, frame.point(s), frame.point(e), 7, 1);
    assert_eq!(rotated.key(), forward.key());
    assert!((rotated.distance - forward.distance).abs() < 1e-5);
    assert!(
        rotated
            .direction
            .abs_diff_eq(frame.rotation * forward.direction, 1e-5)
    );
}

#[test]
fn absorption_is_energy_loss_per_bounce_and_never_changes_direct() {
    let mut top = ceiling();
    top.material = Some(Material {
        absorption: [0., 0.75, 1.],
    });
    let result = paths(&[floor(), top], Mode::Full);
    assert_eq!(result.direct.unwrap().response, [1.; 3]);
    assert_eq!(ordered(&result, 2, 0).unwrap().response, [1., 0.5, 0.]);
    let twice = ordered(&result, 1, 2).unwrap();
    assert!(Vec3::from(twice.response).abs_diff_eq(Vec3::new(0.6, 0.3, 0.), 1e-6));
    let best = paths(&[floor(), top], Mode::Pilot);
    assert_eq!(best.reflected.len(), 1);
    assert!(ordered(&best, 2, 0).is_some());
    top.material = Some(Material {
        absorption: [1.; 3],
    });
    assert!(paths(&[top], Mode::Full).reflected.is_empty());
}

#[test]
fn an_opening_is_measured_against_this_frames_moving_geometry() {
    let jamb = |id, z| blocker(id, Vec3::new(0., 2., z), Vec3::new(0.1, 2., 0.5));
    let gate = blocker(3, Vec3::ZERO, Vec3::new(0.5, 1., 0.01));
    let placed = |yaw| {
        gate.in_frame(Frame3 {
            rotation: Mat3::from_rotation_y(yaw),
            translation: Vec3::new(0., 2., 0.04),
        })
        .unwrap()
    };
    let mut walls = [jamb(1, -0.5625), jamb(2, 0.5625), placed(0.)];
    let open = paths(&walls, Mode::Full);
    assert!(open.direct.is_some());
    assert!(open.is_current(snapshot(&walls), SOURCE, EAR, Mode::Full));
    assert!(!open.is_current(snapshot(&walls), SOURCE, EAR + Vec3::Y, Mode::Full));
    assert!(!open.is_current(snapshot(&walls), SOURCE, EAR, Mode::Pilot));
    walls[2] = placed(std::f32::consts::FRAC_PI_2);
    let closed = Snapshot {
        revision: 14,
        ..snapshot(&walls)
    };
    assert!(!open.is_current(closed, SOURCE, EAR, Mode::Full));
    let blocked = solve(closed, SOURCE, EAR, Mode::Full).unwrap();
    assert!(blocked.direct.is_none());
    walls[2].center += Vec3::Y * 2.;
    let lifted = Snapshot {
        revision: 15,
        ..snapshot(&walls)
    };
    assert!(!blocked.is_current(lifted, SOURCE, EAR, Mode::Full));
    assert!(
        solve(lifted, SOURCE, EAR, Mode::Full)
            .unwrap()
            .direct
            .is_some()
    );
    let lost = Snapshot {
        covered: false,
        ..lifted
    };
    assert_eq!(
        solve(lost, SOURCE, EAR, Mode::Full),
        Err(Unavailable::Incomplete)
    );
}

#[test]
fn no_unqualified_shapes_endpoints_or_materials() {
    let query = |o: Obstacle| solve(snapshot(&[o]), SOURCE, EAR, Mode::Pilot);
    let mut o = floor();
    o.half.x = 0.;
    assert_eq!(query(o), Err(Unavailable::InvalidGeometry));
    o = floor();
    o.rotation = Quat::from_xyzw(0., 1., 0., 1.);
    assert_eq!(query(o), Err(Unavailable::InvalidGeometry));
    for absorption in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
        o = floor();
        o.material = Some(Material {
            absorption: [0., absorption, 0.],
        });
        assert_eq!(query(o), Err(Unavailable::InvalidMaterial));
    }
    for r in [
        Mat3::from_diagonal(Vec3::new(-1., 1., 1.)),
        Mat3::from_diagonal(Vec3::splat(2.)),
        Mat3::from_cols(Vec3::X, Vec3::Y + Vec3::X, Vec3::Z),
    ] {
        let frame = Frame3 {
            rotation: r,
            translation: Vec3::ZERO,
        };
        assert_eq!(floor().in_frame(frame), Err(Unavailable::InvalidFrame));
    }
    let empty = snapshot(&[]);
    for s in [Vec3::NAN, Vec3::INFINITY, Vec3::splat(1e6), EAR] {
        assert_eq!(
            solve(empty, s, EAR, Mode::Full),
            Err(Unavailable::InvalidEndpoint)
        );
    }
    assert_eq!(
        solve(empty, EAR + 45. * Vec3::Z, EAR, Mode::Full),
        Err(Unavailable::OutOfRange)
    );
    assert_eq!(
        query(blocker(4, EAR, Vec3::ONE)),
        Err(Unavailable::InvalidEndpoint)
    );
    assert_eq!(
        query(blocker(4, Vec3::Y, Vec3::ONE)),
        Err(Unavailable::Grazing)
    );
}

#[test]
fn caps_reject_incomplete_geometry_and_choose_a_stable_subset_of_arrivals() {
    let query = |boxes: &[Obstacle]| solve(snapshot(boxes), SOURCE, EAR, Mode::Full);
    assert_eq!(query(&[floor(), floor()]), Err(Unavailable::InvalidId));
    for id in [0, 1 << 29, u64::MAX] {
        assert_eq!(
            query(&[Obstacle { id, ..floor() }]),
            Err(Unavailable::InvalidId)
        );
    }
    assert_eq!(
        query(&[floor(); MAX_REFLECTORS + 1]),
        Err(Unavailable::OverBudget)
    );
    let wall = blocker(55, Vec3::Y, Vec3::ONE);
    assert_eq!(
        query(&[wall; MAX_OBSTACLES + 1]),
        Err(Unavailable::OverBudget)
    );

    let mut walls = [
        floor(),
        ceiling(),
        panel(3, Vec3::Z * 2.125, Vec3::new(3., 4., 0.125), [0.64; 3]),
        panel(4, Vec3::NEG_Z * 2.125, Vec3::new(3., 4., 0.125), [0.64; 3]),
    ];
    let result = query(&walls).unwrap();
    assert!(result.rays > 9);
    assert_eq!(result.reflected.len(), MAX_REFLECTIONS);
    for (i, arrival) in result.reflected.iter().enumerate() {
        assert_eq!(arrival.bounces[0].unwrap().obstacle, 1 + i as u64);
        assert!(arrival.bounces[1].is_none());
    }
    walls.reverse();
    assert_eq!(result, query(&walls).unwrap());
}

#[test]
#[ignore = "run separately to time bounded propagation in an optimized build"]
fn solve_cost() {
    use std::{hint::black_box, time::Instant};
    let mut boxes = vec![floor(), ceiling()];
    for i in 2..MAX_OBSTACLES {
        let mut o = blocker(
            1 + i as u64,
            Vec3::new(4. + i as f32 * 0.1, 1., 2. * i as f32 % 9. - 4.),
            Vec3::splat(0.25),
        );
        if i < MAX_REFLECTORS {
            o.material = floor().material;
        }
        boxes.push(o);
    }
    for count in [2, MAX_OBSTACLES] {
        for mode in [Mode::Pilot, Mode::Full] {
            let mut elapsed = Vec::with_capacity(10_000);
            let mut rays = 0;
            for i in 0..10_100 {
                let ear = EAR + Vec3::Z * ((i % 101) as f32 * 0.01);
                let snapshot = Snapshot {
                    revision: i,
                    ..snapshot(&boxes[..count])
                };
                let start = Instant::now();
                let result = black_box(solve(black_box(snapshot), SOURCE, ear, mode)).unwrap();
                let duration = start.elapsed().as_nanos();
                if i >= 100 {
                    rays += result.rays;
                    elapsed.push(duration);
                }
            }
            elapsed.sort_unstable();
            println!(
                "{mode:?} {count} boxes 10000 solves {rays} rays, ns p50 {} p95 {} p99 {} max {}",
                elapsed[4999], elapsed[9499], elapsed[9899], elapsed[9999]
            );
        }
    }
}

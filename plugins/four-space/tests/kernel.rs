use blockloom_four_space::{contact::*, space::*};
use glam::{DMat4, DVec4 as V};

fn cube(at: V) -> Solid {
    Solid {
        pose: Pose {
            at,
            ..Pose::IDENTITY
        },
        shape: Shape::Box { half: V::splat(2.) },
    }
}

fn body(id: &str, p: V) -> Node {
    Node {
        id: id.into(),
        parent: String::new(),
        local: cube(p).pose,
        shape: cube(p).shape,
        color: "#7C81FF".into(),
        role: Role::Moving,
    }
}

#[test]
fn six_planes_signed_witnesses_composition_and_inverse() {
    for (name, (i, j)) in PLANES
        .into_iter()
        .zip([(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)])
    {
        let axes = V::AXES;
        let r = Turn::new(name, 90., "XY", 0.).unwrap().at(1.);
        for (k, v) in axes.iter().enumerate() {
            assert_eq!(
                r * *v,
                if k == i {
                    axes[j]
                } else if k == j {
                    -axes[i]
                } else {
                    *v
                }
            );
        }
        let p = Pose {
            at: V::new(9., 3., -4., 7.),
            basis: r,
        };
        p.check().unwrap();
        assert_eq!(p.compose(p.inverse()), Pose::IDENTITY);
        assert_eq!(p.inverse().point(p.point(axes[i])), axes[i]);
    }
    assert!(Turn::new("XY", 10., "XZ", 1.).is_err());
    assert!(Turn::new("WX", 10., "YZ", 0.).is_err());
    assert!(Turn::new("ZW", f64::NAN, "YZ", 0.).is_err());
    let a = Turn::new("XW", 180., "YZ", -90.).unwrap();
    let half = a.at(0.5);
    assert!((half * half).abs_diff_eq(a.at(1.), 1e-14));
    assert_eq!(half * V::X, V::W);
    assert!((half * V::Y).abs_diff_eq((V::Y - V::Z).normalize(), 1e-14));
    let b = Turn::new("XY", 90., "XY", 0.).unwrap().at(1.);
    assert_ne!(half * b * V::X, b * half * V::X);
}

#[test]
fn accumulated_drift_is_bounded_and_bad_frames_are_refused() {
    let mut pose = Pose::IDENTITY;
    let r = Turn::new("YW", 0.11, "XZ", -0.37).unwrap().at(1.);
    for _ in 0..36000 {
        pose.basis = r * pose.basis;
    }
    pose.check().unwrap();
    assert!(pose.basis.abs_diff_eq(DMat4::IDENTITY, 1e-11));
    for w in [-1., 0., 0.5, 2., f64::NAN] {
        pose.basis = DMat4::from_diagonal(V::new(1., 1., 1., w));
        assert!(pose.check().is_err());
    }
    pose = Pose::IDENTITY;
    pose.basis.x_axis.y = 0.01;
    assert!(pose.check().is_err());
}

#[test]
fn hierarchy_reparents_without_moving_and_refuses_cycles() {
    let mut s = Space::default();
    let mut a = body("A", 5. * V::Y);
    a.local.basis = Turn::new("XW", 90., "YZ", 90.).unwrap().at(1.);
    let mut b = body("B", 10. * V::X);
    b.parent = "A".into();
    s.nodes = vec![b, a];
    let world = s.leaves().unwrap()[0].solid.pose;
    assert_eq!(world.at, 5. * V::Y + 10. * V::W);
    assert_eq!(world.basis * V::Y, V::Z);
    let detached = s
        .edited("parent", &serde_json::json!({"object":"B","parent":""}))
        .unwrap();
    assert_eq!(detached.nodes[0].local, world);
    s.nodes[1].parent = "B".into();
    assert!(s.leaves().is_err());
    s.nodes[1].parent.clear();
    s.nodes.push(s.nodes[0].clone());
    assert!(s.leaves().is_err());
}

#[test]
fn same_instant_not_independent_windows_and_both_bodies_move() {
    let a = cube(V::ZERO);
    let b = cube(10. * V::X + 40. * V::W);
    assert_eq!(sweep(a, 50. * V::X, b, -50. * V::W), Sweep::Clear);
    assert_eq!(sweep(a, 50. * V::X, b, -200. * V::W), Sweep::Interior);
    assert_eq!(
        sweep(a, 12. * V::X, cube(10. * V::X + 4. * V::W), V::ZERO),
        Sweep::Touch
    );
    assert_eq!(
        sweep(a, 12. * V::X, cube(10. * V::X + 5. * V::W), V::ZERO),
        Sweep::Clear
    );
    assert_eq!(
        sweep(
            a,
            10. * (V::X + V::W),
            cube(2. * V::X + 10. * V::W),
            V::ZERO
        ),
        Sweep::Touch
    );
    let mut s = Space {
        nodes: vec![body("A", V::ZERO), body("B", 20. * V::W)],
        ..Default::default()
    };
    let before = s.clone();
    let both = |d| {
        [
            ("A".into(), Motion::slide(15. * V::W)),
            ("B".into(), Motion::slide(d * V::W)),
        ]
    };
    assert!(
        s.attempt(&both(-15.), false, true)
            .unwrap()
            .unwrap()
            .kind
            .blocks()
    );
    assert_eq!(s, before);
    assert_eq!(s.attempt(&both(15.), false, true).unwrap(), None);
    assert_eq!(s.nodes[1].local.at, 35. * V::W);
}

// With rates dividing 12, changes in membership occur at multiples of
// 1/12. Sample all endpoints and open pieces using scaled integers.
#[test]
fn independent_partition_oracle_matches_12000_sweeps() {
    let mut seed = 994u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed >> 8
    };
    for _ in 0..12000 {
        let gap: [i32; 4] = std::array::from_fn(|_| (next() % 21) as i32 - 10);
        let d: [i32; 4] =
            std::array::from_fn(|_| [-12, -6, -4, -3, -2, 0, 1, 3, 4, 6, 12][next() as usize % 11]);
        let min = (0..=24)
            .map(|t| {
                (0..4)
                    .map(|i| (24 * gap[i] - d[i] * t).abs())
                    .max()
                    .unwrap()
            })
            .min()
            .unwrap();
        let expected = match min.cmp(&96) {
            std::cmp::Ordering::Less => Sweep::Interior,
            std::cmp::Ordering::Greater => Sweep::Clear,
            _ => Sweep::Touch,
        };
        let v = |a: [i32; 4]| V::from_array(a.map(f64::from));
        assert_eq!(sweep(cube(V::ZERO), v(d), cube(v(gap)), V::ZERO), expected);
    }
}

#[test]
fn balls_and_boxes_have_rounded_corners_and_unknown_guard() {
    let mut ball = cube(V::ZERO);
    ball.shape = Shape::Ball { radius: 3. };
    assert_eq!(
        sweep(ball, V::ZERO, cube(V::splat(4.)), V::ZERO),
        Sweep::Clear
    );
    assert_eq!(
        sweep(ball, 500. * V::W, cube(200. * V::W), V::ZERO),
        Sweep::Interior
    );
    let mut b = ball;
    b.pose.at = 6. * V::Z;
    assert_eq!(sweep(ball, V::ZERO, b, V::ZERO), Sweep::Unknown);
    b.pose.at += 0.1 * V::Z;
    assert_eq!(sweep(ball, V::ZERO, b, V::ZERO), Sweep::Clear);
}

#[test]
fn endpoints_do_not_certify_a_turn_in_a_narrow_mouth() {
    let mut key = body("Key", V::ZERO);
    key.shape = Shape::Box {
        half: V::splat(15.),
    };
    let mut wall = body("Lip", 22. * V::W);
    wall.role = Role::Fixed;
    wall.shape = Shape::Box {
        half: V::new(100., 100., 100., 2.),
    };
    let mut s = Space {
        nodes: vec![key, wall],
        ..Default::default()
    };
    let test = |angle| {
        [(
            "Key".to_string(),
            Motion {
                shift: V::ZERO,
                turn: Some(Turn::new("YW", angle, "XZ", angle).unwrap()),
                local: true,
            },
        )]
    };
    let before = s.clone();
    for angle in [90., 360., -720.] {
        assert!(
            s.attempt(&test(angle), false, true)
                .unwrap()
                .unwrap()
                .kind
                .blocks()
        );
        assert_eq!(s, before);
    }
    s.nodes[1].local.at = 26. * V::W;
    assert_eq!(s.attempt(&test(360.), false, true).unwrap(), None);
}

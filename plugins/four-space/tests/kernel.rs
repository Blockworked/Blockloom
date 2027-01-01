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
        surface: Surface::default(),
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
    assert_eq!(sweep(ball, V::ZERO, b, V::ZERO), Sweep::Touch);
    b.pose.at += 1e-8 * V::Z;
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

#[test]
fn a_mixed_axis_separates_when_all_eight_own_normals_overlap() {
    let mut a = cube(V::ZERO);
    a.shape = Shape::Box {
        half: V::new(1., 3., 2., 6.),
    };
    let mut b = cube(V::new(0., 4., 1., 10.));
    b.shape = Shape::Box {
        half: V::new(3., 1., 5., 1.),
    };
    b.pose.basis = DMat4::from_cols(
        V::ONE,
        V::new(1., -1., 1., -1.),
        V::new(1., 1., -1., -1.),
        V::new(1., -1., -1., 1.),
    ) * 0.5;
    b.pose.check().unwrap();
    let gap = |n: V| b.pose.at.dot(n).abs() - a.support(n) - b.support(n);
    for i in 0..4 {
        assert!(gap(V::AXES[i]) < 0. && gap(b.pose.basis.col(i)) < 0.);
    }
    assert_eq!(gap(V::Y + V::W), 1.);
    assert_eq!(sweep(a, V::ZERO, b, V::ZERO), Sweep::Clear);
    assert_eq!(sweep(a, b.pose.at * 2., b, V::ZERO), Sweep::Interior);
    assert_eq!(sweep(a, V::W, b, V::ZERO), Sweep::Unknown);
}

#[test]
fn straight_point_paths_and_exact_rounded_grazes() {
    let mut ball = cube(V::ZERO);
    ball.shape = Shape::Ball { radius: 5. };
    let corner = cube(V::new(0., 5., 0., 6.));
    assert_eq!(sweep(ball, V::ZERO, corner, V::ZERO), Sweep::Touch);
    assert_eq!(sweep(ball, V::W, corner, V::ZERO), Sweep::Interior);
    for (offset, expected) in [
        (4., Sweep::Interior),
        (5., Sweep::Touch),
        (6., Sweep::Clear),
    ] {
        let start = -100_000. * V::W + offset * V::X;
        let delta = 200_000. * V::W;
        assert_eq!(ball.segment(start, delta).unwrap(), expected);
        let mut other = ball;
        other.pose.at = start + 5. * V::X;
        assert_eq!(sweep(other, delta, ball, V::ZERO), expected);
    }
    let b = cube(V::ZERO);
    assert_eq!(b.segment(2. * V::X, V::W).unwrap(), Sweep::Touch);
    assert_eq!(
        b.segment(10. * V::X, -10. * V::X + 10. * V::W).unwrap(),
        Sweep::Clear
    );
    assert!(b.segment(V::W, 100_000. * V::W).is_err());
    assert!(b.segment(V::NAN, V::ZERO).is_err());
    assert_eq!(sweep(b, V::NAN, b, V::ZERO), Sweep::Unknown);
}

#[test]
fn relative_ball_sweeps_match_geometric_closest_point() {
    let mut a = cube(V::ZERO);
    let mut b = a;
    a.shape = Shape::Ball { radius: 3. };
    b.shape = Shape::Ball { radius: 2. };
    let mut next = 328821_u64;
    let mut vector = || {
        V::from_array(std::array::from_fn(|_| {
            next = next.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((next >> 32) % 17) as f64 - 8.
        }))
    };
    for _ in 0..8000 {
        let (start, da, db) = (vector(), vector(), vector());
        a.pose.at = start;
        let d = da - db;
        let t = (-start.dot(d) / d.length_squared().max(1.)).clamp(0., 1.);
        let dist = (start + t * d).length_squared();
        let expected = if (dist - 25.).abs() < 1e-10 {
            Sweep::Touch
        } else if dist > 25. {
            Sweep::Clear
        } else {
            Sweep::Interior
        };
        assert_eq!(sweep(a, da, b, db), expected);
        assert_eq!(sweep(b, db, a, da), expected);
    }
}

#[test]
fn selected_alias_cannot_bypass_a_sweep() {
    let mut s = Space {
        nodes: vec![body("A", V::ZERO), body("B", 20. * V::W)],
        selected: "B".into(),
        ..Space::default()
    };
    let initial = s.clone();
    let hit = s
        .attempt(&[(String::new(), Motion::slide(-40. * V::W))], false, true)
        .unwrap()
        .unwrap();
    assert_eq!(hit.kind, Sweep::Interior);
    assert_eq!(s, initial);
}

#[test]
fn a_rotated_parent_and_a_translating_obstacle_hit_the_child_mid_turn() {
    let mut root = body("Tool", V::ZERO);
    root.local.basis = Turn::new("XZ", 90., "YW", 0.).unwrap().at(1.);
    let mut tip = body("Tip", 120. * V::X);
    tip.parent = root.id.clone();
    let gate = body("Gate", 120. * V::Y + 1000. * V::Z + 20. * V::W);
    let mut scene = Space {
        nodes: vec![root, tip, gate],
        ..Default::default()
    };
    let original = scene.clone();
    let turn = Motion {
        local: true,
        turn: Some(Turn::new("XY", 180., "ZW", 0.).unwrap()),
        shift: 40. * V::W,
    };
    let pair = [
        ("Tool".into(), turn),
        ("Gate".into(), Motion::slide(-2000. * V::Z)),
    ];
    for commit in [false, true] {
        let hit = scene.attempt(&pair, false, commit).unwrap().unwrap();
        assert_eq!(hit.kind, Sweep::Interior);
        assert_eq!((hit.moving.as_str(), hit.other.as_str()), ("Tip", "Gate"));
        assert_eq!(scene, original);
    }
}

#[test]
fn invalid_endpoints_and_exhausted_rotation_budget_cannot_authorize_motion() {
    let a = cube((LIMIT - 1.) * V::X);
    let b = cube(V::ZERO);
    assert_eq!(sweep(a, 2. * V::X, b, V::ZERO), Sweep::Unknown);
    assert_eq!(sweep(a, V::ZERO, b, V::splat(f64::NAN)), Sweep::Unknown);
    let mut s = Space::default();
    for i in 0..64 {
        let mut part = body(&format!("Part{i}"), V::Y * (i * 10) as f64);
        if i > 0 {
            part.parent = "Part0".into();
        }
        let mut block = body(&format!("Block{i}"), part.local.at + 5. * V::X);
        block.role = Role::Fixed;
        s.nodes.extend([part, block]);
    }
    let before = s.clone();
    // The X gap stays open. The general bound needs more than 4096
    // intervals to certify all 64 by 64 leaf pairs, so fail closed.
    let turn = Motion {
        shift: V::ZERO,
        turn: Some(Turn::new("YW", 90., "XZ", 0.).unwrap()),
        local: false,
    };
    let hit = s
        .attempt(&[("Part0".into(), turn)], false, true)
        .unwrap()
        .unwrap();
    assert_eq!(hit.kind, Sweep::Unknown);
    assert_eq!(s, before);
    let result = s
        .attempt(&[("Part0".into(), Motion::slide(V::W))], false, true)
        .unwrap();
    assert_eq!(result, None);
    assert!(
        s.leaves()
            .unwrap()
            .iter()
            .filter(|l| l.root.id == "Part0")
            .all(|l| l.solid.pose.at.w == 1.)
    );
}

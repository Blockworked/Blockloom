use super::*;

#[test]
fn ray_legs_report_total_distance_and_ignore_proxy_and_hidden_wall() {
    let mut p = rooms(RoomFace::Back);
    p.add_actor(cuboid("wall", [20., 0., 2.], [1.; 3], BodyKind::Static));
    p.add_actor(cuboid("hidden", [0.75, 0., 0.], [0.5; 3], BodyKind::Static));
    p.add_actor(cuboid("near", [-1., 0., 0.], [0.5; 3], BodyKind::Static));
    let mut app = run(p);
    app.update();
    let ray = |all| QueryRequest::Ray {
        from: [-2., 0., 0.],
        to: [3., 0., 0.],
        all,
    };
    let hits = ask(&mut app, ray(true), default()).hits;
    assert_eq!(
        hits.iter().map(|h| h.actor.as_str()).collect::<Vec<_>>(),
        ["near", "wall"]
    );
    let h = &ask(&mut app, ray(false), QueryFilter::as_actor("near")).hits[0];
    assert_eq!(h.actor, "wall");
    assert!((h.distance - 3.5).abs() < 0.001 && (h.fraction - 0.7).abs() < 0.001);
    assert_eq!(h.point, [20., 0., 1.5]);
    assert!(h.normal[2] < -0.99 && !h.started_inside);
    let q = QueryRequest::Overlap {
        shape: QueryShape::Ball { radius: 0.05 },
        at: [2., 0., 0.],
    };
    assert!(ask(&mut app, q, default()).hits.is_empty());
}

#[test]
fn vault_ray_hits_the_protruding_face_of_one_hall_cube_once() {
    let mut p = rooms(RoomFace::Back);
    p.add_actor(cuboid("cube", [-0.1, 0., 0.], [1.; 3], BodyKind::Dynamic));
    let mut app = run(p);
    app.update();
    for all in [true, false] {
        let ray = QueryRequest::Ray {
            from: [20., 0., 2.],
            to: [20., 0., -2.],
            all,
        };
        let hits = ask(&mut app, ray, default()).hits;
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].actor, "cube");
        assert!((hits[0].distance - 1.6).abs() < 0.001 && hits[0].normal[2] > 0.99);
    }
}

#[test]
fn shape_queries_see_the_same_protrusion_as_a_ray() {
    for (face, normal) in [(RoomFace::Back, Vec3::Z), (RoomFace::Bottom, Vec3::Y)] {
        let mut p = rooms(face);
        p.add_actor(cuboid("cube", [-0.1, 0., 0.], [1.; 3], BodyKind::Dynamic));
        let mut app = run(p);
        app.update();
        let vault = Vec3::X * 20.;
        let from = (vault + normal * 2.).to_array();
        let at = (vault + normal * 0.2).to_array();
        let ball = QueryShape::Ball { radius: 0.1 };
        for query in [
            QueryRequest::Ray {
                from: at,
                to: at,
                all: true,
            },
            QueryRequest::Overlap {
                shape: ball.clone(),
                at,
            },
            QueryRequest::Cast {
                shape: ball.clone(),
                from: at,
                to: at,
            },
            QueryRequest::Closest {
                point: at,
                max_distance: 0.1,
            },
        ] {
            let hits = ask(&mut app, query.clone(), default()).hits;
            assert_eq!(hits.len(), 1, "{query:?} {hits:?}");
            assert!(hits[0].started_inside && hits[0].actor == "cube");
            assert!(
                ask(&mut app, query, QueryFilter::as_actor("cube"))
                    .hits
                    .is_empty()
            );
        }
        let closest = QueryRequest::Closest {
            point: from,
            max_distance: 2.,
        };
        let hits = ask(&mut app, closest, default()).hits;
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!((hits[0].distance - 1.6).abs() < 0.001);
        assert!(Vec3::from(hits[0].normal).dot(normal) > 0.999);
        for shape in [
            ball.clone(),
            QueryShape::Box {
                half: [0.1; 3],
                rotation: Quat::IDENTITY.to_array(),
            },
            QueryShape::Capsule {
                radius: 0.1,
                half_height: 0.2,
                rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2).to_array(),
            },
        ] {
            let query = QueryRequest::Cast {
                shape,
                from,
                to: at,
            };
            let hits = ask(&mut app, query.clone(), default()).hits;
            assert_eq!(hits.len(), 1, "{query:?} {hits:?}");
            let hit = &hits[0];
            assert_eq!(hit.actor, "cube");
            assert!(
                (hit.distance - 1.5).abs() < 0.001 && (hit.fraction - 1.5 / 1.8).abs() < 0.001,
                "{hit:?}"
            );
            assert!((Vec3::from(hit.point).dot(normal) - 0.4).abs() < 0.001);
            assert!(Vec3::from(hit.normal).dot(normal) > 0.999);
            assert!(
                ask(&mut app, query, QueryFilter::as_actor("cube"))
                    .hits
                    .is_empty()
            );
        }
        let behind = QueryRequest::Overlap {
            shape: ball.clone(),
            at: [0.2, 0., 0.],
        };
        assert!(ask(&mut app, behind, default()).hits.is_empty());
    }
}

#[test]
fn shape_casts_carry_orientation_and_total_distance_through_the_opening() {
    for (face, normal) in [(RoomFace::Back, Vec3::Z), (RoomFace::Bottom, Vec3::Y)] {
        let mut p = rooms(face);
        let vault = Vec3::X * 20.;
        p.add_actor(cuboid(
            "wall",
            (vault + normal * 2.).to_array(),
            [1.; 3],
            BodyKind::Static,
        ));
        p.add_actor(cuboid("hidden", [0.3, 0., 0.], [0.2; 3], BodyKind::Static));
        p.add_actor(cuboid("near", [-1., 0., 0.], [0.2; 3], BodyKind::Static));
        let mut app = run(p);
        app.update();
        let shape = QueryShape::Box {
            half: [0.1, 0.4, 0.15],
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2).to_array(),
        };
        let query = QueryRequest::Cast {
            shape,
            from: [-2., 0., 0.],
            to: [3., 0., 0.],
        };
        let hits = ask(&mut app, query.clone(), default()).hits;
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].actor, "near");
        let hits = ask(&mut app, query, QueryFilter::as_actor("near")).hits;
        assert_eq!(hits.len(), 1, "{hits:?}");
        let hit = &hits[0];
        assert_eq!(hit.actor, "wall");
        assert!(!hit.started_inside);
        assert!(
            (hit.distance - 3.1).abs() < 0.001 && (hit.fraction - 0.62).abs() < 0.001,
            "{hit:?}"
        );
        assert!(Vec3::from(hit.normal).dot(normal) < -0.999);
        assert!((Vec3::from(hit.point).dot(normal) - 1.5).abs() < 0.001);
    }
}

#[test]
fn a_leading_edge_sees_only_the_far_support_inside_the_opening() {
    let mut p = rooms(RoomFace::Back);
    p.add_actor(cuboid(
        "support",
        [20., 0., 0.2],
        [4., 4., 0.2],
        BodyKind::Static,
    ));
    p.add_actor(cuboid("hidden", [0.15, 0., 0.], [0.2; 3], BodyKind::Static));
    let mut app = run(p);
    app.update();
    let ball = QueryShape::Ball { radius: 0.3 };
    let cast = |y, z| QueryRequest::Cast {
        shape: ball.clone(),
        from: [-1., y, z],
        to: [-0.1, y, z],
    };
    let hits = ask(&mut app, cast(0., 0.), default()).hits;
    assert_eq!(hits.len(), 1, "{hits:?}");
    let hit = &hits[0];
    assert_eq!(hit.actor, "support");
    assert!(
        (hit.distance - 0.8).abs() < 0.001 && !hit.started_inside,
        "{hit:?}"
    );
    assert!((hit.point[0] - 0.1).abs() < 0.001 && hit.normal[0] < -0.999);
    for (y, z) in [(0., 1.2), (1.7, 0.)] {
        assert!(ask(&mut app, cast(y, z), default()).hits.is_empty());
    }
    let overlap = QueryRequest::Overlap {
        shape: ball.clone(),
        at: [-0.1, 0., 0.],
    };
    let hits = ask(&mut app, overlap.clone(), default()).hits;
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].actor, "support");
    assert!(
        ask(&mut app, overlap, QueryFilter::as_actor("support"))
            .hits
            .is_empty()
    );
    let closest = QueryRequest::Closest {
        point: [-0.1, 0., 0.],
        max_distance: 0.3,
    };
    assert!(ask(&mut app, closest, default()).hits.is_empty());
}

#[test]
fn a_ball_cast_through_two_openings_uses_the_remaining_distance() {
    let mut p = rooms(RoomFace::Bottom);
    add_loft(&mut p, [20., 1., 0.], 8.);
    p.add_actor(cuboid("wall", [40., 2., 0.], [1.; 3], BodyKind::Static));
    let mut app = run(p);
    app.update();
    let cast = |x| QueryRequest::Cast {
        shape: QueryShape::Ball { radius: 0.2 },
        from: [-2., 0., 0.],
        to: [x, 0., 0.],
    };
    assert!(ask(&mut app, cast(3.2), default()).hits.is_empty());
    let hits = ask(&mut app, cast(4.), default()).hits;
    assert_eq!(hits.len(), 1, "{hits:?}");
    let hit = &hits[0];
    assert_eq!(hit.actor, "wall");
    assert!(
        (hit.distance - 5.3).abs() < 0.001 && (hit.fraction - 5.3 / 6.).abs() < 0.001,
        "{hit:?}"
    );
    assert!((hit.point[1] - 1.5).abs() < 0.001 && hit.normal[1] < -0.999);
}

#[test]
fn a_diagonal_cast_missing_the_opening_cannot_hit_a_distant_wall_through_it() {
    let mut p = rooms(RoomFace::Back);
    p.add_actor(cuboid("wall", [20., 0., 2.], [1.; 3], BodyKind::Static));
    let mut app = run(p);
    app.update();
    // Both paths end at the wall when unfolded. Only one passes through the opening.
    for (z, expected) in [(1.7, 0), (1., 1)] {
        let cast = QueryRequest::Cast {
            shape: QueryShape::Ball { radius: 0.05 },
            from: [-1., 0., z],
            to: [2., 0., 0.1],
        };
        let hits = ask(&mut app, cast, default()).hits;
        assert_eq!(hits.len(), expected, "{z}: {hits:?}");
    }
}

#[test]
fn rays_and_casts_stop_at_the_third_opening() {
    let mut p = rooms(RoomFace::Bottom);
    add_loft(&mut p, [20., 1., 0.], 8.);
    let loft = p.actor_mut("loft").unwrap();
    let mut room = loft.components.room().unwrap().clone();
    room.doorway_3d = RoomDoorway3 {
        to: "attic".into(),
        face: RoomFace::Top,
        to_face: RoomFace::Bottom,
        ..default()
    };
    loft.components.insert(ActorComponent::Room { room });
    let mut attic = cuboid("attic", [60., 4., 0.], [1.; 3], BodyKind::None);
    attic.components.insert(ActorComponent::Room {
        room: RoomSpec {
            size: [8.; 2],
            depth: 8.,
            ..default()
        },
    });
    p.add_actor(attic);
    p.add_actor(cuboid("hidden", [40., 9., 0.], [1.; 3], BodyKind::Static));
    p.add_actor(cuboid("target", [60., 2., 0.], [1.; 3], BodyKind::Static));
    let mut app = run(p);
    app.update();
    let queries = |from, to| {
        [
            QueryRequest::Cast {
                shape: QueryShape::Ball { radius: 0.1 },
                from,
                to,
            },
            QueryRequest::Ray {
                from,
                to,
                all: false,
            },
            QueryRequest::Ray {
                from,
                to,
                all: true,
            },
        ]
    };
    for q in queries([-2., 0., 0.], [13., 0., 0.]) {
        let hits = ask(&mut app, q, default()).hits;
        assert!(hits.is_empty(), "{hits:?}");
    }
    // Starting one room closer leaves enough crossings to reach the attic.
    for q in queries([20., 0.5, 0.], [20., 13., 0.]) {
        let expected = if matches!(q, QueryRequest::Cast { .. }) {
            10.9
        } else {
            11.
        };
        let hits = ask(&mut app, q, default()).hits;
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].actor, "target");
        assert!((hits[0].distance - expected).abs() < 0.001, "{hits:?}");
    }
}

#[test]
fn protruding_triggers_keep_their_identity_and_obey_query_filters() {
    use blockloom_core::physics::query::TriggerPolicy;
    let mut p = rooms(RoomFace::Back);
    p.add_actor(cuboid("zone", [-0.1, 0., 0.], [1.; 3], BodyKind::Dynamic));
    let mut app = run(p);
    let zone = id(&app, "zone");
    app.world_mut().entity_mut(zone).insert(rp::Sensor);
    app.update();

    let ray = |from, to, all| QueryRequest::Ray { from, to, all };
    let point = |at| ray(at, at, true);
    let include = QueryFilter {
        triggers: TriggerPolicy::Include,
        ..default()
    };
    let ignore = QueryFilter {
        triggers: TriggerPolicy::Ignore,
        ..default()
    };
    let local = ask(&mut app, point([-0.2, 0., 0.]), include.clone()).hits;
    assert_eq!(local.len(), 1);
    assert!(local[0].trigger);
    let behind = point([0.2, 0., 0.]);
    assert!(ask(&mut app, behind, include.clone()).hits.is_empty());

    let from = [20., 0., 2.];
    let at = [20., 0., 0.2];
    let shape = QueryShape::Ball { radius: 0.1 };
    let closest = QueryRequest::Closest {
        point: from,
        max_distance: 2.,
    };
    let overlap = QueryRequest::Overlap {
        shape: shape.clone(),
        at,
    };
    let cast = QueryRequest::Cast {
        shape,
        from,
        to: at,
    };
    for (q, expected) in [
        (ray(from, at, false), 1.6),
        (ray(from, [20., 0., -2.], true), 1.6),
        (ray(at, from, false), 0.),
        (point(at), 0.),
        (closest, 1.6),
        (overlap, 0.),
        (cast, 1.5),
    ] {
        let hits = ask(&mut app, q.clone(), include.clone()).hits;
        assert_eq!(hits.len(), 1, "{q:?} {hits:?}");
        let hit = &hits[0];
        assert_eq!(hit.collider, local[0].collider);
        assert!(
            hit.trigger && hit.started_inside == (expected == 0.),
            "{q:?} {hit:?}"
        );
        assert!((hit.distance - expected).abs() < 0.001, "{q:?} {hit:?}");
        assert!(ask(&mut app, q, ignore.clone()).hits.is_empty());
    }
}

#[test]
fn a_tilted_lip_reports_the_same_collider_on_each_side_of_a_transfer() {
    use blockloom_core::tilemap::ContinuousPortal;
    let mut p = rooms(RoomFace::Back);
    let turn = [17_f32, 37., -11.];
    let hall = p.actor_mut("hall").unwrap();
    let mut room = hall.components.room().unwrap().clone();
    room.doorway_3d.continuous = Some(ContinuousPortal {
        to_rotation: turn,
        ..default()
    });
    hall.components.insert(ActorComponent::Room { room });
    p.add_actor(cuboid(
        "cargo",
        [-0.05, 0., 0.],
        [0.5; 3],
        BodyKind::Dynamic,
    ));
    let [x, y, z] = turn.map(f32::to_radians);
    let n = Quat::from_euler(EulerRot::XYZ, x, y, z) * Vec3::Z;
    let centre = Vec3::X * 20.;
    let from = (centre + 1.5 * n).to_array();
    let to = (centre - 1.5 * n).to_array();
    let mut app = run(p);
    let mut collider = None;
    for (step, face) in [0.2, 0.3].into_iter().enumerate() {
        launch(&mut app, "cargo", Vec3::X * (step as f32 * 6.));
        app.update();
        let doors = app.world().resource::<crate::doorways3::Doorways3>();
        assert_eq!(doors.receipts.len(), step);
        assert_eq!(doors.stopped, None);
        for (query, radius) in [
            (
                QueryRequest::Ray {
                    from,
                    to,
                    all: true,
                },
                0.,
            ),
            (
                QueryRequest::Cast {
                    shape: QueryShape::Ball { radius: 0.05 },
                    from,
                    to,
                },
                0.05,
            ),
        ] {
            let result = ask(&mut app, query.clone(), default());
            assert_eq!(result.hits.len(), 1, "{query:?} {result:?}");
            let hit = &result.hits[0];
            assert_eq!(hit.actor, "cargo");
            assert_eq!(
                collider.get_or_insert_with(|| hit.collider.clone()),
                &hit.collider
            );
            assert!(
                (hit.distance - (1.5 - face - radius)).abs() < 0.001,
                "{hit:?}"
            );
            assert!(Vec3::from(hit.normal).dot(n) > 0.999, "{hit:?}");
            assert!(
                Vec3::from(hit.point).distance(centre + n * face) < 0.001,
                "{hit:?}"
            );
            assert!(
                ask(&mut app, query, QueryFilter::as_actor("cargo"))
                    .hits
                    .is_empty()
            );
        }
    }
}

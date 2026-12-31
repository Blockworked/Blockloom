// Check the actual packed vertex streams, independent of the slicer's topology.
use blockloom_four_space::{Domain, space::*, view::*};
use blockloom_plugin_api::mesh::{MeshBlend, MeshSubmission, MeshUvs};
use glam::{DMat4, DVec3 as P, DVec4 as V};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

fn object(name: &str, shape: Shape, at: V) -> Node {
    Node {
        id: name.into(),
        parent: String::new(),
        shape,
        local: Pose {
            at,
            ..Pose::IDENTITY
        },
        role: Role::Fixed,
        color: "#44BBAA".into(),
        surface: Surface::default(),
    }
}
fn start(scene: &Space) -> Value {
    json!({"mode":"ThreeD","records":[{"actor":"Station","schema_version":1,
        "payload":{"scene":scene,"textures":scene.textures}}]})
}

fn submit(s: Solid, w: f64) -> MeshSubmission {
    let mut mesh = Mesh::default();
    mesh.section(
        s,
        w,
        s.cut(w),
        &Surface {
            plane: "XW".into(),
            ..Default::default()
        },
        [0.2, 0.6, 0.8],
    );
    let m: MeshSubmission =
        serde_json::from_value(mesh.effect("Test", Some("assets/grid.png"), 0.5, false)).unwrap();
    m.check().unwrap();
    assert!(!m.collider && m.blend == MeshBlend::Opaque && m.tile_texture);
    assert_eq!(m.texture.as_deref(), Some("assets/grid.png"));
    assert_eq!(m.roughness, 0.5);
    assert_eq!(m.transition_ms, 0);
    m
}

fn vec(v: &[f32], i: usize) -> P {
    glam::Vec3::from_slice(&v[3 * i..]).as_dvec3()
}

// Every undirected edge occurs twice with opposite signs. Weld by exact f32
// position, since corners on different material faces have different normals.
fn volume(m: &MeshSubmission, s: Solid, w: f64) -> f64 {
    let mut edges = HashMap::new();
    let mut sum = 0.;
    let points: Vec<_> = (0..m.positions.len() / 3)
        .map(|i| {
            let p = vec(&m.positions, i) * 100.;
            let n = vec(&m.normals, i);
            assert!((n.length() - 1.).abs() < 1e-6);
            let q = s.pose.inverse().point(p.extend(w));
            assert!((0.5 + q.x / 100. - m.uvs[2 * i] as f64).abs() < 2e-6);
            assert!((0.5 - q.w / 100. - m.uvs[2 * i + 1] as f64).abs() < 2e-6);
            match s.shape {
                Shape::Box { half } => {
                    assert!((q.abs() - half).max_element().abs() < 2e-5);
                    let face = (0..4).any(|j| {
                        if (q[j].abs() - half[j]).abs() > 2e-5 {
                            return false;
                        }
                        let source = s.pose.basis.col(j).truncate() * q[j].signum();
                        source.normalize_or_zero().dot(n) > 0.999999
                    });
                    assert!(face);
                }
                Shape::Ball { radius } => {
                    assert!((q.length() - radius).abs() < 2e-5);
                    assert!((p - s.pose.at.truncate()).normalize().dot(n) > 0.999999);
                }
            }
            (
                p,
                n,
                p.to_array().map(|x| if x == 0. { 0 } else { x.to_bits() }),
            )
        })
        .collect();
    for triangle in m.indices.as_chunks::<3>().0 {
        let [a, b, c] = [0, 1, 2].map(|j| points[triangle[j] as usize]);
        let normal = (b.0 - a.0).cross(c.0 - a.0);
        for v in [a, b, c] {
            assert!(normal.dot(v.1) > 0., "inverted or collapsed at {w}");
        }
        sum += a.0.dot(b.0.cross(c.0));
        for (u, v) in [(a.2, b.2), (b.2, c.2), (c.2, a.2)] {
            let edge = edges.entry((u.min(v), u.max(v))).or_insert((0, 0));
            edge.0 += 1;
            edge.1 += if u < v { 1 } else { -1 };
        }
    }
    assert!(
        edges.values().all(|&e| e == (2, 0)),
        "open or double wall at {w}"
    );
    sum / 6.
}

// Derivative of the volume below an offset, by inclusion-exclusion of
// shifted positive orthants. No edge intersections or normals from the mesh.
fn analytic_box(s: Solid, w: f64) -> f64 {
    let Shape::Box { half } = s.shape else {
        unreachable!()
    };
    let axis = (s.pose.basis.transpose() * V::W).abs();
    let offset = axis.dot(half) - (w - s.pose.at.w).abs();
    let mut total = 0.;
    for mask in 0u32..16 {
        let mut t = offset;
        for i in 0..4 {
            if mask & (1 << i) != 0 {
                t -= 2. * half[i] * axis[i];
            }
        }
        total += if mask.count_ones() % 2 == 0 { 1. } else { -1. } * t.max(0.).powi(3);
    }
    total / (6. * axis.to_array().iter().product::<f64>())
}

fn diagonal() -> DMat4 {
    DMat4::from_cols(
        V::new(-1., 1., -1., 1.),
        V::new(1., -1., -1., 1.),
        V::new(-1., -1., 1., 1.),
        V::new(1., 1., 1., 1.),
    ) * 0.5
}

#[test]
fn tesseract_sweep_closed_at_vertex_events_matches_analytic_volume() {
    let mut s = Solid {
        pose: Pose {
            basis: diagonal(),
            ..Pose::IDENTITY
        },
        shape: Shape::Box {
            half: V::splat(50.),
        },
    };
    s.pose.check().unwrap();
    let mut counts = BTreeSet::new();
    for i in -201i32..=201 {
        let w = i as f64 * 0.5;
        if i.abs() >= 200 {
            assert!(!s.cut(w).visible());
            continue;
        }
        let cut = s.cut(w);
        let Cut::Polyhedron(faces) = cut else {
            panic!()
        };
        counts.insert((
            faces.len(),
            faces.iter().map(|f| f.points.len()).sum::<usize>(),
        ));
        let actual = volume(&submit(s, w), s, w);
        let expected = analytic_box(s, w);
        assert!(
            (actual - expected).abs() <= expected * 2e-6,
            "{actual} vs {expected} at {w}"
        );
    }
    assert!(counts.len() >= 3, "expected changes in section topology");
    for i in 0..181 {
        let rot = Turn::new("XW", i as f64, "YZ", i as f64 * 1.3)
            .unwrap()
            .at(1.);
        s.pose.basis = rot * diagonal();
        let w = 13.25;
        let actual = volume(&submit(s, w), s, w);
        if (s.pose.basis.transpose() * V::W).abs().min_element() > 0.01 {
            assert!((actual - analytic_box(s, w)).abs() < 2.);
        }
    }
}

#[test]
fn sphere_sweep_shrinks_to_zero_shares_poles_and_lifts_picks() {
    let mut n = object("Orb", Shape::Ball { radius: 50. }, V::new(0., 0., 0., 13.));
    n.local.basis = diagonal();
    let mut scene = Space {
        nodes: vec![n],
        ..Default::default()
    };
    let s = scene.leaves().unwrap()[0].solid;
    let ray = [0., 0., 3., 0., 0., -1., 5.];
    for i in -51i32..=51 {
        let w = i as f64 + 13.;
        scene.slice = w;
        if i.abs() >= 50 {
            assert!(!s.cut(w).visible());
            assert!(scene.probe(ray).unwrap().is_none());
            continue;
        }
        let expected = (2500. - (i * i) as f64).sqrt();
        let Cut::Sphere(_, r) = s.cut(w) else {
            panic!()
        };
        assert!((expected - r).abs() < 1e-12);
        let m = submit(s, w);
        let actual = volume(&m, s, w);
        let ideal = std::f64::consts::PI * 4. / 3. * r.powi(3);
        assert!((0.99..1.).contains(&(actual / ideal)));
        let hit = scene.probe(ray).unwrap().unwrap();
        assert!(hit.point.abs_diff_eq(V::new(0., 0., expected, w), 1e-10));
        assert!(s.pose.point(hit.local).abs_diff_eq(hit.point, 1e-10));
    }
    scene.slice = 13.;
    let theta = std::f64::consts::PI / 48.;
    assert!(
        scene
            .probe([
                0.4999 * theta.cos(),
                0.4999 * theta.sin(),
                3.,
                0.,
                0.,
                -1.,
                5.
            ])
            .unwrap_err()
            .contains("Ambiguous")
    );
}

#[test]
fn a_full_turn_keeps_a_distant_pivot_on_the_same_closed_cap() {
    let center = V::new(16_000., 0., 0., 2500.);
    let mut s = Space {
        nodes: vec![object(
            "Anchor",
            Shape::Box {
                half: V::splat(25.),
            },
            center,
        )],
        slice: 2525.,
        ..Default::default()
    };
    let turn =
        json!({"pivot":"Anchor","plane":"XW","angle":3,"second":"YZ","degrees":-6,"frame":"World"});
    let ray = [160., 0., 1., 0., 0., -1., 2.];
    for step in 1..=3600 {
        s = s.edited("tilt", &turn).unwrap();
        let at = s.in_view(s.leaves().unwrap()[0].solid);
        assert!(
            center.abs_diff_eq(at.pose.at, 1e-8),
            "pivot drift at step {step}"
        );
        if step % 120 == 0 {
            let Cut::Polyhedron(faces) = at.cut(s.slice) else {
                panic!("lost cap on turn {}", step / 120)
            };
            assert_eq!(faces.len(), 6);
            let hit = s.probe(ray).unwrap().unwrap();
            assert!(hit.point.abs_diff_eq(center + 25. * (V::Z + V::W), 1e-8));
            assert!(
                ((volume(&submit(at, s.slice), at, s.slice) - 125_000.) / 125_000.).abs() < 1e-4
            );
        }
    }
    let before = s.frame;
    let identity =
        json!({"pivot":"Anchor","plane":"XW","angle":0,"second":"YZ","degrees":0,"frame":"World"});
    assert_eq!(s.edited("tilt", &identity).unwrap().frame, before);
}

#[test]
fn changing_frame_keeps_pivot_geometry_and_source_coordinates() {
    let at = V::new(50., 70., 20., 40.);
    let mut s = Space {
        nodes: vec![object(
            "Pivot",
            Shape::Box {
                half: V::splat(35.),
            },
            at,
        )],
        slice: 40.,
        ..Default::default()
    };
    let original = s.nodes.clone();
    for _ in 0..72 {
        let turn = json!({
            "pivot":"Pivot", "plane":"ZW", "angle":5, "second":"XY", "degrees":10, "frame":"World"
        });
        s = s.edited("tilt", &turn).unwrap();
        let q = s.in_view(s.leaves().unwrap()[0].solid);
        assert!(q.pose.at.abs_diff_eq(at, 1e-9));
        assert_eq!(s.nodes, original);
        let hit = s.probe([0.5, 0.7, 4., 0., 0., -1., 6.]).unwrap().unwrap();
        let view = s.frame.inverse().point(hit.point);
        assert!(view.abs_diff_eq(V::new(50., 70., 400. - hit.distance, 40.), 1e-8));
        assert!((hit.local.abs().max_element() - 35.).abs() < 1e-8);
        assert!(hit.point.abs_diff_eq(at + hit.local, 1e-8));
        assert!(hit.sides != 0);
    }
    assert!(s.frame.basis.abs_diff_eq(DMat4::IDENTITY, 1e-12));
    assert!(s.frame.at.length() < 1e-10);
    s = s.edited("align", &json!({})).unwrap();
    assert_eq!(s.frame, Pose::IDENTITY);
    assert_eq!(s.slice, 0.);
    s = s.edited("focus", &json!({"object":"Pivot"})).unwrap();
    assert_eq!(s.slice, 40.);
}

fn apply(cache: &mut BTreeMap<String, MeshSubmission>, value: Value) {
    for packet in value["effects"].as_array().unwrap() {
        let name = packet["name"].as_str().unwrap();
        match packet["effect"].as_str().unwrap() {
            "mesh" => {
                let m: MeshSubmission = serde_json::from_value(packet.clone()).unwrap();
                m.check().unwrap();
                assert!(!m.collider);
                cache.insert(name.into(), m);
            }
            "remove_mesh" => {
                assert!(cache.remove(name).is_some());
            }
            other => panic!("{other}"),
        }
    }
}

#[test]
fn cold_hidden_materials_request_images_without_drawing_or_picking() {
    let mut d = Domain::default();
    let ball = Shape::Ball { radius: 30. };
    let mut s = Space {
        nodes: vec![
            object("One", ball, V::ZERO),
            object(
                "Two",
                Shape::Box {
                    half: V::splat(30.),
                },
                V::W * 100.,
            ),
            object("Three", ball, V::W * -100.),
        ],
        hints: false,
        slice: -200.,
        ..Default::default()
    };
    for (id, file) in [("One", "a.png"), ("Two", "a.png"), ("Three", "b.png")] {
        s.textures.insert(id.into(), file.into());
    }
    let ray = [0., 0., 4., 0., 0., -1., 6.];
    for preview in [false, true] {
        let mut request = start(&s);
        request["preview"] = json!(preview);
        let output = d.call("world.start", &request).unwrap();
        assert_eq!(
            output,
            json!({"effects":[{"effect":"preload_tiles","textures":["a.png","b.png"]}]})
        );
        assert!(d.scene.pick(ray).unwrap().is_none());
    }
    let output = d
        .call("run.view", &json!({"slice":100,"hints":false}))
        .unwrap();
    assert_eq!(output["effects"].as_array().unwrap().len(), 1);
    assert_eq!(output["effects"][0]["texture"], "a.png");
    assert_eq!(d.scene.pick(ray).unwrap().as_deref(), Some("Two"));
    s.slice = 100.;
    let output = d.call("world.start", &start(&s)).unwrap();
    assert_eq!(
        output["effects"][0],
        json!({"effect":"preload_tiles","textures":["b.png"]})
    );
}

#[test]
fn material_replacement_hidden_projection_slot_retirement_and_restart() {
    let mut d = Domain::default();
    let cube = Shape::Box {
        half: V::splat(40.),
    };
    let mut s = Space {
        nodes: vec![
            object("Here", cube, V::ZERO),
            object("There", cube, V::W * 100.),
            object("Near", cube, V::Z * 130.),
        ],
        ..Default::default()
    };
    s.nodes[2].role = Role::Moving;
    let material = json!({"object":"Here","plane":"YW","period":125.,"image":"assets/grid.png","roughness":50});
    s = s.edited("material", &material).unwrap();
    assert_eq!(
        s.edited(
            "duplicate",
            &json!({"object":"Here","copy":"Twin","x":300,"y":0,"z":0,"w":0})
        )
        .unwrap()
        .textures["Twin"],
        "assets/grid.png"
    );
    let mut cache = BTreeMap::new();
    apply(&mut cache, d.call("world.start", &start(&s)).unwrap());
    assert_eq!(cache.len(), 2);
    assert!(cache.values().any(|m| m.texture.is_some()));
    let ray = [0., 0., 4., 0., 0., -1., 6.];
    assert_eq!(d.scene.pick(ray).unwrap().unwrap(), "Near");
    apply(
        &mut cache,
        d.call(
            "run.slide",
            &json!({"object":"Near","x":200,"y":0,"z":0,"w":0}),
        )
        .unwrap(),
    );
    assert_eq!(d.scene.pick(ray).unwrap().unwrap(), "Here");
    for offset in (0..151).chain((0..151).rev()) {
        for hints in [false, true] {
            apply(
                &mut cache,
                d.call("run.view", &json!({"slice":offset,"hints":hints}))
                    .unwrap(),
            );
            let hit = d.scene.pick(ray).unwrap();
            let expected = match offset {
                0..=40 => Some("Here"),
                60..=140 => Some("There"),
                _ => None,
            };
            assert_eq!(hit.as_deref(), expected);
            assert_eq!(
                cache
                    .values()
                    .filter(|m| m.blend == MeshBlend::Opaque)
                    .count(),
                match expected {
                    Some("Here") => 2,
                    Some(_) => 1,
                    None => 0,
                }
            );
            assert_eq!(cache.values().any(|m| m.blend == MeshBlend::Guide), hints);
        }
    }
    apply(
        &mut cache,
        d.call("world.start", &json!({"mode":"ThreeD","records":[]}))
            .unwrap(),
    );
    assert!(cache.is_empty());
    apply(&mut cache, d.call("world.start", &start(&s)).unwrap());
    apply(&mut cache, d.call("world.stop", &json!({})).unwrap());
    assert!(cache.is_empty());
}

#[test]
fn sphere_instances_use_the_analytic_radius_and_never_leave_a_visible_prototype() {
    use blockloom_plugin_api::rendering::InstanceData;
    let mut d = Domain::default();
    let shape = Shape::Ball { radius: 50. };
    let s = Space {
        nodes: vec![
            object("A", shape, V::X * 100.),
            object("B", shape, V::W * 80.),
        ],
        ..Default::default()
    };
    let first = d.call("world.start", &start(&s)).unwrap();
    let effects = first["effects"].as_array().unwrap();
    assert_eq!(effects.len(), 3);
    let prototype: MeshSubmission = serde_json::from_value(effects[0].clone()).unwrap();
    prototype.check().unwrap();
    assert!(!prototype.collider);
    assert_eq!(
        effects[1],
        json!({"effect":"mesh_visibility","name":prototype.name,"visible":false})
    );
    for i in (0i32..135).chain((0..135).rev()) {
        let output = d
            .call("run.view", &json!({"slice":i,"hints":false}))
            .unwrap();
        let effects = output["effects"].as_array().unwrap();
        if i >= 130 {
            assert!(
                effects.is_empty()
                    || (effects.len() == 1 && effects[0]["effect"] == "remove_instances")
            );
            continue;
        }
        assert_eq!(effects.len(), 1);
        assert_eq!(effects[0]["effect"], "instances");
        let set: InstanceData = serde_json::from_value(effects[0].clone()).unwrap();
        set.check().unwrap();
        assert_eq!(set.mesh, prototype.name);
        let expected: Vec<_> = [(1., i), (0., i - 80)]
            .into_iter()
            .filter(|(_, w)| w.abs() < 50)
            .collect();
        assert_eq!(set.count(), expected.len());
        for (index, (x, w)) in expected.into_iter().enumerate() {
            assert_eq!(set.positions[index * 3], x);
            assert!(
                (set.scales[index] as f64 - (2500. - (w * w) as f64).sqrt() * 0.01).abs() < 1e-6
            );
        }
    }
    let output = d
        .call(
            "run.material",
            &json!({"object":"A","image":"tile.png","plane":"ZW","period":10,"roughness":65}),
        )
        .unwrap();
    assert!(
        output["effects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["effect"] == "mesh" && e["texture"] == "tile.png")
    );
    let output = d.call("world.stop", &json!({})).unwrap();
    assert!(
        output["effects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["effect"] == "remove_mesh" && e["name"] == prototype.name)
    );
}

#[test]
fn textured_ball_instances_keep_source_uvs_across_offsets_and_retire_old_charts() {
    use blockloom_plugin_api::rendering::InstanceData;
    let mut s = Space::default();
    for (i, id) in ["Left", "Right", "Behind"].into_iter().enumerate() {
        let at = V::new(
            (i as f64 - 1.) * 130.,
            0.,
            0.,
            if i == 2 { 25. } else { 0. },
        );
        let mut n = object(id, Shape::Ball { radius: 50. }, at);
        n.local.basis = diagonal();
        n.surface.plane = "XW".into();
        s.nodes.push(n);
        s.textures.insert(id.into(), "tile.png".into());
    }
    let mut d = Domain::default();
    let mut result = d.call("world.start", &start(&s)).unwrap();
    // What the runtime holds after applying every effect in order.
    let mut drawn = BTreeMap::<String, MeshSubmission>::new();
    let mut hidden = BTreeSet::<String>::new();
    for w in [0, 12, 13, -10, -25, -49, -50, 3] {
        if w != 0 {
            result = d
                .call("run.view", &json!({"slice":w,"hints":false}))
                .unwrap();
        }
        let effects = result["effects"].as_array().unwrap();
        for e in effects {
            let name = e["name"].as_str().unwrap_or_default().to_string();
            match e["effect"].as_str().unwrap() {
                "mesh" => {
                    let mesh: MeshSubmission = serde_json::from_value(e.clone()).unwrap();
                    mesh.check().unwrap();
                    drawn.insert(name, mesh);
                }
                "mesh_uvs" => {
                    let change: MeshUvs = serde_json::from_value(e.clone()).unwrap();
                    change.check().unwrap();
                    let mesh = drawn.get_mut(&name).unwrap();
                    assert_eq!(mesh.uvs.len(), change.uvs.len());
                    assert_ne!(mesh.uvs, change.uvs);
                    mesh.data.uvs = change.uvs;
                }
                "mesh_visibility" => {
                    assert_eq!(e["visible"], false);
                    hidden.insert(name);
                }
                "remove_mesh" => {
                    drawn.remove(&name);
                    hidden.remove(&name);
                }
                _ => {}
            }
        }
        let mut count = 0;
        for e in effects.iter().filter(|e| e["effect"] == "instances") {
            let set: InstanceData = serde_json::from_value(e.clone()).unwrap();
            set.check().unwrap();
            let mesh = &drawn[&set.mesh];
            assert_eq!(mesh.texture.as_deref(), Some("tile.png"));
            assert!(hidden.contains(&set.mesh));
            for i in 0..set.count() {
                let center = vec(&set.positions, i) * 100.;
                let part = &s.nodes[count];
                assert!(part.local.at.truncate().abs_diff_eq(center, 1e-5));
                let hit = d
                    .scene
                    .probe([center.x / 100., 0., 2., 0., 0., -1., 3.])
                    .unwrap()
                    .unwrap();
                assert_eq!(hit.object, part.id);
                for (j, uv) in mesh.uvs.as_chunks::<2>().0.iter().enumerate() {
                    let p = center + vec(&mesh.positions, j) * (set.scales[i] as f64 * 100.);
                    let local = part.local.inverse().point(p.extend(w as f64));
                    assert!((local.length() - 50.).abs() < 2e-5);
                    assert!((0.5 + local.x / 100. - uv[0] as f64).abs() < 1e-6);
                    assert!((0.5 - local.w / 100. - uv[1] as f64).abs() < 1e-6);
                }
                count += 1;
            }
        }
        assert_eq!(
            count,
            if w == -50 {
                0
            } else if w <= -25 {
                2
            } else {
                3
            }
        );
        // Each offset changes every chart. Geometry goes only with a new one.
        let sent = |kind: &str| effects.iter().filter(|e| e["effect"] == kind).count();
        assert_eq!(sent("mesh") + sent("mesh_uvs"), count.saturating_sub(1));
        assert_eq!(sent("mesh"), if matches!(w, 0 | 3) { 2 } else { 0 });
        if matches!(w, -25 | -50) {
            assert!(effects.iter().any(|e| e["effect"] == "remove_instances"));
            assert!(effects.iter().any(|e| e["effect"] == "remove_mesh"));
        }
    }
}

#[test]
fn unchanged_geometry_is_reused_but_uv_projection_and_membership_update() {
    let mut d = Domain::default();
    let cube = Shape::Box {
        half: V::splat(30.),
    };
    let mut s = Space {
        nodes: vec![
            object("Target", cube, V::ZERO),
            object("Away", cube, V::W * 100.),
        ],
        hints: true,
        ..Default::default()
    };
    s.nodes[1].local.basis = Turn::new("XW", 20., "YZ", 30.).unwrap().at(1.);
    s = s
        .edited(
            "material",
            &json!({"object":"Target","image":"tile.png","plane":"XY","period":30,"roughness":70}),
        )
        .unwrap();
    let mut cache = BTreeMap::new();
    let new = d.call("world.start", &start(&s)).unwrap();
    assert_eq!(new["effects"].as_array().unwrap().len(), 2);
    apply(&mut cache, new);
    let view = |d: &mut Domain, w: i32| {
        d.call("run.view", &json!({"slice":w,"hints":true}))
            .unwrap()
    };
    assert_eq!(view(&mut d, 8), json!({"effects":[]}));
    let updated = d
        .call(
            "run.material",
            &json!({"object":"Target","image":"tile.png","plane":"XW","period":30,"roughness":70}),
        )
        .unwrap();
    assert_eq!(updated["effects"].as_array().unwrap().len(), 1);
    apply(&mut cache, updated);
    let old = cache["Room0"].clone();
    let moved = view(&mut d, 14);
    assert_eq!(moved["effects"].as_array().unwrap().len(), 1);
    apply(&mut cache, moved);
    assert_eq!(cache["Room0"].positions, old.positions);
    for (here, there) in cache["Room0"]
        .uvs
        .as_chunks::<2>()
        .0
        .iter()
        .zip(old.uvs.as_chunks::<2>().0)
    {
        assert_eq!(here[0], there[0]);
        assert!((here[1] - there[1] + 0.2).abs() < 1e-5);
    }
    let before = cache["Room1"].positions.clone();
    let tilted = d
        .call(
            "run.tilt",
            &json!({"pivot":"","plane":"XW","angle":9,"second":"YZ","degrees":6,"frame":"World"}),
        )
        .unwrap();
    apply(&mut cache, tilted);
    assert_ne!(cache["Room1"].positions, before);
    let remove = d.call("run.remove", &json!({"object":"Away"})).unwrap();
    apply(&mut cache, remove);
    assert_eq!(cache.len(), 1);
    let restart = d.call("world.start", &start(&s)).unwrap();
    apply(&mut cache, restart);
    assert_eq!(cache.len(), 2);
    assert_eq!(cache["Room1"].positions, before);
}

#[test]
fn preview_marks_selection_without_overwriting_authored_color_or_changing_picks() {
    let mut d = Domain::default();
    let s = Space {
        nodes: vec![object(
            "Glass",
            Shape::Box {
                half: V::splat(12.),
            },
            V::ZERO,
        )],
        selected: "Glass".into(),
        ..Default::default()
    };
    let mut source = start(&s);
    let mut cache = BTreeMap::new();
    apply(&mut cache, d.call("world.start", &source).unwrap());
    let normal = cache["Room0"].clone();
    assert_eq!(cache.len(), 1);
    assert!(normal.colors[1] > normal.colors[0]);
    source["preview"] = json!(true);
    apply(&mut cache, d.call("world.start", &source).unwrap());
    assert_eq!(cache["Room0"], normal);
    assert_eq!(cache["Room1"].blend, MeshBlend::Guide);
    let hit = d
        .scene
        .probe([0., 0., 4., 0., 0., -1., 8.])
        .unwrap()
        .unwrap();
    assert_eq!(hit.object, "Glass");
    assert_eq!(hit.point, V::Z * 12.);
    apply(
        &mut cache,
        d.call("run.select", &json!({"object":""})).unwrap(),
    );
    assert_eq!(cache.len(), 1);
    assert_eq!(cache["Room0"], normal);
}

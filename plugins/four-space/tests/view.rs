use blockloom_four_space::{Domain, space::*, view::*};
use blockloom_plugin_api::mesh::MeshSubmission;
use glam::{DMat4, DVec4 as V};
use serde_json::{Value, json};

fn cube() -> Solid {
    Solid {
        pose: Pose::IDENTITY,
        shape: Shape::Box {
            half: V::splat(50.),
        },
    }
}

fn node(id: &str, w: f64) -> Node {
    Node {
        id: id.into(),
        parent: String::new(),
        role: Role::Fixed,
        shape: cube().shape,
        color: "#4FADFF".into(),
        surface: Surface::default(),
        local: Pose {
            at: w * V::W,
            ..Pose::IDENTITY
        },
    }
}

#[test]
fn inspector_names_new_parts_and_separates_turned_duplicates_in_parent_space() {
    let mut box4 = node("Box", 0.);
    box4.shape = Shape::Box {
        half: V::new(60., 15., 20., 3.),
    };
    box4.local.basis = Turn::new("XW", 90., "YZ", 45.).unwrap().at(1.);
    let space = Space {
        nodes: vec![box4, node("BoxCopy", 500.)],
        selected: "Box".into(),
        ..Space::default()
    };
    let data = space.inspect().unwrap();
    let sheet = &data["sheet"];
    let args = &sheet["defaults"];
    assert_eq!(args["box4"]["id"], "Box2");
    assert_eq!(args["duplicate"]["copy"], "BoxCopy2");
    assert_eq!(args["duplicate"]["w"], 130.);
    assert!(
        sheet["details"]["turn"]
            .as_str()
            .unwrap()
            .contains("+0.707")
    );
    assert!(
        sheet["details"]["tilt"]
            .as_str()
            .unwrap()
            .contains("Slice axes")
    );
    let mut many = Space::default();
    for i in 1..=128 {
        let mut item = node(&"B".repeat(64), 0.);
        if i != 1 {
            item.id = format!("{}{i}", "B".repeat(61));
        }
        many.nodes.push(item);
    }
    many.selected = "B".repeat(64);
    let data = many.inspect().unwrap();
    let next = data["sheet"]["defaults"]["duplicate"]["copy"]
        .as_str()
        .unwrap();
    assert!(next.len() <= 64 && many.find(next).is_err());
}

#[test]
fn section_is_closed_at_the_cap_and_a_tangent_sphere_has_no_pick_volume() {
    let s = cube();
    for w in [-50., 0., 50.] {
        let Cut::Polyhedron(faces) = s.cut(w) else {
            panic!()
        };
        assert_eq!(faces.len(), 6);
        assert!(faces.iter().all(|f| f.points.len() == 4));
    }
    assert!(matches!(s.cut(50.01), Cut::Empty));
    let ball = Solid {
        shape: Shape::Ball { radius: 5. },
        ..s
    };
    assert!(matches!(ball.cut(5.), Cut::Tip));
    let Cut::Sphere(_, r) = ball.cut(3.) else {
        panic!()
    };
    assert_eq!(r, 4.);
}

#[test]
fn lifted_faces_obey_original_side_and_winding_at_oblique_cuts() {
    for angle in [0., 15., 30., 45., 90., 125., -44.] {
        let mut s = cube();
        s.pose.basis = Turn::new("XW", angle, "YZ", 2. * angle).unwrap().at(1.)
            * Turn::new("YW", 15., "XZ", -30.).unwrap().at(1.);
        for w in [-35., 0., 40.] {
            let Cut::Polyhedron(faces) = s.cut(w) else {
                panic!()
            };
            for f in faces {
                let normal = (f.points[1] - f.points[0])
                    .cross(f.points[2] - f.points[0])
                    .normalize();
                assert!(normal.dot(f.normal) > 0.999999);
                for p in f.points {
                    let local = s.pose.inverse().point(p.extend(w));
                    assert!(local.abs().max_element() <= 50.000001);
                    let expected = if f.side % 2 == 0 { -50. } else { 50. };
                    assert!((local[f.side / 2] - expected).abs() < 1e-6);
                }
            }
        }
    }
}

#[test]
fn hidden_projection_cannot_steal_a_pick_and_ties_require_an_id() {
    let mut s = Space {
        nodes: vec![node("Far", 140.), node("Here", 0.)],
        hints: true,
        ..Default::default()
    };
    let ray = [0., 0., 4., 0., 0., -1., 10.];
    assert_eq!(s.pick(ray).unwrap().unwrap(), "Here");
    s.slice = 140.;
    assert_eq!(s.pick(ray).unwrap().unwrap(), "Far");
    s.slice = 70.;
    assert!(s.pick(ray).unwrap().is_none());
    s.nodes[1].local.at.w = 140.;
    s.slice = 140.;
    assert!(s.pick(ray).is_err());
    s.nodes.pop();
    assert!(s.pick([0., 0., 0., 0., 0., -1., 10.]).is_err());
    assert!(s.pick([0., 0., -0.5, 0., 0., -1., 10.]).is_err());
}

#[test]
fn a_tie_is_reportable_without_granting_a_pick_or_failing_every_tick() {
    let mut d = Domain::default();
    let s = Space {
        nodes: vec![node("Front", 0.), node("Twin", 0.)],
        ..Default::default()
    };
    let owner = json!({"schema_version":1,"actor":"Station","payload":{"scene":s}});
    d.call("world.start", &json!({"mode":"ThreeD","records":[owner]}))
        .unwrap();
    let mut args = json!({"slice":0,"pivot":"","plane":"YW","angle":0,
        "second":"XZ","degrees":0,"frame":"World","x":0,"y":0,"z":4,
        "dx":0,"dy":0,"dz":-1,"reach":10,"axis":"W"});
    let report = r#"{"ambiguous":true}"#;
    for (format, expected) in [("Object", "?"), ("Label", "Ambiguous"), ("Report", report)] {
        args["format"] = json!(format);
        assert_eq!(d.call("read.probe_at", &args).unwrap()["value"], expected);
    }
    assert_eq!(d.call("read.ray", &args).unwrap()["value"], "?");
    assert_eq!(d.call("read.probe", &args).unwrap()["value"], report);
    assert!(d.call("read.hit_coordinate", &args).is_err());
    d.call("run.grab_ray", &args).unwrap();
    assert_eq!(d.call("read.held", &json!({})).unwrap()["value"], "");
    assert!(
        d.call("read.last", &json!({})).unwrap()["value"]
            .as_str()
            .unwrap()
            .contains("Ambiguous")
    );
    let mut hit = d.call("cast", &args).unwrap();
    assert_eq!(hit["ambiguous"], true);
    assert!(hit.get("point").is_none());
    hit["$source"] = owner;
    assert!(d.call("edit.pick", &hit).unwrap_err().contains("Ambiguous"));
    assert_eq!(d.scene, s);
    args["x"] = json!(3);
    assert_eq!(d.call("read.ray", &args).unwrap()["value"], "");
    assert_eq!(d.call("read.probe", &args).unwrap()["value"], "null");
    args["dz"] = json!(0);
    for op in ["read.ray", "read.probe", "read.probe_at", "cast"] {
        assert!(d.call(op, &args).unwrap_err().contains("Invalid ray"));
    }
}

#[test]
fn rounded_front_coverage_never_selects_through_to_the_rear_object() {
    let mut front = node("Front", 0.);
    front.local.at = V::new(30000., 0., 160., 0.);
    front.shape = Shape::Box {
        half: V::splat(10.),
    };
    let mut back = node("Back", 0.);
    back.local.at.x = 30000.;
    let mut s = Space {
        nodes: vec![front, back],
        ..Default::default()
    };
    let ray = |x| [x, 0., 4., 0., 0., -1., 8.];
    let x = 300.100002;
    assert!((300.1f32 as f64) > x && x > 300.10);
    assert!(s.probe(ray(x)).unwrap_err().contains("Ambiguous"));
    assert_eq!(s.pick(ray(300.099)).unwrap().unwrap(), "Front");
    assert_eq!(s.pick(ray(300.101)).unwrap().unwrap(), "Back");
    s.nodes.pop();
    assert!(s.probe(ray(x)).is_err());
    assert!(s.probe(ray(300.101)).unwrap().is_none());
}

#[test]
fn render_uses_only_noncolliding_meshes_and_pick_is_rechecked() {
    let mut d = Domain::default();
    let s = Space {
        nodes: vec![node("A", 0.), node("B", 300.)],
        hints: true,
        ..Default::default()
    };
    let mut owner = json!({"schema_version":1,"actor":"Station","payload":{"scene":s}});
    let result = d
        .call(
            "world.start",
            &json!({"mode":"ThreeD","preview":true,"records":[owner]}),
        )
        .unwrap();
    let surface = result["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["effect"] == "mesh")
        .unwrap();
    let m: MeshSubmission = serde_json::from_value(surface.clone()).unwrap();
    m.check().unwrap();
    assert!(!m.collider);
    let mut pick = d
        .call(
            "cast",
            &json!({"x":0,"y":0,"z":4,"dx":0,"dy":0,"dz":-1,"reach":10}),
        )
        .unwrap();
    pick["$source"] = owner.clone();
    let changed = d.call("edit.pick", &pick).unwrap();
    assert_eq!(changed["payload"]["scene"]["selected"], "A");
    owner["payload"] = changed["payload"].clone();
    pick["$source"] = owner;
    assert!(d.call("edit.pick", &pick).is_err());
}

#[test]
fn refusal_preserves_source_and_unsupported_pose_cannot_be_flattened() {
    let mut s = Space {
        nodes: vec![node("A", 0.)],
        ..Default::default()
    };
    let mut d = Domain::default();
    let valid = json!({"schema_version":1,"payload":{"scene":s},"mode":"ThreeD"});
    assert!(d.call("editor.validate", &valid).is_ok());
    for (key, value) in [
        ("mode", json!("TwoD")),
        ("schema_version", json!(2)),
        ("placement", json!({"stretch":[2,1,1]})),
    ] {
        let mut bad = valid.clone();
        bad[key] = value;
        assert!(d.call("editor.validate", &bad).is_err());
    }
    for delta in [
        json!({"kind":"Mesh"}),
        json!({"kind":"Ball","radius":-4}),
        json!({"kind":"Box","half":[1,2,3]}),
        json!({"kind":"Ball","radius":5,"stretch":2}),
    ] {
        let mut bad: Value = valid.clone();
        bad["payload"]["scene"]["nodes"][0]["shape"] = delta;
        assert!(d.call("editor.validate", &bad).is_err());
    }
    s.nodes[0].local.basis = DMat4::ZERO;
    assert!(s.leaves().is_err());
}

#[test]
fn section_lab_rays_recover_the_authored_fronts_during_tilt_and_translation() {
    let mut lab = Space::default();
    let steps = include_str!("../samples/Sections.json");
    for (command, args) in serde_json::from_str::<Vec<(String, Value)>>(steps).unwrap() {
        lab = lab.edited(&command, &args).unwrap();
    }
    for angle in [-55_f64, -30., -15., 0., 15., 30., 55.] {
        let mut scene = lab
            .edited(
                "tilt",
                &json!({"pivot":"Tesseract","plane":"YW","angle":angle,
            "second":"XZ","degrees":0,"frame":"World"}),
            )
            .unwrap();
        let (sin, cos) = angle.to_radians().sin_cos();
        for w in -160..=160 {
            scene.slice = w as f64;
            scene.hints = w % 2 == 0;
            let p = V::new(280., -scene.slice * sin, 75., scene.slice * cos);
            let hit = scene.probe([2.8, 0., 4., 0., 0., -1., 6.]).unwrap();
            if p.y.abs() > 75. || !(34.0..=110.).contains(&p.w.abs()) {
                assert!(hit.is_none(), "ray behind the gap at {w}, {angle}");
                continue;
            }
            let hit = hit.unwrap();
            assert_eq!(hit.object, if p.w > 0. { "Coral" } else { "Violet" });
            assert!(hit.point.abs_diff_eq(p, 1e-9));
            assert!((hit.distance - 325.).abs() < 1e-9);
            assert_eq!(hit.sides, 1 << 5);
            assert!(
                hit.local
                    .abs_diff_eq(p - V::new(280., 0., 0., p.w.signum() * 72.), 1e-9)
            );
        }
    }
}

#[test]
fn future_view_probe_agrees_with_the_accepted_tilt_and_does_not_edit() {
    let mut d = Domain::default();
    d.call(
        "world.start",
        &json!({"mode":"ThreeD","records":[{
            "schema_version":1,"actor":"Scene","payload":{"scene":Space {
                nodes:vec![node("Object",80.)],
                ..Default::default()
            }}
        }]}),
    )
    .unwrap();
    let before = d.scene.clone();
    let ray = [0., 0., 4., 0., 0., -1., 10.];
    assert!(d.scene.probe(ray).unwrap().is_none());
    let mut args = json!({"slice":80,"pivot":"Object","plane":"YW","angle":45,"second":"XZ","degrees":10,"frame":"World",
        "x":0,"y":0,"z":4,"dx":0,"dy":0,"dz":-1,"reach":10,"format":"Label"});
    let label = d.call("read.probe_at", &args).unwrap();
    assert!(label["value"].as_str().unwrap().starts_with("Object  ("));
    args["format"] = json!("Report");
    let result = d.call("read.probe_at", &args).unwrap();
    let report: Value = serde_json::from_str(result["value"].as_str().unwrap()).unwrap();
    assert_eq!(report["object"], "Object");
    assert_eq!(d.scene, before);
    d.call("run.tilt", &args).unwrap();
    d.call("run.view", &json!({"slice":80,"hints":false}))
        .unwrap();
    let direct = d.scene.probe(ray).unwrap().unwrap();
    assert!(
        report["point"]
            .as_array()
            .unwrap()
            .iter()
            .zip(direct.point.to_array())
            .all(|(a, b)| (a.as_f64().unwrap() - b).abs() < 1e-10)
    );
    assert_eq!(report["sides"], direct.sides);
    let saved = d.scene.clone();
    args["slice"] = json!(1e9);
    assert!(d.call("read.probe_at", &args).is_err());
    assert_eq!(d.scene, saved);
}

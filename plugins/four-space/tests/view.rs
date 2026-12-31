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

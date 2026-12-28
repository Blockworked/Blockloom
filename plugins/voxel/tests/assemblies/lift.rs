use super::*;

fn prepared() -> NativeModule {
    let m = start(Arc::new(MemoryStore::new()));
    for x in 0..6 {
        call(&m, "set", json!({"x":x,"y":1,"z":0,"material":"stone"}));
    }
    for (i, label) in ["chassis", "deck"].into_iter().enumerate() {
        call(
            &m,
            "assemble",
            json!({"x1":i*3,"y1":1,"z1":0,"x2":i*3+2,"y2":1,"z2":0,"label":label}),
        );
    }
    call(
        &m,
        "assembly_authority",
        json!({"id":2,"authority":"dynamic"}),
    );
    for (id, x, px) in [(1, 2, 3.0), (2, 0, 0.0)] {
        call(
            &m,
            "assembly_socket",
            json!({"id":id,"name":"pin","x":x,"y":0,"z":0,"px":px}),
        );
    }
    m
}

fn hinge() -> Value {
    json!({"a":2,"socket_a":"pin","b":1,"socket_b":"pin","name":"lift","kind":"hinge"})
}

fn seated() -> NativeModule {
    let m = prepared();
    call(&m, "assembly_join", hinge());
    for id in [1, 2] {
        call(
            &m,
            "assembly_seat",
            json!({"id":id,"joint":1,"name":"driver","x":1,"y":0,"z":0}),
        );
    }
    m
}

fn detach(split: bool) {
    let m = seated();
    let before = call(&m, "world.save", json!({}));
    if split {
        call(&m, "assembly_split", json!({"id":2,"axis":"x","at":2}));
    } else {
        call(&m, "assembly_joint_remove", json!({"id":1}));
    }
    let snapshot = call(&m, "world.save", json!({}));
    assert_eq!(snapshot["state"]["joints"], json!([]));
    let reopened = start(Arc::new(MemoryStore::new()));
    call(&reopened, "world.restore", snapshot.clone());
    for i in 0..2 {
        let seat = &snapshot["state"]["assemblies"][i]["seats"][0];
        let mut prior = before["state"]["assemblies"][i]["seats"][0].clone();
        prior["joint"] = json!(0);
        assert_eq!(seat, &prior);
    }
    let joint = call(&reopened, "assembly_join", hinge());
    assert_eq!(joint["id"], 2);
    let state = call(&reopened, "world.save", json!({}));
    for i in 0..2 {
        assert_eq!(state["state"]["assemblies"][i]["seats"][0]["joint"], 0);
    }
    call(
        &reopened,
        "assembly_seat",
        json!({"id":1,"joint":2,"name":"driver","x":1,"y":0,"z":0}),
    );
    let rebound = call(&reopened, "world.save", json!({}));
    call(&m, "world.restore", rebound.clone());
    assert_eq!(call(&m, "world.save", json!({})), rebound);
}

#[test]
fn disconnecting_a_hinge_unbinds_both_seats_before_saving() {
    detach(false);
}

#[test]
fn splitting_a_deck_unbinds_the_chassis_seat_too() {
    detach(true);
}

#[test]
fn splitting_a_turned_bar_uses_world_space_for_both_point_velocities() {
    let m = prepared();
    let mut state = call(&m, "world.save", json!({}));
    let deck = &mut state["state"]["assemblies"][1];
    deck["velocity"] = json!([1.0, 2.0, 3.0]);
    deck["angular_velocity"] = json!([0.0, 0.0, 2.0]);
    let q = std::f32::consts::FRAC_1_SQRT_2;
    for (rotation, expected) in [
        ([0., 0., q, q], [[2., 2., 3.], [-1., 2., 3.]]),
        ([0., q, 0., q], [[1., 2., 3.], [1., 2., 3.]]),
        ([0., 0., 1., 0.], [[1., 3., 3.], [1., 0., 3.]]),
    ] {
        state["state"]["assemblies"][1]["rotation"] = json!(rotation);
        call(&m, "world.restore", state.clone());
        call(&m, "assembly_split", json!({"id":2,"axis":"x","at":2}));
        let pieces = call(&m, "world.save", json!({}));
        for (i, want) in expected.into_iter().enumerate() {
            let part = &pieces["state"]["assemblies"][i + 1];
            assert_eq!(part["angular_velocity"], json!([0.0, 0.0, 2.0]));
            let got: [f64; 3] = serde_json::from_value(part["velocity"].clone()).unwrap();
            for (v, w) in got.into_iter().zip(want) {
                assert!((v - w).abs() < 1e-5, "{rotation:?} {got:?} vs {want:?}");
            }
        }
    }
}

fn guards(m: &NativeModule) -> Value {
    let bodies = call(m, "assemblies", json!({}));
    let members = &bodies["assemblies"];
    json!({"a":members[1]["version"],"b":members[0]["version"]})
}

fn refused_unchanged(m: &NativeModule, op: &str, args: Value) {
    let before = call(m, "world.save", json!({}));
    assert!(
        m.call_json(op, &args).is_err(),
        "{op} unexpectedly accepted {args}"
    );
    assert_eq!(call(m, "world.save", json!({})), before);
}

#[test]
fn guard_both_endpoints_across_replacement_growth_and_reload() {
    let m = prepared();
    let original = guards(&m);
    let mut request = hinge();
    request["expected"] = original.clone();
    call(
        &m,
        "assembly_socket_remove",
        json!({"id":1,"name":"pin","expected":original["b"]}),
    );
    call(
        &m,
        "assembly_socket",
        json!({"id":1,"name":"pin","x":2,"y":0,"z":0,"face":"east"}),
    );
    refused_unchanged(&m, "assembly_join", request.clone());
    request["expected"] = guards(&m);
    call(
        &m,
        "assembly_set",
        json!({"id":2,"x":-1,"y":0,"z":0,"material":"stone"}),
    );
    refused_unchanged(&m, "assembly_join", request.clone());
    let now = guards(&m);
    assert_ne!(now["a"], original["a"]);
    assert_ne!(now["b"], original["b"]);
    request["expected"] = now.clone();
    let joined = call(&m, "assembly_join", request);
    assert_eq!(joined["id"], 1);
    let previous = &joined["version"];
    assert_eq!(previous["a"], now["a"]);
    assert_eq!(previous["b"], now["b"]);
    call(
        &m,
        "assembly_set",
        json!({"id":1,"x":0,"y":0,"z":0,"material":"wood"}),
    );
    for op in ["assembly_joint_motor", "assembly_joint_remove"] {
        refused_unchanged(&m, op, json!({"id":1,"expected":previous,"target":-25}));
    }
    let current = call(&m, "assembly_joints", json!({}))["joints"][0]["version"].clone();
    call(
        &m,
        "assembly_joint_motor",
        json!({"id":1.0,"expected":current,"mode":"velocity","target":24}),
    );
    let saved = call(&m, "world.save", json!({}));
    call(&m, "world.restore", saved);
    refused_unchanged(
        &m,
        "assembly_joint_remove",
        json!({"id":1,"expected":current}),
    );
    let fresh = call(&m, "assembly_joints", json!({}))["joints"][0]["version"].clone();
    call(
        &m,
        "assembly_joint_remove",
        json!({"id":1,"expected":fresh}),
    );
}

#[test]
fn guards_and_identifiers_fail_closed() {
    let m = prepared();
    for key in ["a", "b"] {
        let mut request = hinge();
        let x = request[key].as_f64().unwrap();
        request[key] = json!(x + 0.25);
        refused_unchanged(&m, "assembly_join", request);
    }
    for v in [json!(null), json!({}), json!({"a":guards(&m)["a"]})] {
        let mut request = hinge();
        request["expected"] = v;
        refused_unchanged(&m, "assembly_join", request);
    }
    let mut request = hinge();
    request["expected"] = guards(&m);
    request["expected"]["joint"] = json!("wrong");
    refused_unchanged(&m, "assembly_join", request);
    let mut request = hinge();
    request["expected_pose"] = json!({});
    refused_unchanged(&m, "assembly_join", request);
    for extra in [
        json!({"face":"unknown"}),
        json!({"face":"east","px":0}),
        json!({"py":"y"}),
        json!({"az":null}),
    ] {
        let mut request = json!({"id":1,"name":"another","x":1,"y":0,"z":0});
        request
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        refused_unchanged(&m, "assembly_socket", request);
    }
}

#[test]
fn only_leased_worlds_use_the_extra_counter() {
    let m = seated();
    let before = call(&m, "world.save", json!({}));
    let mut v = before.clone();
    v["state"]["payload_version"] = before["state"]["version"].clone();
    v["state"]["version"] = json!(10);
    v["state"]["next_ids"] = json!({"assembly":3,"joint":2,"fragment":1});
    refused_unchanged(&m, "world.restore", v.clone());
    for n in [
        json!(0),
        json!(1),
        json!(-1),
        json!(null),
        json!(u64::MAX),
        json!(1.1),
    ] {
        v["state"]["next_lease"] = n;
        refused_unchanged(&m, "world.restore", v.clone());
    }
    let mut forged = before.clone();
    forged["state"]["next_lease"] = json!(2);
    refused_unchanged(&m, "world.restore", forged);
    v["state"]["next_lease"] = json!(4);
    call(&m, "world.restore", v.clone());
    assert_eq!(call(&m, "world.save", json!({})), v);
    call(&m, "world.restore", before);
    assert_eq!(call(&m, "world.save", json!({})), v);
}

#[test]
fn sockets_and_seats_require_a_colliding_bearing() {
    let mut setup = settings();
    setup["blocks"] = json!([r#"{"name":"banner","id":20,"collide":false}"#]);
    let m = start_with(Arc::new(MemoryStore::new()), setup);
    for (x, material) in ["stone", "banner", "wood"].iter().enumerate() {
        call(&m, "set", json!({"x":x,"y":1,"z":0,"material":material}));
    }
    for (lo, hi, id, label) in [(0, 1, 1, "base"), (2, 2, 2, "deck")] {
        call(
            &m,
            "assemble",
            json!({"x1":lo,"y1":1,"z1":0,"x2":hi,"y2":1,"z2":0,"label":label}),
        );
        call(
            &m,
            "assembly_socket",
            json!({"id":id,"name":"pin","x":0,"y":0,"z":0}),
        );
    }
    let args = json!({"id":1,"name":"extra","x":1,"y":0,"z":0,"joint":1});
    refused_unchanged(&m, "assembly_socket", args.clone());
    call(&m, "assembly_join", hinge());
    refused_unchanged(&m, "assembly_seat", args);
    let mut save = call(&m, "world.save", json!({}));
    save["state"]["assemblies"][0]["sockets"][0]["cell"][0] = json!(1);
    refused_unchanged(&m, "world.restore", save);
}

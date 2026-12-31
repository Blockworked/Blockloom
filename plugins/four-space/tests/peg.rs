// Author the two samples through the same commands and source assets as the editor.
use blockloom_four_space::{Domain, space::Space};
use serde_json::{Value, json};

fn level(second: bool) -> Domain {
    let mut d = Domain::default();
    let mut owner = json!({"actor":"test","schema_version":1,"payload":{"scene":Space::default()}});
    let assets = if second {
        include_str!("../samples/Passages.json")
    } else {
        include_str!("../samples/Clamp.json")
    };
    for (cmd, mut args) in serde_json::from_str::<Vec<(String, Value)>>(assets).unwrap() {
        args["$source"] = owner.clone();
        owner["payload"] = d.call(&format!("edit.{cmd}"), &args).unwrap()["payload"].clone();
    }
    let id = if second { "Key" } else { "Shaft" };
    let select = json!({"object":id, "$source":owner});
    owner["payload"] = d.call("edit.select", &select).unwrap()["payload"].clone();
    let view = json!({"slice":if second {-200} else {0}, "hints":false, "$source":owner});
    owner["payload"] = d.call("edit.view", &view).unwrap()["payload"].clone();
    let source = json!({"mode":"ThreeD","records":[owner]});
    d.call("world.start", &source).unwrap();
    d
}

fn slide(d: &mut Domain, id: &str, x: i32, w: i32) -> String {
    let args = json!({"object":id,"x":x,"y":0,"z":0,"w":w});
    let before = d.scene.clone();
    let outcome = d.call("read.test_slide", &args).unwrap();
    assert_eq!(before, d.scene);
    d.call("run.slide", &args).unwrap();
    assert_eq!(d.call("read.last", &json!({})).unwrap(), outcome);
    outcome["value"].as_str().unwrap().to_owned()
}

#[test]
fn ball_size_and_role_edits_check_shape_and_preserve_compound() {
    let mut d = level(true);
    let radius = json!({"object":"Beacon","radius":18.0});
    assert!(
        d.call(
            "run.size",
            &json!({"object":"Beacon","hx":8,"hy":6,"hz":2,"hw":12})
        )
        .is_err()
    );
    assert!(
        d.call("run.radius", &json!({"object":"Key","radius":1}))
            .is_err()
    );
    d.call("run.radius", &radius).unwrap();
    d.call("run.select", &json!({"object":"Beacon"})).unwrap();
    // The sensor is in the other passage. Explicitly reveal it before selection.
    assert_eq!(d.scene.selected, "Key");
    d.call("run.focus", &radius).unwrap();
    d.call("run.select", &radius).unwrap();
    let result = d.scene.inspect().unwrap();
    assert_eq!(result["sheet"]["defaults"]["radius"], radius);
    assert_eq!(result["sheet"]["hide"], json!(["size"]));
    let role = json!({"object":"Handle","role":"Fixed"});
    d.call("run.assign", &role).unwrap();
    for id in ["Key", "Handle"] {
        assert_eq!(
            d.call("read.role", &json!({"object":id})).unwrap()["value"],
            "Fixed"
        );
    }
    assert!(d.call("run.remove", &json!({"object":"Key"})).is_err());
    d.call("run.assign", &json!({"object":"Key","role":"Moving"}))
        .unwrap();
    d.call("run.focus", &role).unwrap();
    d.call("run.grab", &role).unwrap();
    assert!(d.call("run.assign", &role).is_err());
    assert_eq!(d.call("read.role", &role).unwrap()["value"], "Moving");
}

#[test]
fn tip_clears_but_shaft_hits_and_later_grip_hits() {
    for (w, part) in [(56, "Shaft"), (65, "Grip")] {
        let mut d = level(false);
        slide(&mut d, "Shaft", 0, w);
        let before = d.scene.clone();
        let result = slide(&mut d, "Shaft", 620, 0);
        assert_eq!(result, format!("{part} / Peg: Interior"));
        assert_eq!(d.scene, before);
    }
}

#[test]
fn insufficient_lift_fast_crossing_graze_and_return() {
    let mut d = level(false);
    assert!(slide(&mut d, "Shaft", 620, 0).contains("Peg"));
    slide(&mut d, "Shaft", 0, 69);
    assert_eq!(slide(&mut d, "Shaft", 620, 0), "Grip / Peg: Touch");
    assert!(slide(&mut d, "Shaft", 56, 0).contains("HighW"));
    assert_eq!(slide(&mut d, "Shaft", 0, -69), "Clear");
    assert!(slide(&mut d, "Shaft", 56, 0).contains("Touch"));
    assert_eq!(
        d.call("read.contact", &json!({"object":"Tip","other":"Seat"}))
            .unwrap()["value"],
        "Touch"
    );
    d.call("run.reset", &json!({})).unwrap();
    assert_eq!(d.scene, level(false).scene);
    d.call("run.compare", &json!({})).unwrap();
    assert!(slide(&mut d, "Shaft", 620, 0).contains("Peg"));
    assert!(
        d.call(
            "run.slide",
            &json!({"object":"Shaft","x":0,"y":0,"z":0,"w":120})
        )
        .is_err()
    );
}

#[test]
fn ghost_cannot_be_grabbed_and_slice_does_not_move_it() {
    let mut d = level(false);
    slide(&mut d, "Shaft", 0, 100);
    assert_eq!(d.scene.selected, "Shaft");
    d.call("run.select", &json!({"object":""})).unwrap();
    let nodes = d.scene.nodes.clone();
    d.call("run.view", &json!({"slice":0,"hints":true}))
        .unwrap();
    d.call("run.select", &json!({"object":"Grip"})).unwrap();
    assert_eq!(d.scene.selected, "");
    d.call("run.focus", &json!({"object":"Grip"})).unwrap();
    d.call("run.select", &json!({"object":"Grip"})).unwrap();
    assert_eq!(d.scene.selected, "Grip");
    assert_eq!(d.scene.nodes, nodes);
}

#[test]
fn predicted_plan_bounds_follow_the_whole_turn() {
    let mut d = level(true);
    assert!(
        d.call(
            "read.extent_along",
            &json!({"object":"Key","x":0,"y":0,"z":0,"w":0})
        )
        .is_err()
    );
    for degrees in [5., 20., 65., -90.] {
        let (s, c) = f64::to_radians(degrees).sin_cos();
        let extent = |d: &mut Domain, id: &str| {
            let a = json!({"object":id,"x":0,"y":3.*s,"z":0,"w":3.*c});
            d.call("read.extent_along", &a).unwrap()["value"]
                .as_f64()
                .unwrap()
        };
        let before = [extent(&mut d, "Key"), extent(&mut d, "Handle")];
        let turn = json!({"object":"Key","plane":"YW","angle":degrees,"second":"XZ","degrees":0,"frame":"World"});
        assert_eq!(d.call("read.test_turn", &turn).unwrap()["value"], "Clear");
        d.call("run.turn", &turn).unwrap();
        for (id, expected) in ["Key", "Handle"].into_iter().zip(before) {
            let actual = d
                .call("read.extent", &json!({"object":id,"axis":"W"}))
                .unwrap()["value"]
                .as_f64()
                .unwrap();
            assert!((actual - expected).abs() < 1e-10);
        }
    }
}

#[test]
fn same_xyz_other_passage_needs_a_turn_and_real_clearance() {
    let mut d = level(true);
    assert!(slide(&mut d, "Key", 660, 0).contains("DeadEnd"));
    assert_eq!(slide(&mut d, "Key", 0, 400), "Clear");
    assert!(slide(&mut d, "Key", 660, 0).contains("Gate"));
    let turn =
        json!({"object":"Key","plane":"YW","angle":5,"second":"XZ","degrees":0,"frame":"World"});
    for _ in 0..18 {
        d.call("run.turn", &turn).unwrap();
        assert_eq!(d.call("read.last", &json!({})).unwrap()["value"], "Clear");
    }
    assert_eq!(slide(&mut d, "Key", 660, 0), "Clear");
    assert_eq!(
        d.call("read.contact", &json!({"object":"Key","other":"Receiver"}))
            .unwrap()["value"],
        "Interior"
    );
    assert!(slide(&mut d, "Key", 0, -400).contains("Divider"));
}

#[test]
fn hold_uses_source_point_and_whole_root_even_when_slices_and_selections_change() {
    let mut d = level(false);
    let get = |d: &mut Domain, op: &str| d.call(op, &json!({})).unwrap()["value"].clone();
    let ray = json!({"x":-4.02,"y":0,"z":3,"dx":0,"dy":0,"dz":-1,"reach":6});
    assert_eq!(get(&mut d, "read.held"), "");
    assert_eq!(get(&mut d, "read.selected"), "Shaft");
    d.call("run.grab_ray", &ray).unwrap();
    assert_eq!(get(&mut d, "read.held"), "Grip");
    assert_eq!(get(&mut d, "read.held_root"), "Shaft");
    let z = d.call("read.hold_point", &json!({"axis":"Z"})).unwrap();
    assert_eq!(z["value"].as_f64(), Some(25.));
    d.call("run.select", &json!({"object":"Peg"})).unwrap();
    d.call("run.carry", &json!({"x":685,"y":0,"z":0,"w":0}))
        .unwrap();
    assert!(get(&mut d, "read.last").as_str().unwrap().contains("Peg"));
    d.call("run.carry", &json!({"x":0,"y":0,"z":0,"w":100}))
        .unwrap();
    assert_eq!(
        d.call("read.hold_point", &json!({"axis":"W"})).unwrap()["value"].as_f64(),
        Some(100.)
    );
    assert_eq!(get(&mut d, "read.selected"), "Peg");
    assert!(d.call("run.remove", &json!({"object":"Grip"})).is_err());
    d.call("run.release", &json!({})).unwrap();
    d.call("run.view", &json!({"slice":0,"hints":true}))
        .unwrap();
    d.call("run.grab", &json!({"object":"Grip"})).unwrap();
    assert_eq!(get(&mut d, "read.held"), "");
    d.call("run.grab_ray", &ray).unwrap();
    assert_eq!(get(&mut d, "read.held"), "");
    d.call("run.focus", &json!({"object":"Grip"})).unwrap();
    d.call("run.grab", &json!({"object":"Grip"})).unwrap();
    assert_eq!(get(&mut d, "read.held"), "Grip");
    d.call("run.reset", &json!({})).unwrap();
    assert_eq!(get(&mut d, "read.held"), "");
}

#[test]
fn sensor_crossing_is_queryable_without_blocking_motion() {
    let mut d = level(true);
    let args = json!({"object":"Key","other":"Receiver","x":850,"y":0,"z":0,"w":0,
        "dx":0,"dy":0,"dz":0,"dw":0});
    assert_eq!(d.call("read.sweep", &args).unwrap()["value"], "Clear");
    slide(&mut d, "Key", 0, 400);
    assert_eq!(d.call("read.sweep", &args).unwrap()["value"], "Interior");
    assert_eq!(d.call("read.contact", &args).unwrap()["value"], "Clear");
}

#[test]
fn a_finite_crossing_table_matches_the_frozen_room_and_can_be_rebaked() {
    use blockloom_four_space::contact::Motion;
    use glam::DVec4 as V;
    // This control covers a fixed straight crossing on the center line.
    // All offsets have to clear even the 24 cm grip at some instant.
    let bake = |peg_w: i32, half_w: i32| {
        (-120_i32..=120)
            .map(|w| (w - peg_w).abs() >= half_w + 24)
            .collect::<Vec<_>>()
    };
    let exercise = |room: &Space| {
        let commands = [("Shaft".to_owned(), Motion::slide(V::X * 620.))];
        (-120..=120)
            .map(|w| {
                let mut s = room
                    .edited(
                        "place",
                        &json!({"object":"Shaft","x":-320,"y":0,"z":0,"w":w}),
                    )
                    .unwrap();
                s.attempt(&commands, false, false)
                    .unwrap()
                    .is_none_or(|h| !h.kind.blocks())
            })
            .collect::<Vec<_>>()
    };
    let initial = level(false).scene;
    let edited = initial
        .edited(
            "size",
            &json!({"object":"Peg","hx":25,"hy":41,"hz":40,"hw":58}),
        )
        .unwrap()
        .edited("place", &json!({"object":"Peg","x":0,"y":0,"z":0,"w":10}))
        .unwrap();
    let baseline = bake(0, 45);
    assert_eq!(exercise(&initial), baseline);
    let answers = exercise(&edited);
    assert_eq!(answers, bake(10, 58));
    assert_eq!(
        baseline
            .iter()
            .zip(&answers)
            .filter(|(a, b)| a != b)
            .count(),
        26
    );
}

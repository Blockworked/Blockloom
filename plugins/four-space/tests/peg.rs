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

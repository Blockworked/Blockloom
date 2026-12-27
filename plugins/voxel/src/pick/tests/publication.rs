use super::*;

fn confirmed(req: &Value) -> Value {
    json!({"epoch":req["epoch"],"tick":9,"group":req["group"],"revision":req["revision"],
        "ready":true,"display":{"status":"ready","count":req["display"]["count"],"frame":18}})
}

fn gate() -> (World, Value) {
    let mut w = world();
    w.coverage.epoch = 3;
    w.grid.set([-2, 1, 1], 41);
    w.grid.set([0, 1, 1], 1);
    w.flush();
    (
        w,
        json!({"x":2.5,"y":1.125,"z":1.5,"dx":-1,"dy":0,"dz":0,"reach":6,"display":true}),
    )
}

#[test]
fn a_removed_occluder_needs_a_rendered_empty_group_before_the_next_pick() {
    let (mut w, ray) = gate();
    let select = |w: &mut World| w.surface_pick(&ray, |r| Some(confirmed(r))).unwrap();
    let first = select(&mut w);
    assert_eq!(first["cell"], json!([0, 1, 1]), "{first}");
    assert_eq!(first["display"]["groups"], 1);
    assert_eq!(first["request"]["display"], true);
    w.grid.set([0, 1, 1], 0);
    w.flush();
    let mut armed = Vec::new();
    let wait = w
        .surface_pick(&ray, |req| {
            armed.push(req["group"].clone());
            let mut proof = confirmed(req);
            if req["group"] == "chunk/0/0/0" {
                assert_eq!(req["display"]["count"], 0);
                assert_eq!(req["count"], 0);
                proof["display"]["status"] = json!("held");
            } else {
                assert_eq!(req["display"]["cover"], "section/-1/0/0");
            }
            Some(proof)
        })
        .unwrap();
    assert_eq!(armed, [json!("chunk/0/0/0"), json!("chunk/-1/0/0")]);
    assert_eq!(wait["status"], "not_ready");
    assert_eq!(wait["display"]["status"], "held");
    assert_eq!(wait["collision_ready"], true);
    let pick = select(&mut w);
    assert_eq!(pick["cell"], json!([-2, 1, 1]), "{pick}");
    assert_eq!(pick["display"]["groups"], 2);
    let before = w.checkpoint();
    let edit = json!({"pick":pick,"action":"remove"});
    let refused = w.transact("surface_edit", edit.clone(), |r| {
        let mut answer = confirmed(r);
        answer["display"]["status"] = json!("hidden");
        Some(answer)
    });
    assert_eq!(refused["status"], "not_ready");
    assert_eq!(refused["changed"], 0);
    assert_eq!(w.checkpoint(), before);
    assert_eq!(
        w.transact("surface_edit", edit, |r| Some(confirmed(r)))["status"],
        "accepted"
    );
    assert_eq!(w.grid.get([-2, 1, 1]), 0);
}

#[test]
fn display_and_fixed_readback_fail_independently_even_after_a_good_receipt() {
    let (mut w, ray) = gate();
    let first = w.surface_pick(&ray, |req| Some(confirmed(req))).unwrap();
    assert_eq!(first["status"], "hit", "{first}");
    for (field, value, reason) in [
        ("/ready", json!(false), "ready"),
        ("/tick", json!(8), "ready"),
        ("/epoch", json!(1), "stale"),
        ("/revision", json!(99), "stale"),
        ("/group", json!("chunk/0/0/01"), "stale"),
        ("/display/status", json!("pending"), "pending"),
        ("/display/frame", json!(0), "stale"),
        ("/display/count", json!(55), "stale"),
    ] {
        let result = w
            .surface_pick(&ray, |req| {
                let mut reply = confirmed(req);
                *reply.pointer_mut(field).unwrap() = value.clone();
                Some(reply)
            })
            .unwrap();
        assert_eq!(result["status"], "not_ready", "{field} {result}");
        assert_eq!(result["display"]["status"], reason);
        if reason == "ready" {
            assert_eq!(result["collision_ready"], false);
        } else if field.starts_with("/display/") {
            assert_eq!(result["collision_ready"], true);
        }
    }
    w.coverage.evict([0; 3]);
    assert_eq!(cast(&mut w, &ray)["display"]["status"], "unpublished");
    w.coverage.epoch = 0;
    assert_eq!(cast(&mut w, &ray)["display"]["status"], "unavailable");
}

#[test]
fn a_hollow_moving_member_in_front_of_a_tile_checks_its_pose_and_upload() {
    let mut w = world();
    w.coverage.epoch = 27;
    w.grid.set_shaped([0, 1, 0], 1, Shape::Slab);
    assembly::assemble(&mut w, [0, 1, 0], [0, 1, 0], "deck", Authority::Kinematic).unwrap();
    assembly::place(&mut w, 1, [0.5, 1., 3.5], 90.).unwrap();
    w.grid.set([0, 1, 6], 5);
    w.flush();
    let body = &w.assemblies[&1];
    let (position, rotation) = (body.position, body.rotation);
    let mut cast = |y, hidden, shifted| {
        let aim = json!({"x":0.5,"y":y,"z":1.25,"dx":0,"dy":0,"dz":1,"reach":7,"display":true});
        w.surface_pick(&aim, |req| {
            let mut answer = confirmed(req);
            if req["group"] == "assembly/1" {
                answer["incarnation"] = req["incarnation"].clone();
                answer["position"] = json!(if shifted { [1.5, 1., 3.5] } else { position });
                answer["rotation"] = json!(rotation);
                if hidden {
                    answer["display"]["status"] = json!("hidden");
                }
            }
            Some(answer)
        })
        .unwrap()
    };
    for (height, subject) in [(1.25, "assembly"), (1.75, "world")] {
        assert_eq!(cast(height, true, false)["status"], "not_ready");
        assert_eq!(cast(height, false, true)["status"], "not_ready");
        let target = cast(height, false, false);
        assert_eq!(target["space"], subject, "{target}");
        assert_eq!(target["display"]["groups"], 2);
    }
}

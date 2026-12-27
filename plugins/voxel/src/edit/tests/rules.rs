use super::*;

fn quarry() -> World {
    let mut w=World::new(&Settings{
        preset:"empty".into(), size:[96.,16.,16.], min_cell:[-32.,0.,0.],
        streamed:true, lighting:false, ticks:false,
        blocks:vec![r#"{"name":"ore","id":60,"tags":["mineral","hard"],"properties":{"grade":["low","high"]}}"#.into(),
        r#"{"name":"chest","id":70,"entity":{"kind":"chest","slots":4}}"#.into(),
        include_str!("../../../samples/signed-dock/assets/blocks/corner.blockdef").into()],
        ..Default::default()
    }).unwrap();
    w.generate("empty", 221).unwrap();
    for p in [[-1, 0, 0], [0; 3]] {
        w.grid.load_page(p);
        w.visible.insert(p);
    }
    w.grid.set([-1, 1, 1], 61);
    w.grid.set([0, 1, 1], 5);
    w.grid.take_dirty_tiles();
    w.pending.clear();
    w
}

fn mine() -> Value {
    json!({"version":1,"when":{"type":"ore","tags":["mineral","hard"],"state":{"grade":"high"}},"action":"remove",
        "inputs":[{"cell":[0,1,1],"material":"wood"}],
        "outputs":[{"cell":[0,1,2],"material":"glow"},{"cell":[1,1,2],"material":"glow"}]})
}

fn aim(w: &mut World) -> Value {
    w.surface_pick(
        &json!({"x":-0.5,"y":4.5,"z":1.5,"dx":0,"dy":-1,"dz":0,"reach":6}),
        |_| None,
    )
    .unwrap()
}

fn apply(w: &mut World, pick: &Value, rule: Value) -> Value {
    w.transact("surface_edit", json!({"pick":pick,"rule":rule}), |_| None)
}

#[test]
fn costs_and_outputs_share_the_pick_revision_and_undo_step() {
    let mut w = quarry();
    let initial = w.checkpoint();
    let pick = aim(&mut w);
    let first = accepted(apply(&mut w, &pick, json!(mine().to_string())));
    assert_eq!(first["changed"], 4);
    assert_eq!(first["bounds"], json!([[-1, 1, 1], [1, 1, 2]]));
    let mined = w.checkpoint();
    for (cell, id) in [
        ([-1, 1, 1], 0),
        ([0, 1, 1], 0),
        ([0, 1, 2], 7),
        ([1, 1, 2], 7),
    ] {
        assert_eq!(w.grid.get(cell), id);
    }
    assert_eq!(apply(&mut w, &pick, mine())["status"], "stale");
    assert_eq!(w.checkpoint(), mined);
    accepted(history(&mut w, "undo"));
    assert_eq!(w.checkpoint(), initial);
    assert_eq!(apply(&mut w, &pick, mine())["status"], "stale");
    accepted(history(&mut w, "redo"));
    assert_eq!(w.checkpoint(), mined);
}

#[test]
fn rules_match_registry_facts_and_reject_partial_or_unsupported_inputs() {
    let mut w = quarry();
    let initial = w.checkpoint();
    let mut pick = aim(&mut w);
    pick["block"] = json!("forged");
    pick["tags"] = json!(["forged"]);
    pick["state"] = json!({"grade":"low"});
    let mut oversized = mine();
    oversized["outputs"] = json!(vec![json!({"cell":[2,2,2],"material":"wood"}); 16]);
    let mut invalid = vec![
        json!({}),
        json!("{broken"),
        Value::Null,
        json!(" ".repeat(8193)),
        oversized,
    ];
    for (key, value) in [
        ("version", json!(2)),
        ("provider", json!("missing")),
        ("when", json!({})),
        ("when", json!({"type":"forged"})),
        ("when", json!({"type":"","tags":["mineral"]})),
        ("when", json!({"type":"ore","state":{"grade":"low"}})),
        ("when", json!({"tags":["hard","forged"]})),
        ("when", json!({"type":"ore","typo":true})),
        ("action", json!("unknown")),
        ("material", json!("wood")),
        ("material", json!("")),
        ("inputs", json!([{"cell":[0,1,1],"material":"stone"}])),
        ("inputs", json!([{"cell":[0,1,3],"material":"air"}])),
        ("outputs", json!([{"cell":[-1,1,1],"material":"glow"}])),
        ("outputs", json!([{"cell":[0,1,1],"material":"glow"}])),
        ("outputs", json!([{"cell":[1,1,1],"material":"unknown"}])),
        ("outputs", json!([{"cell":[1,1,1],"material":"7"}])),
    ] {
        let mut v = mine();
        v[key] = value;
        invalid.push(v);
    }
    for rule in invalid {
        let result = apply(&mut w, &pick, rule);
        assert_eq!(result["status"], "rejected", "{result}");
        assert_eq!(result["changed"], 0);
        assert!(result["undo"].is_null());
        assert_eq!(w.checkpoint(), initial);
    }
    assert!(w.pending.is_empty());
}

#[test]
fn rules_do_not_ignore_mixed_requests_or_unknown_inputs() {
    let mut w = quarry();
    let pick = aim(&mut w);
    let before = w.checkpoint();
    for key in [
        "action", "ops", "material", "assembly", "expected", "provider",
    ] {
        let mut args = json!({"pick":pick,"rule":mine()});
        args[key] = json!(null);
        let result = w.transact("surface_edit", args, |_| None);
        assert_eq!(result["status"], "rejected", "{key}");
        assert_eq!(w.checkpoint(), before);
    }
}

#[test]
fn occupied_and_absent_outputs_refuse_the_whole_stroke() {
    for (x, status) in [(1, "occupied"), (35, "unloaded"), (64, "outside")] {
        let mut w = quarry();
        w.grid.set([1, 1, 2], 5);
        let mut rule = mine();
        rule["outputs"][1]["cell"][0] = json!(x);
        let before = w.checkpoint();
        let pages = w.grid.resident_pages();
        let pick = aim(&mut w);
        let result = apply(&mut w, &pick, rule);
        assert_eq!(result["status"], status, "{result}");
        assert_eq!(w.checkpoint(), before);
        assert_eq!(w.grid.resident_pages(), pages);
    }
}

#[test]
fn placing_a_corner_costs_a_plank_and_the_first_chip_is_reversible() {
    let mut w = quarry();
    let start = w.checkpoint();
    let pick = aim(&mut w);
    let place = json!({"version":1,"when":{"tags":["MINERAL"]},"action":"place","material":"corner[facing=west]",
        "inputs":[{"cell":[0,1,1],"material":"wood"}]});
    let mut overlap = place.clone();
    overlap["inputs"][0]["cell"] = json!([-1, 2, 1]);
    assert_eq!(apply(&mut w, &pick, overlap)["status"], "rejected");
    assert_eq!(w.checkpoint(), start);
    let r = accepted(apply(&mut w, &pick, place));
    assert_eq!(r["changed"], 2);
    assert_eq!(w.grid.get([-1, 2, 1]), 41);
    assert_eq!(w.grid.get([0, 1, 1]), 0);
    let built = w.checkpoint();
    let pick = aim(&mut w);
    let chip =
        json!({"version":1,"when":{"type":"corner","state":{"facing":"west"}},"action":"chip"});
    accepted(apply(&mut w, &pick, chip));
    assert!(w.grid.contents([-1, 2, 1]).is_some());
    accepted(history(&mut w, "undo"));
    assert_eq!(w.checkpoint(), built);
    assert!(w.grid.contents([-1, 2, 1]).is_none());
    accepted(history(&mut w, "undo"));
    assert_eq!(w.checkpoint(), start);
}

#[test]
fn paid_edits_cannot_trade_chipped_painted_or_occupied_inputs() {
    for kind in ["carved", "painted", "storage", "shaped"] {
        let mut w = quarry();
        let cell = [0, 1, 1];
        let mut rule = mine();
        match kind {
            "storage" => {
                w.grid.set(cell, 70);
                w.entities.at(cell, 70).unwrap().add("pear", 1, 64).unwrap();
                rule["inputs"][0]["material"] = json!("chest");
            }
            "painted" => {
                w.grid
                    .set_paint_tint(cell, Some([42, 77, 125]), None)
                    .unwrap();
            }
            "shaped" => {
                w.grid.set_shaped(cell, 5, crate::Shape::Slab);
            }
            _ => {
                accepted(stroke(
                    &mut w,
                    json!([{"op":"chip","cell":cell,"region":[[0,0,0],[1,1,1]]}]),
                ));
            }
        }
        let pick = aim(&mut w);
        let before = w.checkpoint();
        let r = apply(&mut w, &pick, rule);
        assert_eq!(r["status"], "rejected", "{kind} {r}");
        assert_eq!(w.checkpoint(), before);
    }
}

#[test]
fn the_rule_checks_the_same_publication_and_cannot_be_used_as_a_raw_op() {
    let mut w = quarry();
    let mut pick = aim(&mut w);
    pick["request"]["display"] = json!(true);
    let before = w.checkpoint();
    assert_eq!(apply(&mut w, &pick, mine())["status"], "not_ready");
    let result = stroke(
        &mut w,
        json!([{"op":"consume","cell":[0,1,1],"material":"wood"}]),
    );
    assert_eq!(result["status"], "rejected");
    assert_eq!(w.checkpoint(), before);
}

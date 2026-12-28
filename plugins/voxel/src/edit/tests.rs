use super::*;
use crate::{Settings, decode_checkpoint};

mod rules;
mod stamps;

fn dock(streamed: bool) -> World {
    let mut world = World::new(&Settings {
        preset: "empty".into(),
        size: [64., 16., 16.],
        min_cell: [-32., 0., 0.],
        streamed,
        ticks: true,
        lighting: false,
        blocks: vec![
            include_str!("../../samples/signed-dock/assets/blocks/corner.blockdef").into(),
            r#"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":1}}"#.into(),
            r#"{"name":"lamp","id":30,"embed":{"into":["*"]}}"#.into(),
            r#"{"name":"chest","id":50,"entity":{"kind":"chest","slots":4}}"#.into(),
            r#"{"name":"locker","id":51,"entity":{"kind":"chest","slots":1,"stack":2}}"#.into(),
        ],
        ..Settings::default()
    })
    .unwrap();
    world.generate("empty", 0).unwrap();
    if streamed {
        for page in [[-1, 0, 0], [0; 3]] {
            world.grid.load_page(page);
            world.visible.insert(page);
        }
    }
    world.grid.take_dirty_tiles();
    world.pending.clear();
    world
}

fn stroke(world: &mut World, ops: Value) -> Value {
    world.transact("edit_batch", json!({"ops":ops}), |_| None)
}

fn history(world: &mut World, direction: &str) -> Value {
    world.transact("edit_history", json!({"direction":direction}), |_| None)
}

fn accepted(result: Value) -> Value {
    assert_eq!(result["status"], "accepted", "{result}");
    result
}

#[test]
fn reject_late_failure_without_loading_or_publishing_anything() {
    let mut w = dock(true);
    let before = w.checkpoint();
    let revision = w.grid.revision();
    let set = json!({"op":"set","cell":[-1,1,3],"material":"wood"});
    for bad in [
        json!({"op":"place","cell":[-1,1,3],"material":1}),
        json!({"op":"chip","cell":[-1,1,3],"region":[[0,0,0],[8,0,8]]}),
        json!({"op":"set","cell":[0,1,3],"material":null}),
        json!({"op":"shape","cell":[-1,1,3],"shape":"wonky"}),
        json!({"op":"set","cell":[0,1,3],"material":"corner[facing=up]"}),
        json!({"op":"set","cell":[0,1,3],"material":1.5}),
        json!({"op":"sphere","cell":[0,1,3],"material":1,"radius":500}),
        json!({"op":"box","cell":[-32,0,0],"end":[31,15,15],"material":2}),
        json!({"op":"box","cell":[i32::MIN,0,0],"end":[i32::MAX,1,1],"material":2}),
        json!({"op":"stamp","cell":[0,1,3],"blocks":[[[1,0,0],1],[[1,0,0],2]]}),
        json!({"op":"set","cell":[0,1,3],"material":1,"typo":true}),
    ] {
        let reply = stroke(&mut w, json!([set, bad]));
        assert_eq!(reply["changed"], 0, "{bad} returned {reply}");
        assert!(reply.get("effects").is_none());
        assert_eq!(w.checkpoint(), before);
    }
    for bad in [
        Value::Null,
        json!(1),
        json!({"ops":"oops"}),
        json!({"ops":[set],"expected":{"generation":999,"revision":revision}}),
    ] {
        let reply = w.transact("edit_batch", bad, |_| None);
        assert_eq!(reply["changed"], 0);
    }
    w.grid.retain_pages(&BTreeSet::from([[-1, 0, 0]]));
    let reply = stroke(
        &mut w,
        json!([set,{"op":"set","cell":[0,1,3],"material":"stone"}]),
    );
    assert_eq!(reply["status"], "unloaded");
    assert_eq!(w.grid.resident_pages(), 1);
    assert_eq!(w.grid.revision(), revision);
    assert_eq!(w.checkpoint(), before);
    assert!(
        w.partial.is_empty() && w.pending.is_empty() && w.events.is_empty() && w.relighting() == 0
    );
    assert!(w.grid.take_dirty_tiles().is_empty() && w.history.undo.is_empty());
}

#[test]
fn batch_crosses_seam_once_and_replays_after_eviction() {
    let mut w = dock(true);
    w.regions.active = true;
    let empty = w.checkpoint();
    let batch = json!([
        {"op":"box","cell":[2,5,4],"end":[-2,4,2],"material":"stone"},
        {"op":"sphere","cell":[0,5,3],"radius":1,"material":"wood"},
        {"op":"stamp","cell":[-1,6,3],"blocks":[[[0,0,0],"corner[facing=east]"],[[1,0,0],"corner[facing=north]"]]},
        {"op":"remove","cell":[1,4,2]}
    ]);
    let result = accepted(stroke(&mut w, json!(batch.to_string())));
    assert_eq!(result["changed"], 31);
    assert_eq!(result["bounds"], json!([[-2, 4, 2], [2, 6, 4]]));
    assert_eq!(result["tiles"], json!([[-1, 0, 0], [0, 0, 0]]));
    assert_eq!(
        result["effects"],
        json!([{"effect":"event","name":"voxel_edit",
        "args":[result["edit"],result["direction"],result["revision"],31]}])
    );
    assert_eq!(w.regions.pending(), 2);
    assert_eq!(w.pending.len(), 2);
    assert_eq!(w.partial.len(), 2);
    assert_eq!(w.grid.shape_name([-1, 6, 3]), "dock:corner east");
    let committed = w.checkpoint();
    w.grid.retain_pages(&BTreeSet::from([[0; 3]]));
    assert_eq!(history(&mut w, "undo")["status"], "unloaded");
    assert_eq!(w.checkpoint(), committed);
    w.grid.load_page([-1, 0, 0]);
    let undo = accepted(history(&mut w, "undo"));
    assert_eq!(undo["edit"], result["edit"]);
    assert_eq!(w.checkpoint(), empty);
    let redo = accepted(history(&mut w, "redo"));
    assert_eq!(redo["changes"], result["changes"]);
    assert_eq!(w.checkpoint(), committed);
    let (grid, ..) = decode_checkpoint(&w, committed.clone()).unwrap();
    assert_eq!(json!(grid.snapshot()), committed["grid"]);
    assert_eq!(stroke(&mut w, batch)["status"], "no_change");
}

#[test]
fn revalidation_distinguishes_an_inset_stale_cell_and_occupied_placement() {
    let mut w = dock(true);
    let cell = [-1, 1, 3];
    w.grid.set(cell, 1);
    let pick = w
        .surface_pick(
            &json!({"x":1.5,"y":1.5,"z":3.5,"dx":-1,"dy":0,"dz":0}),
            |_| None,
        )
        .unwrap();
    let place = json!({"pick":pick.to_string(),"action":"place","material":"corner[facing=south]"});
    accepted(w.transact("surface_edit", place.clone(), |_| None));
    assert_eq!(w.grid.shape_name([0, 1, 3]), "dock:corner south");
    let saved = w.checkpoint();
    assert_eq!(
        w.transact("surface_edit", place, |_| None)["status"],
        "stale"
    );
    let down = w
        .surface_pick(
            &json!({"x":0.5,"y":4,"z":3.5,"dx":0,"dy":-1,"dz":0}),
            |_| None,
        )
        .unwrap();
    assert_eq!(
        w.transact(
            "surface_edit",
            json!({"action":"place","pick":down,"material":"stone"}),
            |_| None
        )["status"],
        "no_placement_face"
    );
    assert_eq!(w.checkpoint(), saved);
    assert_eq!(
        stroke(&mut w, json!([{"op":"place","cell":cell,"material":2}]))["status"],
        "occupied"
    );
    accepted(history(&mut w, "undo"));
    let chip = w
        .surface_pick(
            &json!({"x":1.5,"y":1.5,"z":3.5,"dx":-1,"dy":0,"dz":0}),
            |_| None,
        )
        .unwrap();
    let mut forged = chip.clone();
    forged["subcell"] = json!([1, 1, 1]);
    assert_eq!(
        w.transact(
            "surface_edit",
            json!({"action":"chip","pick":forged}),
            |_| None
        )["status"],
        "stale"
    );
    accepted(
        w.transact("surface_edit", json!({"action":"chip","pick":chip}), |_| {
            None
        }),
    );
    assert_eq!(w.grid.contents(cell).unwrap().host.count(), 511);
    assert_eq!(history(&mut w, "redo")["status"], "no_change");
}

#[test]
fn wet_lamp_survives_refusal_undo_redo_and_reload() {
    let mut w = dock(true);
    let cell = [-1, 4, 4];
    let reply = accepted(stroke(
        &mut w,
        json!([
            {"op":"set","cell":cell,"material":"stone"},
            {"op":"chip","cell":cell,"region":[[2,3,2],[6,8,6]]},
            {"op":"embed","cell":cell,"region":[[2,3,2],[3,4,3]],"material":"lamp"},
            {"op":"pour","cell":cell,"sub":[4,5,4],"material":"water","amount":27}
        ]),
    ));
    assert_eq!(reply["changed"], 1);
    assert_eq!(reply["ticks"].as_array().unwrap().len(), 1);
    let saved = w.checkpoint();
    let before = w.grid.capture(cell);
    let carved = before.contents.as_ref().unwrap();
    assert_eq!(carved.water.unwrap().wet.count(), 27);
    let id = carved.parts[0].id;
    for op in [
        json!({"op":"remove","cell":cell}),
        json!({"op":"shape","cell":cell,"shape":"slab"}),
        json!({"op":"fill","cell":cell,"region":[[0,0,0],[8,8,8]]}),
    ] {
        assert_eq!(stroke(&mut w, json!([op]))["status"], "rejected");
        assert_eq!(w.checkpoint(), saved);
    }
    accepted(history(&mut w, "undo"));
    assert!(w.grid.contents(cell).is_none());
    assert_eq!(w.ticks.len(), 0);
    accepted(history(&mut w, "redo"));
    assert_eq!(w.checkpoint(), saved);
    let (mut grid, _, _, (ticks, _), ..) = decode_checkpoint(&w, saved.clone()).unwrap();
    grid.load_page([-1, 0, 0]);
    assert_eq!(grid.capture(cell), before);
    assert_eq!(ticks.len(), 1);
    accepted(stroke(
        &mut w,
        json!([
            {"op":"scoop","cell":cell,"sub":[4,5,4]},
            {"op":"unembed","cell":cell,"part":id},
            {"op":"fill","cell":cell,"region":[[2,3,2],[6,8,6]]}
        ]),
    ));
    assert!(w.grid.contents(cell).is_none());
    accepted(history(&mut w, "undo"));
    assert_eq!(w.checkpoint(), saved);
}

#[test]
fn source_ids_never_rebind_after_drain_undo_or_branching() {
    let mut w = dock(true);
    let a = [-1, 2, 3];
    let b = [2, 2, 3];
    let source = |cell: Cell| json!({"op":"source","cell":cell,"material":"water"});
    let first = accepted(stroke(&mut w, json!([source(a), source(b)])));
    assert_eq!(first["ticks"].as_array().unwrap().len(), 2);
    let old = w.grid.source_id(a).unwrap();
    let keep = w.grid.source_id(b).unwrap();
    let saved = w.checkpoint();
    assert_eq!(saved["version"], 6);
    let (grid, ..) = decode_checkpoint(&w, saved.clone()).unwrap();
    assert_eq!(grid.source_id(a), Some(old));
    for invalid in [
        json!([[a, old], [b, old]]),
        json!([[b, 0]]),
        json!([[[4, 4, 4], old]]),
        json!([[a, keep + 1]]),
    ] {
        let mut bad = saved.clone();
        bad["grid"]["sources"] = invalid;
        assert!(decode_checkpoint(&w, bad).is_err());
    }
    let aim = json!({"x":-0.5,"y":5,"z":3.5,"dx":0,"dy":-1,"dz":0,"fluids":true});
    let pick = w.surface_pick(&aim, |_| None).unwrap();
    assert_eq!(pick["fluid"]["source_id"], old);
    let drain = json!({"pick":pick,"action":"drain"});
    accepted(w.transact("surface_edit", drain.clone(), |_| None));
    assert_eq!(w.ticks.len(), 1);
    assert_eq!(w.grid.source_id(b), Some(keep));
    assert_eq!(
        w.transact("surface_edit", drain, |_| None)["status"],
        "stale"
    );
    accepted(history(&mut w, "undo"));
    assert_eq!(w.checkpoint(), saved);
    accepted(history(&mut w, "redo"));
    accepted(stroke(&mut w, json!([source(a)])));
    let id = w.grid.source_id(a).unwrap();
    assert!(id > keep);
    assert_eq!(
        stroke(&mut w, json!([{"op":"drain","cell":a,"source":old}]))["status"],
        "stale"
    );
    assert_eq!(w.grid.source_id(a), Some(id));
    accepted(history(&mut w, "undo"));
    accepted(stroke(&mut w, json!([source(a)])));
    assert!(w.grid.source_id(a).unwrap() > id);
    assert_eq!(w.grid.source_id(b), Some(keep));
    assert_eq!(history(&mut w, "redo")["status"], "no_change");
}

#[test]
fn guarded_history_restores_inventory_and_refuses_a_write_back_to_the_same_value() {
    let mut w = dock(false);
    let cell = [-1, 1, 3];
    w.grid.set(cell, 50);
    w.entities.at(cell, 50).unwrap().add("pear", 5, 64).unwrap();
    let before = w.checkpoint();
    let reply = accepted(stroke(
        &mut w,
        json!([{"op":"set","cell":cell,"material":"wood"}]),
    ));
    assert!(reply["changes"][0]["before"]["entity"].is_object());
    assert_eq!(w.entities.len(), 0);
    assert!(w.events.is_empty());
    accepted(history(&mut w, "undo"));
    assert_eq!(w.checkpoint(), before);
    accepted(history(&mut w, "redo"));
    let wood = w.grid.get(cell);
    w.grid.set(cell, 0);
    w.grid.set(cell, wood);
    assert_eq!(history(&mut w, "undo")["status"], "stale");
    assert_eq!(w.grid.get(cell), wood);
    assert_eq!(w.entities.len(), 0);
}

#[test]
fn two_holes_do_not_mark_the_ground_between_them_as_pending() {
    let mut w = dock(true);
    let page = [-1, 0, 0];
    w.coverage.epoch = 5;
    w.coverage.submit(page, 1, 1);
    let base = [-8, 0, 3];
    assert!(w.coverage.covers(page, (base, base), &mut |r| Some(json!({
        "group":r["group"],"ready":true,"tick":1,"revision":r["revision"],"epoch":5}))));
    let a = [-15, 0, 3];
    let b = [-2, 0, 3];
    accepted(stroke(
        &mut w,
        json!([
            {"op":"set","cell":a,"material":2},{"op":"set","cell":b,"material":2}
        ]),
    ));
    assert!(
        w.coverage
            .covers(page, ([-9, 0, 2], [-7, 3, 4]), &mut |_| None)
    );
    assert!(!w.coverage.covers(page, (a, a), &mut |_| None));
    assert!(!w.coverage.covers(page, (b, b), &mut |_| None));
    w.coverage.submit(page, 1, w.grid.revision());
    accepted(stroke(
        &mut w,
        json!([{"op":"set","cell":base,"material":2}]),
    ));
    assert!(!w.coverage.covers(page, (base, base), &mut |_| None));
    assert!(!w.coverage.covers(page, (b, b), &mut |_| None));
}

#[test]
fn full_mesh_queue_refuses_before_writing_and_merges_an_existing_tile() {
    let mut w = dock(true);
    for p in 1..=32 {
        w.pending.insert([p, 0, 0]);
        w.partial.insert([p, 0, 0], 255);
    }
    let saved = w.checkpoint();
    let batch = json!([{"op":"set","cell":[-3,3,3],"material":1}]);
    assert_eq!(stroke(&mut w, batch.clone())["status"], "busy");
    assert_eq!(w.checkpoint(), saved);
    assert!(w.grid.take_dirty_tiles().is_empty());
    w.pending.insert([-1, 0, 0]);
    w.partial.insert([-1, 0, 0], 2);
    accepted(stroke(&mut w, batch));
    assert_eq!(w.partial[&[-1, 0, 0]], 2);
}

#[test]
fn source_edit_undo_reload_and_drain_obey_stream_residency() {
    let mut w = dock(true);
    w.settings.tick_budget = 1;
    let left = [-1, 0, 0];
    let right = [0; 3];
    let cell = [-1, 0, 7];
    let next = [0, 0, 7];
    w.grid.retain_pages(&[left].into());
    w.visible.remove(&right);
    let make = || json!([{"op":"source","cell":cell,"material":"water"}]);
    let result = accepted(stroke(&mut w, make()));
    assert!(
        result["ticks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry[0] == json!(next))
    );
    for _ in 0..4 {
        w.tick();
    }
    assert_eq!(w.ticks.waiting(), 2);
    assert_eq!(w.grid.resident_pages(), 1);
    accepted(history(&mut w, "undo"));
    assert_eq!((w.ticks.len(), w.ticks.waiting()), (0, 0));
    accepted(history(&mut w, "redo"));
    for _ in 0..8 {
        w.tick();
    }
    let id = w.grid.source_id(cell).unwrap();
    let saved = w.checkpoint();
    let (grid, _, _, (ticks, _), ..) = decode_checkpoint(&w, saved.clone()).unwrap();
    let mut resumed = dock(true);
    resumed.settings.tick_budget = 1;
    resumed.grid = grid;
    resumed.ticks = ticks;
    resumed.grid.load_page(left);
    for _ in 0..6 {
        resumed.tick();
    }
    assert_eq!(resumed.grid.resident_pages(), 1);
    assert_eq!(resumed.ticks.waiting(), 2);
    assert_eq!(resumed.checkpoint()["grid"], saved["grid"]);
    resumed.grid.load_page(right);
    for _ in 0..3 {
        let effects = resumed.tick();
        assert!(effects.iter().all(|e| e["effect"] != "mesh"));
    }
    assert_eq!(resumed.grid.get(next), 21);
    assert!(resumed.pending.contains(&right));
    assert_eq!(resumed.grid.source_id(cell), Some(id));
    let request = || json!([{"op":"drain","cell":cell,"source":id}]);
    accepted(stroke(&mut resumed, request()));
    assert_eq!(stroke(&mut resumed, request())["status"], "stale");
    for _ in 0..256 {
        if resumed.ticks.len() == 0 {
            break;
        }
        resumed.tick();
    }
    assert_eq!(resumed.ticks.len(), 0);
    assert!(
        resumed
            .grid
            .gather([-32, 0, 0], [64, 1, 16])
            .iter()
            .all(|&block| block == 0)
    );
    assert_eq!(resumed.grid.get(next), 0);
    assert_eq!(resumed.grid.get(cell), 0);
}

fn ferry() -> World {
    use crate::assembly::{Authority, assemble};
    let mut w = dock(true);
    w.grid.set([-1, 1, 3], 40);
    w.grid.set([0, 1, 3], 50);
    w.entities
        .at([0, 1, 3], 50)
        .unwrap()
        .add("pear", 7, 64)
        .unwrap();
    w.ticks.put_back(vec![([-1, 1, 3], 20), ([0, 1, 3], 31)]);
    assemble(&mut w, [-1, 1, 3], [0, 1, 3], "edit", Authority::Kinematic).unwrap();
    w
}

fn member_edit(w: &mut World, ops: Value) -> Value {
    let version = w.assemblies[&1].version(w);
    w.transact(
        "edit_batch",
        json!({"assembly":1,"expected":version,"ops":ops}),
        |_| None,
    )
}

#[test]
fn a_different_locker_on_a_member_keeps_its_original_slots_through_docking() {
    let mut w = ferry();
    let cell = [0, 1, 3];
    let entity = w.assemblies[&1].entities[0].1.clone();
    accepted(member_edit(
        &mut w,
        json!([{"op":"set","cell":[1,0,0],"material":"locker"}]),
    ));
    let state = w.checkpoint();
    let restored = decode_checkpoint(&w, state.clone()).unwrap();
    assert_eq!(restored.4[&1].entities[0].1, entity);
    let mut broken = state;
    broken["assemblies"][0]["entities"][0][1]["items"][0]["count"] = json!(65);
    assert!(decode_checkpoint(&w, broken).is_err());
    for action in ["undo", "redo"] {
        accepted(history(&mut w, action));
        assert_eq!(w.assemblies[&1].entities[0].1, entity);
    }
    crate::assembly::dock(&mut w, 1).unwrap();
    assert_eq!(w.grid.get(cell), 51);
    assert_eq!(w.entities.peek(cell), Some(&entity));
    let (_, _, _, (_, rows), _, _) = decode_checkpoint(&w, w.checkpoint()).unwrap();
    assert_eq!(rows.peek(cell), Some(&entity));
}

#[test]
fn member_growth_and_chips_reverse_in_the_original_frame_while_sailing() {
    use crate::assembly;
    let mut w = ferry();
    let world_rev = w.grid.revision();
    let start = w.assemblies[&1].clone();
    let pick = |w: &mut World| {
        w.surface_pick(
            &json!({"x":-0.5,"y":4,"z":3.5,"dx":0,"dy":-1,"dz":0}),
            |_| None,
        )
        .unwrap()
    };
    let before = pick(&mut w);
    assert_eq!(before["assembly"], 1);
    assembly::place(&mut w, 1, [0.001, 1., 3.5], 0.).unwrap();
    let stale = w.transact(
        "surface_edit",
        json!({"pick":before,"action":"chip"}),
        |_| None,
    );
    assert_eq!(stale["status"], "stale", "{stale}");
    let current = pick(&mut w);
    let chip = accepted(w.transact(
        "surface_edit",
        json!({"pick":current.to_string(),"action":"chip"}),
        |_| None,
    ));
    assert_eq!(chip["space"], "assembly");
    assert_eq!(chip["world_revision"], world_rev);
    assert_eq!(chip["revision"], 2);
    assert_eq!(
        w.assemblies[&1]
            .restore(&w)
            .unwrap()
            .contents([0; 3])
            .unwrap()
            .host
            .count(),
        295
    );
    let grow = accepted(member_edit(
        &mut w,
        json!([
            {"op":"place","cell":[-1,-1,0],"material":"stone"},
            {"op":"chip","cell":[-1,-1,0],"region":[[2,3,2],[6,8,6]]},
            {"op":"embed","cell":[-1,-1,0],"material":"lamp","region":[[2,3,2],[3,4,3]]},
            {"op":"pour","cell":[-1,-1,0],"material":"water","sub":[4,5,4],"amount":27},
            {"op":"shape","cell":[0,0,0],"shape":"force_cube"}
        ]),
    ));
    assert_eq!(grow["shift"], json!([1, 1, 0]));
    let installed = w.assemblies[&1].clone();
    assert_eq!(installed.entities[0].0, [2, 1, 0]);
    assert_eq!(installed.entities[0].1.count("pear"), 7);
    assert_eq!(installed.ticks, vec![([1, 1, 0], 20), ([2, 1, 0], 31)]);
    assert_eq!(
        installed
            .restore(&w)
            .unwrap()
            .contents([0; 3])
            .unwrap()
            .volume(),
        27
    );
    assert_eq!(installed.pivot, [2., 1., 0.5]);
    let grown = json!(installed.grid);
    let save = w.checkpoint();
    assert_eq!(
        member_edit(&mut w, json!([{"op":"remove","cell":[0,0,0]}]))["status"],
        "rejected"
    );
    assert_eq!(w.checkpoint(), save);
    let (_, _, _, _, reload, _) = decode_checkpoint(&w, save).unwrap();
    assert_eq!(json!(reload[&1].grid), grown);
    assembly::motion(&mut w, 1, [1., 0., 0.], 90.).unwrap();
    assembly::tick(&mut w, 1.);
    let pose = w.assemblies[&1].position;
    accepted(stroke(
        &mut w,
        json!([{"op":"set","cell":[5,1,5],"material":"wood"}]),
    ));
    accepted(history(&mut w, "undo"));
    assert_eq!(
        accepted(history(&mut w, "undo"))["shift"],
        json!([-1, -1, 0])
    );
    accepted(history(&mut w, "undo"));
    let undone = &w.assemblies[&1];
    assert_eq!(undone.position, pose);
    assert_eq!(undone.pivot, start.pivot);
    assert_eq!(undone.ticks, start.ticks);
    assert_eq!(undone.entities, start.entities);
    assert_eq!(
        undone.restore(&w).unwrap().shape_name([0; 3]),
        "dock:corner south"
    );
    accepted(history(&mut w, "redo"));
    assert_eq!(
        accepted(history(&mut w, "redo"))["changes"],
        grow["changes"]
    );
    assert_eq!(json!(w.assemblies[&1].grid), grown);
    accepted(history(&mut w, "redo"));
    assert_eq!(w.grid.get([5, 1, 5]), 5);
    assert_eq!(w.grid.get([-1, 1, 3]), 0);
}

#[test]
fn member_edits_protect_bearings_and_never_cross_identities() {
    use crate::assembly;
    let mut w = ferry();
    let version = w.assemblies[&1].version(&w);
    let op = json!({"op":"set","cell":[2,0,0],"material":"wood"});
    for args in [
        json!({"assembly":1,"ops":[op]}),
        json!({"assembly":1,"expected":{"revision":1},"ops":[op]}),
        json!({"expected":version,"ops":[op]}),
    ] {
        assert_ne!(
            w.transact("edit_batch", args, |_| None)["status"],
            "accepted"
        );
    }
    accepted(member_edit(&mut w, json!([op])));
    let old = w.transact(
        "edit_batch",
        json!({"assembly":1,"expected":version,"ops":[op]}),
        |_| None,
    );
    assert_eq!(old["status"], "stale");
    assembly::socket(&mut w, 1, "pivot", [2, 0, 0], [2.5, 0., 0.5], [0., 1., 0.]).unwrap();
    let state = w.checkpoint();
    let both = json!([{"op":"remove","cell":[1,0,0]},{"op":"remove","cell":[2,0,0]}]);
    assert_eq!(member_edit(&mut w, both)["status"], "bearing");
    // Adding the socket invalidates the older undo frame before checking bearings.
    assert_eq!(history(&mut w, "undo")["status"], "stale");
    assert_eq!(w.checkpoint(), state);
    assembly::remove_socket(&mut w, 1, "pivot").unwrap();
    let detached = accepted(member_edit(&mut w, json!([{"op":"remove","cell":[1,0,0]}])));
    assert_eq!(
        detached["changes"][0]["before"]["entity"]["items"][0]["count"],
        7
    );
    assert!(w.assemblies[&1].entities.is_empty());
    accepted(history(&mut w, "undo"));
    assert_eq!(w.assemblies[&1].entities[0].1.count("pear"), 7);
    assembly::split(&mut w, 1, 0, 2, "end").unwrap();
    let split = w.checkpoint();
    assert_eq!(history(&mut w, "undo")["status"], "stale");
    assert_eq!(w.checkpoint(), split);
    assert_eq!(w.grid.get([2, 0, 0]), 0);
}

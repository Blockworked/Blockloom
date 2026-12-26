use super::*;
use crate::{Settings, decode_checkpoint};

fn build(streamed: bool) -> World {
    let mut world = World::new(&Settings {
        preset:"empty".into(), size:[64.,16.,64.],min_cell:[-32.,0.,-32.],
        origin:[5.,2.,-1.],streamed,lighting:false,ticks:true,
        blocks:vec![
            include_str!("../../samples/signed-dock/assets/blocks/corner.blockdef").into(),
            include_str!("../../samples/signed-dock/assets/blocks/wedge.blockdef").into(),
            r#"{"name":"chest","id":50,"entity":{"kind":"chest","slots":3}}"#.into(),
            r#"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":3}}"#.into(),
            r#"{"name":"sandbag","id":55,"falls":true}"#.into(),
            r#"{"name":"fixed","id":60,"model":{"kind":"solid_v1","id":"dock:fixed","revision":1,"wedge":true,"facing":"east"}}"#.into(),
        ],..Settings::default()
    }).unwrap();
    world.generate("empty", 0).unwrap();
    if streamed {
        for x in -1..=0 {
            for z in -1..=0 {
                let page = [x, 0, z];
                world.grid.load_page(page);
                world.visible.insert(page);
            }
        }
    }
    world
}

#[test]
fn shifted_corner_and_wedge_turn_grow_split_and_dock_without_flattening() {
    let mut w = build(false);
    w.shift = [-8, 0, 6];
    for (x, id) in [(-2, 40), (-1, 46), (0, 41), (1, 5)] {
        w.grid.set([x, 1, -2], id);
    }
    w.grid.reshape_named([0, 1, -2], "force_cube").unwrap();
    let color = [7, 19, 57];
    w.grid
        .set_paint_tint([1, 1, -2], Some(color), None)
        .unwrap();
    let result = assemble(
        &mut w,
        [-2, 1, -2],
        [1, 1, -2],
        "test",
        Authority::Kinematic,
    )
    .unwrap();
    let mesh = result["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "assembly/1")
        .unwrap();
    assert_eq!(mesh["collider_kind"], "trimesh");
    assert_eq!(w.assemblies[&1].position, [13., 3., -8.5]);
    let hit = w
        .surface_pick(
            &json!({"x":11.5,"y":6.,"z":-8.5,"dx":0,"dy":-1,"dz":0,"reach":5}),
            |_| None,
        )
        .unwrap();
    assert_eq!(hit["assembly"], 1);
    assert_eq!(hit["distance"], 2.75);
    let grow = set(&mut w, 1, [-1, 0, 0], 1, None).unwrap();
    assert_eq!(grow["shift"], json!([1, 0, 0]));
    let err = w.checkpoint();
    assert!(set(&mut w, 1, [i32::MIN, 0, 0], 1, None).is_err());
    assert_eq!(w.checkpoint(), err);
    place(&mut w, 1, [13., 3., -8.5], 90.).unwrap();
    let (_, _, _, _, bodies, _) = decode_checkpoint(&w, w.checkpoint()).unwrap();
    w.replace_assemblies(bodies).unwrap();
    split(&mut w, 1, 0, 3, "high").unwrap();
    let low = dock(&mut w, 1).unwrap();
    let high = dock(&mut w, 2).unwrap();
    assert_eq!(low["docked"], 3);
    assert_eq!(high["docked"], 2);
    assert_eq!(w.grid.shape_name([0, 1, 0]), "dock:corner east");
    assert_eq!(w.grid.shape_name([0, 1, -1]), "dock:roof west");
    assert_eq!(w.grid.get([0, 1, -2]), 40);
    assert_eq!(
        w.grid.shape_override([0, 1, -2]).as_deref(),
        Some("force_cube")
    );
    assert_eq!(w.grid.paint_tint_rgb8([0, 1, -3]), Some(color));
    assert!(w.grid.paint_version([0, 1, -3]) > 0);
    let (grid, ..) = decode_checkpoint(&w, w.checkpoint()).unwrap();
    w.grid = grid;
    let data = assemble(&mut w, [0, 1, -3], [0, 1, 1], "again", Authority::Kinematic).unwrap();
    assert_eq!(data["cells"], 5);
    let local = w.assemblies[&3].restore(&w).unwrap();
    assert_eq!(local.shape_name([0, 0, 3]), "dock:corner east");
    assert_eq!(local.paint_tint_rgb8([0; 3]), Some(color));
}

#[test]
fn missing_page_failed_mesh_and_blocked_return_leave_inventory_ticks_and_history_alone() {
    let mut w = build(true);
    let (chest, weight) = ([-1, 2, 4], [0, 2, 4]);
    w.grid.set(chest, 50);
    w.entities
        .at(chest, 50)
        .unwrap()
        .add("rope", 8, 64)
        .unwrap();
    w.grid.set(weight, 55);
    w.ticks.put_back(vec![(weight, 97), ([1, 2, 4], 50)]);
    w.flush();
    let before = w.checkpoint();
    w.grid.retain_pages(&BTreeSet::from([[-1, 0, 0]]));
    let lift = |w: &mut World| assemble(w, chest, weight, "carry", Authority::Kinematic);
    assert!(lift(&mut w).is_err());
    assert_eq!(w.checkpoint(), before);
    assert_eq!(w.grid.resident_pages(), 1);
    w.grid.load_page([0; 3]);
    let old = w.voxel;
    w.voxel = f32::INFINITY;
    assert!(lift(&mut w).is_err());
    w.voxel = old;
    assert_eq!(w.checkpoint(), before);
    assert_eq!(w.next_assembly, 1);
    let lifted = lift(&mut w).unwrap();
    assert_eq!(lifted["id"], 1);
    assert!(w.pending.is_empty());
    assert_eq!(w.ticks.due_at(weight), None);
    assert_eq!(w.ticks.due_at([1, 2, 4]), Some(50));
    w.grid.retain_pages(&BTreeSet::from([[-1, 0, 0]]));
    let unavailable = w.checkpoint();
    assert!(dock(&mut w, 1).is_err());
    assert_eq!(w.checkpoint(), unavailable);
    w.grid.load_page([0; 3]);
    w.grid.set(weight, 20);
    let wet = w.checkpoint();
    assert!(dock(&mut w, 1).is_err());
    assert_eq!(w.checkpoint(), wet);
    w.grid.set(weight, 0);
    w.ticks.now = 10;
    dock(&mut w, 1).unwrap();
    assert_eq!(w.ticks.due_at(weight), Some(107));
    assert_eq!(w.ticks.due_at([1, 2, 4]), Some(50));
    assert_eq!(w.entities.peek(chest).unwrap().count("rope"), 8);
    assert!(w.pending.is_empty());
}

#[test]
fn missing_facing_and_out_of_range_anchors_refuse_whole_docks() {
    let mut w = build(false);
    w.grid.set([0; 3], 40);
    w.grid.set([1, 0, 0], 60);
    assemble(&mut w, [0; 3], [1, 0, 0], "angled", Authority::Kinematic).unwrap();
    let origin = w.assemblies[&1].position;
    for (position, angle) in [(origin, 90.), ([f32::MAX; 3], 0.)] {
        place(&mut w, 1, position, angle).unwrap();
        let before = w.checkpoint();
        assert!(dock(&mut w, 1).is_err());
        assert_eq!(w.checkpoint(), before);
    }
    place(&mut w, 1, origin, 0.).unwrap();
    dock(&mut w, 1).unwrap();
    assert_eq!(w.grid.get([1, 0, 0]), 60);
}

#[test]
fn admission_bounds_and_journal_follow_occupied_cells_only() {
    let mut w = build(true);
    w.settings.pages_per_tick = 1;
    w.sync.journal = Some(Vec::new());
    for x in [-20, -8, 8, 20] {
        for z in [-20, -8, 8, 20] {
            w.grid.set([x, 1, z], 5);
        }
    }
    w.grid.take_dirty_tiles();
    let before = w.checkpoint();
    assert!(
        assemble(
            &mut w,
            [-20, 1, -20],
            [20, 1, 20],
            "wide",
            Authority::Kinematic
        )
        .is_err()
    );
    assert_eq!(w.checkpoint(), before);
    assert!(w.sync.journal.as_ref().unwrap().is_empty());
    w.settings.pages_per_tick = 2;
    assemble(
        &mut w,
        [-20, 1, -20],
        [20, 1, 20],
        "wide",
        Authority::Kinematic,
    )
    .unwrap();
    assert_eq!(w.sync.journal.as_ref().unwrap().len(), 16);
    assert!(w.pending.is_empty());
    dock(&mut w, 1).unwrap();
    assert_eq!(w.sync.journal.as_ref().unwrap().len(), 32);
    assert_eq!(w.next_assembly, 2);
}

#[test]
fn shaped_transfer_invalidates_even_a_return_to_the_undo_baseline() {
    let mut w = build(false);
    let args = json!({"ops":[{"op":"set","cell":[0,0,0],"material":"corner[facing=west]"}]});
    let edit = w.transact("edit_batch", args, |_| None);
    assert_eq!(edit["status"], "accepted");
    assemble(&mut w, [0; 3], [0; 3], "round", Authority::Kinematic).unwrap();
    dock(&mut w, 1).unwrap();
    let undo = w.transact("edit_history", json!({"direction":"undo"}), |_| None);
    assert_eq!(undo["status"], "stale");
    assert_eq!(w.grid.shape_name([0; 3]), "dock:corner west");
}

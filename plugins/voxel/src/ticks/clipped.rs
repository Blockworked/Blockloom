//! A clipped brush and its in-world equivalent must wake the same blocks.
use super::*;
use crate::{Settings, Value, Voxel, World, json, parse_checkpoint};

mod cost;

fn fill(start: i32, end: i32, streamed: bool) -> (Value, World) {
    let mut w = World::new(&Settings {
        preset: "empty".into(),
        size: [32., 8., 32.],
        blocks: vec![r#"{"name":"sand","falls":true}"#.into()],
        streamed,
        random_tick_speed: 0,
        ..Settings::default()
    })
    .unwrap();
    w.generate("empty", 0).unwrap();
    if streamed {
        w.grid.load_page([0; 3]);
        w.visible.insert([0; 3]);
    }
    w.fill_box([0; 3], [31, 0, 31], 1).unwrap();
    w.flush();
    let mut plugin = Voxel {
        world: Some(w),
        ..Default::default()
    };
    let result = plugin
        .fill(&json!({"x1":start,"y1":4,"z1":1,"x2":end,"y2":4,"z2":1,"material":"sand"}))
        .unwrap();
    (result, plugin.world.unwrap())
}

#[test]
fn sand_at_a_clipped_edge_falls_on_schedule_even_after_reopening() {
    for streamed in [false, true] {
        let (control, mut exact) = fill(0, 0, streamed);
        let (left, mut clipped) = fill(-120000, 0, streamed);
        let (right, mut reversed) = fill(0, -120000, streamed);
        assert_eq!(control["changed"], 1);
        assert!(left == control && right == control);
        assert_eq!(exact.ticks.queue.due, BTreeMap::from([([0, 4, 1], 2)]));
        let mut paths = [Vec::new(), Vec::new(), Vec::new()];
        for tick in 0..=12i32 {
            let mut effects = None;
            for (i, w) in [&mut exact, &mut clipped, &mut reversed]
                .into_iter()
                .enumerate()
            {
                if tick != 0 {
                    let mut moved = w.tick();
                    if streamed {
                        moved.extend(w.flush());
                    }
                    if i == 0 {
                        effects = Some(moved);
                    } else {
                        let before = effects.as_ref().unwrap();
                        assert_eq!(before.len(), moved.len(), "step {tick}");
                        for (old, new) in before.iter().zip(moved) {
                            if i == 2 {
                                assert!(old == &new);
                            }
                            // Reopening assigns the same geometry a fresh collider incarnation.
                            for key in [
                                "effect",
                                "name",
                                "positions",
                                "indices",
                                "colors",
                                "collider",
                                "collider_kind",
                            ] {
                                assert!(old[key] == new[key], "{key} at step {tick}");
                            }
                        }
                    }
                }
                let y = (1..8).find(|&y| w.grid.get([0, y, 1]) == 4).unwrap();
                if tick % 2 == 0 {
                    paths[i].push(y);
                }
                if tick == 1 && i == 1 {
                    let saved = w.checkpoint();
                    parse_checkpoint(w, saved.clone())
                        .unwrap()
                        .install(w)
                        .unwrap();
                    assert_eq!(w.checkpoint(), saved);
                    if streamed {
                        w.grid.load_page([0; 3]);
                        w.visible.insert([0; 3]);
                        w.flush();
                    }
                }
            }
            assert_eq!(
                clipped.ticks.queue.due, exact.ticks.queue.due,
                "step {tick}"
            );
            assert_eq!(reversed.ticks.queue.due, exact.ticks.queue.due);
            assert_eq!(json!(clipped.grid.snapshot()), json!(exact.grid.snapshot()));
            assert_eq!(
                json!(reversed.grid.snapshot()),
                json!(exact.grid.snapshot())
            );
        }
        assert_eq!(paths, std::array::from_fn(|_| vec![4, 3, 2, 1, 1, 1, 1]));
        assert_eq!(clipped.ticks.len(), 0);
        assert_eq!(clipped.grid.resident_pages(), exact.grid.resident_pages());
    }
}

#[test]
fn journal_records_only_addressable_cells_and_keeps_empty_neighbors_awake() {
    let (_, mut w) = fill(0, 0, false);
    w.sync.journal = Some(Vec::new());
    w.ticks = Ticks::default();
    w.touch([-1, 4, 1], [-120000, 4, 1]);
    assert_eq!(w.ticks.queue.due, BTreeMap::from([([0, 4, 1], 2)]));
    assert!(
        w.sync.journal.as_ref().unwrap().is_empty(),
        "{} outside cells",
        w.sync.journal.as_ref().unwrap().len()
    );
    w.touch([-120000, 4, 1], [0, 4, 1]);
    assert!(w.sync.journal.as_ref().unwrap().as_slice() == [[0, 4, 1, 4]]);
}

fn rules() -> TickRules {
    TickRules::new(
        &Registry::parse(&[
            r#"{"name":"sand","falls":true}"#.into(),
            r#"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":3}}"#.into(),
        ])
        .unwrap(),
    )
    .unwrap()
}

#[test]
fn signed_edges_keep_the_in_world_subset_of_the_original_order() {
    let rules = rules();
    for origin in [-32, 0] {
        let mut grid = Grid::with_bounds([origin; 3], [3; 3]);
        let offset = |p: Cell| p.map(|c| origin + c);
        let mut candidates = Vec::new();
        for x in 0..3 {
            for y in 0..3 {
                for z in 0..3 {
                    let at = offset([x, y, z]);
                    grid.set(at, 4);
                    candidates.push(at);
                }
            }
        }
        for a in -2..=4 {
            for b in -2..=4 {
                for c in -2..=4 {
                    let p = offset([a, b, c]);
                    let q = offset([c, a, b]);
                    let lo = [0, 1, 2].map(|i| p[i].min(q[i]));
                    let hi = [0, 1, 2].map(|i| p[i].max(q[i]));
                    let expected = candidates
                        .iter()
                        .filter(|at| (0..3).all(|i| (lo[i] - 1..=hi[i] + 1).contains(&at[i])))
                        .copied()
                        .collect::<Vec<_>>();
                    let mut ticks = Ticks::default();
                    ticks.touch(&rules, &grid, lo, hi);
                    assert_eq!(
                        ticks.queue.due.keys().copied().collect::<Vec<_>>(),
                        expected
                    );
                    assert!(ticks.queue.due.values().all(|&at| at == 2));
                }
            }
        }
        for p in [offset([-1, 1, 1]), offset([3, 1, 1])] {
            let mut ticks = Ticks::default();
            ticks.touch(&rules, &grid, p, p);
            assert_eq!(ticks.len(), 9);
        }
        let mut ticks = Ticks::default();
        ticks.touch(&rules, &grid, [i32::MIN; 3], [i32::MAX; 3]);
        assert_eq!(ticks.len(), 27);
        ticks.touch(&rules, &grid, [i32::MAX; 3], [i32::MAX; 3]);
        assert_eq!(ticks.len(), 27);
    }
}

#[test]
fn fluid_carves_earlier_deadlines_and_queue_limit_keep_their_order() {
    let rules = rules();
    let mut grid = Grid::new([32, 8, 32]);
    let pocket = [0, 3, 0];
    grid.set(pocket, 1);
    grid.carve(pocket, crate::grid::Mask::block([0, 4, 0], [8; 3]), None)
        .unwrap();
    grid.pour(pocket, [0, 4, 0], 20, 96, None).unwrap();
    grid.set([0, 3, 1], 20);
    grid.set([0, 4, 0], 4);
    let mut ticks = Ticks::default();
    ticks.schedule([0, 3, 1], 1);
    ticks.touch(&rules, &grid, [-120000, 4, 0], [0, 4, 0]);
    assert_eq!(
        ticks.queue.due,
        BTreeMap::from([(pocket, 3), ([0, 3, 1], 1), ([0, 4, 0], 2)])
    );
    let mut full = Ticks::default();
    let mut large = Grid::new([512, 512, 2]);
    for x in 0..512 {
        for y in 0..512 {
            if (x, y) != (0, 0) {
                full.schedule([x, y, 1], 4);
            }
        }
    }
    large.set([0, 2, 0], 4);
    large.set([0, 1, 0], 4);
    large.set([0, 2, 1], 4);
    full.touch(&rules, &large, [-120000, 2, 0], [0, 2, 0]);
    assert_eq!(full.len(), MAX_QUEUED);
    assert_eq!(full.queue.due.get(&[0, 1, 0]), Some(&2));
    assert_eq!(full.queue.due.get(&[0, 2, 0]), None);
    assert_eq!(full.queue.due.get(&[0, 2, 1]), Some(&2));
}

#[test]
fn missing_pages_and_true_oversize_respect_play_bounds_and_limits() {
    let rules = rules();
    let mut grid = Grid::new([200000, 8, 32]);
    grid.stream("empty", 1);
    let mut ticks = Ticks::default();
    ticks.touch(&rules, &grid, [1, 4, 1], [120001, 4, 1]);
    assert_eq!(ticks.len(), 0);
    ticks.touch(&rules, &grid, [-120000, 4, 1], [0, 4, 1]);
    assert_eq!(ticks.len(), 18);
    assert!(ticks.queue.due.values().all(|&t| t == 1));
    assert_eq!(grid.resident_pages(), 0);
    let mut grid = Grid::new([16384, crate::worldgen::TALL, 16384]);
    grid.stream("infinite", 1);
    assert!(grid.endless());
    let mut ticks = Ticks::default();
    let edge = -(1 << 30);
    ticks.touch(&rules, &grid, [i32::MIN, 80, -20], [edge, 80, -20]);
    assert_eq!(ticks.len(), 18);
    assert!(ticks.queue.due.keys().all(|&c| grid.contains(c)));
    assert_eq!(grid.resident_pages(), 0);
    let mut idle = Ticks::default();
    idle.touch(
        &TickRules::default(),
        &grid,
        [edge, 80, -20],
        [edge, 80, -20],
    );
    assert_eq!(idle.len(), 0);
}

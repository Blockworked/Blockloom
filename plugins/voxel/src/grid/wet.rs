//! A request must name the first wet cell in x, y, z order, across every kind of edit.
use super::*;
use crate::{Settings, Voxel, World, json};
use std::{hint::black_box, time::Instant};

type Cell = [i32; 3];

fn verify(grid: &Grid) {
    let mut points = vec![[i32::MIN; 3], [i32::MAX; 3], [0; 3]];
    for x in [-34, -33, -32, -31, -1, 0, 1, 30, 31, 32, 33] {
        for y in [0, 2, 7] {
            for z in [0, 1, 6] {
                points.push([x, y, z]);
            }
        }
    }
    for &a in &points {
        for &b in &points {
            assert_eq!(grid.wet_in(a, b), scan(grid, a, b), "{a:?} through {b:?}");
        }
    }
}

#[test]
fn first_wet_cell_matches_the_full_scan_across_transfers_and_edits() {
    let mut g = Grid::with_bounds([-64, 0, 0], [128, 8, 8]);
    verify(&g);
    let a = [-33, 2, 1];
    let b = [-32, 2, 1];
    let sub = [2, 4, 2];
    for at in [a, b, [-32, 7, 1], [0, 2, 6], [31, 2, 1], [32, 2, 1]] {
        g.set(at, 1);
        g.carve(at, Mask::block([1, 4, 1], [7, 8, 7]), None)
            .unwrap();
        if at != b {
            g.pour(at, sub, 20, 36, None).unwrap();
        }
    }
    verify(&g);
    assert_eq!(g.wet_in(b, [31, 2, 1]), Some([31, 2, 1]));
    let rev = g.contents(b).unwrap().revision;
    g.set_water(b, Some(wet()));
    assert_eq!(g.contents(b).unwrap().revision, rev);
    assert_eq!(g.wet_in(b, [31, 2, 1]), Some(b));
    verify(&g);
    let copy = Grid::restore(g.snapshot(), 20).unwrap();
    verify(&copy);
    assert_eq!(copy.wet_in(b, b), Some(b));
    g.drain(b, sub, None).unwrap();
    assert_eq!(g.wet_in(b, b), None);
    let saved = g.take_contents(a).unwrap();
    g.set(a, 0);
    g.put_contents(b, saved);
    verify(&g);
    g.set(b, 0);
    assert_eq!(g.wet_in(b, b), None);
    g.apply_section(&copy.section_record([-1, 0, 0]), 20)
        .unwrap();
    assert_eq!(g.wet_in(b, b), Some(b));
    verify(&g);
    g.clear();
    verify(&g);
}

#[test]
fn an_evicted_pocket_still_protects_water_and_distant_edits_are_allowed() {
    let mut w = World::new(&Settings {
        preset: "empty".into(),
        size: [96., 8., 8.],
        min_cell: [-64., 0., 0.],
        streamed: true,
        blocks: vec![r#"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":3}}"#.into()],
        ..Default::default()
    })
    .unwrap();
    w.generate("empty", 0).unwrap();
    w.grid.load_page([-2, 0, 0]);
    w.grid.load_page([-1, 0, 0]);
    for x in [-32, -33] {
        let at = [x, 2, 1];
        w.grid.set(at, 1);
        w.grid
            .carve(at, Mask::block([1, 4, 1], [7, 8, 7]), None)
            .unwrap();
        w.grid.pour(at, [2, 4, 2], 20, 36, None).unwrap();
    }
    w.grid.retain_pages(&BTreeSet::new());
    let state = w.checkpoint();
    assert_eq!(w.grid.resident_pages(), 0);
    let error = crate::dry(&w, [-33, 0, 0], [0, 7, 7]).unwrap_err();
    assert_eq!(
        error.message,
        "the cell at -33 2 1 holds water that would spill; drain it first"
    );
    assert!(crate::dry(&w, [-32, 0, 2], [0, 7, 7]).is_ok());
    assert_eq!(w.checkpoint(), state);
    assert_eq!(w.grid.resident_pages(), 0);
    verify(&w.grid);
}

fn scan(grid: &Grid, lo: Cell, hi: Cell) -> Option<Cell> {
    grid.contents
        .iter()
        .find(|(at, c)| c.water.is_some() && (0..3).all(|i| (lo[i]..=hi[i]).contains(&at[i])))
        .map(|(&at, _)| at)
}

fn cell(index: i32, flip: bool) -> Cell {
    let x = index / 1000;
    let y = (index / 100) % 10;
    let z = index % 100;
    if flip { [z - 64, y, x] } else { [x - 64, y, z] }
}

fn history(n: i32, flip: bool) -> World {
    let mut w = World::new(&Settings {
        min_cell: [-64., 0., 0.],
        size: [160., 16., 160.],
        preset: "empty".into(),
        lighting: false,
        blocks: vec![r#"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":3}}"#.into()],
        ..Default::default()
    })
    .unwrap();
    for i in 0..n {
        let at = cell(i, flip);
        w.grid.set(at, 1);
        w.grid
            .carve(at, Mask::block([1, 4, 1], [7, 8, 7]), None)
            .unwrap();
    }
    assert_eq!(w.grid.carved_cells(), n as usize);
    w
}

fn wet() -> Pool {
    Pool {
        family: 20,
        wet: Mask::block([1, 4, 1], [7, 5, 7]),
    }
}

#[test]
#[ignore = "paired costs of wet checks and complete edits with large histories"]
fn cost() {
    for flip in [false, true] {
        for n in [0, 1000, 10000, 100000] {
            let mut m = Voxel {
                world: Some(history(n, flip)),
                ..Default::default()
            };
            for percent in [0, 1, 100] {
                if n == 0 && percent != 0 {
                    continue;
                }
                let w = m.world.as_mut().unwrap();
                if let Some(stride) = 100usize.checked_div(percent) {
                    for i in (0..n).step_by(stride) {
                        w.grid.set_water(cell(i, flip), Some(wet()));
                    }
                }
                w.grid.take_dirty_tiles();
                w.grid.take_edited();
                w.grid.take_lod_changes();
                let grid = &w.grid;
                let first = cell(0, flip);
                let last = cell(n - 1, flip);
                let other = [84, 4, 132];
                for (kind, a, b) in [
                    ("far", other, other),
                    ("first", first, first),
                    ("last", last, last),
                    ("near", [-10, 0, 17], [-9, 4, 21]),
                    ("wide", [-64, 0, 112], [35, 9, 112]),
                    ("all", [i32::MIN; 3], [i32::MAX; 3]),
                ] {
                    let expected = scan(grid, a, b);
                    let repeat = if n == 0 || expected == Some(first) {
                        512
                    } else if n <= 1000 {
                        16
                    } else {
                        1
                    };
                    let mut pair = [vec![], vec![]];
                    for i in 0..31 {
                        for side in [i % 2, 1 - i % 2] {
                            let guard = black_box([scan, Grid::wet_in][side]);
                            let start = Instant::now();
                            let mut result = None;
                            for _ in 0..repeat {
                                result = black_box(guard(grid, black_box(a), black_box(b)));
                            }
                            pair[side].push(start.elapsed().as_secs_f64() * 1e9 / repeat as f64);
                            assert_eq!(result, expected);
                        }
                    }
                    for (id, t) in pair.iter_mut().enumerate() {
                        report(&format!("{flip} {n} {percent} {kind} {id}"), t);
                    }
                }
                let mut t = Vec::new();
                for i in 0..31 {
                    let args =
                        json!({"x":84,"y":4,"z":132,"material":if i%2==0 {"stone"} else {"air"}});
                    let start = Instant::now();
                    let value = m.set(&args).unwrap();
                    t.push(start.elapsed().as_secs_f64() * 1e9);
                    assert_eq!(value["changed"], 1);
                }
                m.set(&json!({"x":84,"y":4,"z":132,"material":"air"}))
                    .unwrap();
                report(&format!("{flip} {n} {percent} edit 2"), &mut t);
            }
        }
    }
}

fn report(label: &str, t: &mut [f64]) {
    let first = t[0];
    t[1..].sort_by(f64::total_cmp);
    println!("wet {label} {first:.2} {:.2} {:.2}", t[15], t[29]);
}

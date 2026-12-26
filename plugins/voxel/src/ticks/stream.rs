//! Scheduled work stops at an unloaded page and resumes under the same budget.

use super::*;
use crate::grid::Mask;
use blockloom_plugin_sdk::json;

const LEFT: Cell = [-1, 0, 0];
const RIGHT: Cell = [0; 3];

fn rules() -> TickRules {
    let registry = Registry::parse(&[
        r#"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":1}}"#.into(),
        r#"{"name":"sand","falls":true}"#.into(),
    ])
    .unwrap();
    TickRules::new(&registry).unwrap()
}

fn channel() -> Grid {
    let mut grid = Grid::with_bounds([-32, 0, 0], [64, 8, 16]);
    grid.stream("empty", 42);
    for page in [LEFT, RIGHT] {
        grid.load_page(page);
    }
    for x in -32..32 {
        for z in [6, 7, 8] {
            grid.set([x, 0, z], 1);
            if z != 7 {
                grid.set([x, 1, z], 1);
            }
        }
    }
    grid
}

fn run(ticks: &mut Ticks, rules: &TickRules, grid: &mut Grid, steps: usize, budget: usize) {
    for _ in 0..steps {
        ticks.step(rules, grid, 42, &[LEFT, RIGHT], 0, budget);
    }
}

fn reopen(ticks: &Ticks) -> Ticks {
    crate::serde_json_from(json!(ticks)).unwrap()
}

#[test]
fn source_waits_for_signed_neighbor_and_recovers_after_a_checkpoint() {
    let rules = rules();
    let make = || {
        let mut grid = channel();
        grid.set([-1, 1, 7], 20);
        let mut ticks = Ticks::default();
        ticks.touch(&rules, &grid, [-1, 1, 7], [-1, 1, 7]);
        (grid, ticks)
    };
    let (mut control, mut full) = make();
    run(&mut full, &rules, &mut control, 128, 1);
    assert_eq!(control.get([0, 1, 7]), 21);
    assert_eq!(full.len(), 0);
    let (mut grid, mut ticks) = make();
    grid.retain_pages(&[LEFT].into());
    let before = json!(grid.snapshot());
    run(&mut ticks, &rules, &mut grid, 40, 1);
    assert_eq!(ticks.waiting(), 1);
    assert_eq!(ticks.len(), 1);
    assert_eq!(json!(grid.snapshot()), before);
    assert_eq!(grid.resident_pages(), 1);
    grid.set([-14, 4, 8], 4);
    ticks.touch(&rules, &grid, [-14, 4, 8], [-14, 4, 8]);
    run(&mut ticks, &rules, &mut grid, 30, 1);
    assert_eq!(grid.get([-14, 2, 8]), 4);
    assert_eq!(ticks.waiting(), 1);
    grid.set([-14, 2, 8], 0);
    let saved = json!(ticks);
    ticks = reopen(&ticks);
    assert_eq!(json!(ticks), saved);
    run(&mut ticks, &rules, &mut grid, 3, 1);
    assert_eq!(ticks.waiting(), 1);
    grid.load_page(RIGHT);
    run(&mut ticks, &rules, &mut grid, 128, 1);
    assert_eq!(ticks.len(), 0);
    assert_eq!(
        grid.gather([-32, 0, 0], [64, 8, 16]),
        control.gather([-32, 0, 0], [64, 8, 16])
    );
}

#[test]
fn a_late_page_cannot_revive_a_drained_source() {
    let rules = rules();
    let mut grid = channel();
    let mut ticks = Ticks::default();
    let source = [-1, 1, 7];
    grid.set(source, 20);
    grid.retain_pages(&[LEFT].into());
    ticks.touch(&rules, &grid, source, source);
    run(&mut ticks, &rules, &mut grid, 30, 1);
    assert!(ticks.waiting() > 0);
    grid.set(source, 0);
    ticks.touch(&rules, &grid, source, source);
    grid.load_page(RIGHT);
    run(&mut ticks, &rules, &mut grid, 64, 1);
    assert_eq!(ticks.len(), 0);
    assert!((-32..32).all(|x| grid.get([x, 1, 7]) == 0));
}

#[test]
fn a_route_to_a_drop_cannot_look_past_residency() {
    let mut rules = rules();
    rules.seek_drops = true;
    let mut grid = channel();
    let mut ticks = Ticks::default();
    let source = [-3, 1, 7];
    grid.set([0, 0, 7], 0);
    grid.set(source, 20);
    grid.retain_pages(&[LEFT].into());
    ticks.touch(&rules, &grid, source, source);
    run(&mut ticks, &rules, &mut grid, 8, 1);
    assert_eq!(ticks.waiting(), 1);
    assert_eq!(grid.get([-2, 1, 7]), 0);
    assert_eq!(grid.get([-4, 1, 7]), 0);
    grid.load_page(RIGHT);
    run(&mut ticks, &rules, &mut grid, 24, 1);
    assert_eq!(grid.get([-2, 1, 7]), 21);
    assert_eq!(grid.get([-4, 1, 7]), 0);
    assert_eq!(grid.get([0, 0, 7]), 21);
}

#[test]
fn connected_pockets_trade_no_subcells_until_both_pages_are_present() {
    let rules = rules();
    let mut grid = channel();
    let mut ticks = Ticks::default();
    let (a, b) = ([-1, 1, 7], [0, 1, 7]);
    for c in [a, b] {
        grid.set(c, 1);
    }
    grid.carve(a, Mask::block([1, 1, 1], [8, 5, 7]), None)
        .unwrap();
    grid.carve(b, Mask::block([0, 1, 1], [7, 5, 7]), None)
        .unwrap();
    grid.pour(a, [2, 1, 2], 20, 100, None).unwrap();
    ticks.touch(&rules, &grid, a, b);
    grid.retain_pages(&[LEFT].into());
    let amounts = |g: &Grid| [a, b].map(|c| g.contents(c).unwrap().volume());
    run(&mut ticks, &rules, &mut grid, 32, 1);
    assert_eq!(amounts(&grid), [100, 0]);
    assert_eq!(ticks.waiting(), 1);
    let mut ticks = reopen(&ticks);
    grid.load_page(RIGHT);
    run(&mut ticks, &rules, &mut grid, 20, 1);
    let [left, right] = amounts(&grid);
    assert!(right >= 42 && left >= 42);
    assert_eq!(left + right, 100);
    assert_eq!(ticks.len(), 0);
}

#[test]
fn falling_across_a_vertical_seam_neither_duplicates_nor_skips_a_cell() {
    let rules = rules();
    let mut grid = Grid::with_bounds([0, -32, 0], [8, 64, 8]);
    grid.stream("empty", 42);
    grid.load_page(RIGHT);
    let mut ticks = Ticks::default();
    let start = [4, 0, 4];
    grid.set(start, 4);
    ticks.schedule(start, 1);
    run(&mut ticks, &rules, &mut grid, 16, 1);
    assert_eq!(grid.get(start), 4);
    assert_eq!(ticks.waiting(), 1);
    grid.load_page([0, -1, 0]);
    run(&mut ticks, &rules, &mut grid, 1, 1);
    assert_eq!(grid.get(start), 0);
    assert_eq!(grid.get([4, -1, 4]), 4);
    assert_eq!(grid.get([4, -2, 4]), 0);
}

#[test]
fn repeated_or_impossible_deadlines_do_not_restore() {
    let grid = channel();
    for jobs in [
        json!([[2, [1, 1, 1]], [3, [1, 1, 1]]]),
        json!([[1, [1, 1, 1]], [1, [1, 1, 1]]]),
        json!([[0, [1, 1, 1]]]),
    ] {
        assert!(crate::serde_json_from::<Ticks>(json!({"queue":jobs})).is_err());
    }
    for (now, at, cell) in [
        (u64::MAX, 5, [0, 1, 1]),
        (0, u64::MAX, [0, 1, 1]),
        (1, 2, [-33, 0, 0]),
    ] {
        let ticks: Ticks = crate::serde_json_from(json!({"now":now,"queue":[[at,cell]]})).unwrap();
        assert!(ticks.check(&grid).is_err());
    }
}

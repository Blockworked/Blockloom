//! Compare the raw request with the actual in-world work at the same queue depth.
use super::*;
use std::{hint::black_box, time::Instant};

fn raw(ticks: &mut Ticks, rules: &TickRules, grid: &Grid, lo: Cell, hi: Cell) {
    if rules.fluid_of.is_empty() && rules.falls.is_empty() {
        return;
    }
    let lo = lo.map(|c| c - 1);
    let hi = hi.map(|c| c + 1);
    let cells: i64 = (0..3)
        .map(|a| i64::from(hi[a] - lo[a] + 1).max(0))
        .product();
    if cells > MAX_TOUCH {
        return;
    }
    for x in lo[0]..=hi[0] {
        for y in lo[1]..=hi[1] {
            for z in lo[2]..=hi[2] {
                ticks.wake(rules, grid, [x, y, z]);
            }
        }
    }
}

fn report(name: &str, mut times: [Vec<f64>; 2]) {
    for (side, t) in times.iter_mut().enumerate() {
        t.sort_by(f64::total_cmp);
        println!("{name} {side}: {:.2} / {:.2} ns", t[29], t[56]);
    }
}

#[test]
#[ignore = "paired brush scheduling cost"]
fn wake_and_fill() {
    let rules = rules();
    let mut grid = Grid::new([32, 8, 32]);
    for x in [0, 16] {
        let at = [x, 3, 0];
        grid.set(at, 1);
        grid.carve(at, crate::grid::Mask::block([0, 4, 0], [8; 3]), None)
            .unwrap();
        grid.pour(at, [0, 4, 0], 20, 96, None).unwrap();
        grid.set([x, 3, 1], 20);
        grid.set([x, 4, 1], 4);
    }
    let large = Grid::new([200000, 8, 32]);
    for (tag, world, a, b, counts) in [
        ("inside", &grid, 16, 16, [3, 3]),
        ("edge", &grid, 0, 0, [3, 3]),
        ("clipped", &grid, -120000, 0, [0, 3]),
        ("oversize", &large, 1, 120001, [0, 0]),
    ] {
        let mut times = [Vec::new(), Vec::new()];
        for i in 0..60 {
            for side in [i % 2, 1 - i % 2] {
                let mut t = Ticks::default();
                let run = black_box([raw, Ticks::touch][side]);
                let start = Instant::now();
                for _ in 0..512 {
                    run(
                        &mut t,
                        &rules,
                        world,
                        black_box([a, 4, 1]),
                        black_box([b, 4, 1]),
                    );
                }
                times[side].push(start.elapsed().as_secs_f64() * 1e9 / 512.);
                assert_eq!(t.len(), counts[side]);
            }
        }
        report(tag, times);
    }
    let mut times = [Vec::new(), Vec::new()];
    let (_, world) = fill(0, 0, false);
    let mut pair = [
        Voxel {
            world: Some(world),
            ..Default::default()
        },
        Voxel {
            world: Some(fill(-120000, 0, false).1),
            ..Default::default()
        },
    ];
    for i in 0..60 {
        let first = (i / 2) % 2;
        let mut answers = [Value::Null, Value::Null];
        for side in [first, 1 - first] {
            let x = [0, -120000][side];
            let msg = json!({"x1":x,"x2":0,"y1":4,"y2":4,"z1":1,"z2":1,"material":if i%2==0 {"air"} else {"sand"}});
            let start = Instant::now();
            answers[side] = pair[side].fill(&msg).unwrap();
            times[side].push(start.elapsed().as_secs_f64() * 1e9);
        }
        assert!(answers[0] == answers[1]);
    }
    report("exact vs clipped Fill", times);
}

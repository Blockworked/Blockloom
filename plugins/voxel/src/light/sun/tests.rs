use super::*;
use crate::{Settings, World};
use std::time::Instant;

/// The product of the filters a ray from `cell` toward the sun crosses,
/// stopping at an opaque block or the reach; `None` when it crosses none.
pub(super) fn march(
    grid: &Grid,
    rules: &LightRules,
    filters: &BTreeMap<Block, [f32; 3]>,
    cell: [i32; 3],
    dir: [f32; 3],
    mut visit: impl FnMut([i32; 3]),
) -> Option<[f32; 3]> {
    let mut at = cell;
    let step = dir.map(|d| if d > 0.0 { 1 } else { -1 });
    let delta = dir.map(|d| {
        if d == 0.0 {
            f32::INFINITY
        } else {
            1.0 / d.abs()
        }
    });
    let mut next = delta.map(|d| d * 0.5);
    let mut product = None::<[f32; 3]>;
    loop {
        let a = (0..3).min_by(|&i, &j| next[i].total_cmp(&next[j])).unwrap();
        if next[a] > SUN_REACH {
            return product;
        }
        at[a] += step[a];
        next[a] += delta[a];
        visit(at);
        let id = grid.get(at);
        if let Some(f) = filters.get(&id) {
            let p = product.unwrap_or([1.0; 3]);
            product = Some([0, 1, 2].map(|c| p[c] * f[c]));
        } else if !rules.is_clear(id) {
            return product;
        }
    }
}

fn directions() -> [[f32; 3]; 5] {
    [
        [0., 1., 0.],
        [1., 1., 1.],
        [-1., 1., -1.],
        [1.0000001, 1., 1.],
        [-1.5, 1., 0.3],
    ]
}

#[test]
fn ties_include_the_intermediate_cells_and_near_ties_stay_distinct() {
    let mut grid = Grid::with_bounds([-32; 3], [64; 3]);
    let mut rules = LightRules::default();
    let mut filters = BTreeMap::new();
    for (id, rgb) in [(3, [1., 0.5, 0.25]), (4, [0.2, 0.8, 1.])] {
        rules.set_clear(id);
        filters.insert(id, rgb);
    }
    grid.set([1, 0, 0], 3);
    grid.set([1, 1, 0], 4);
    grid.set([1, 1, 1], 1);
    let mut stats = Trial::default();
    let hit = trace(
        &grid,
        &rules,
        &filters,
        [0; 3],
        [1. / 3f32.sqrt(); 3],
        &mut Vec::new(),
        &mut stats,
    );
    assert_eq!(hit, Some([0.2, 0.4, 0.25]));
    assert_eq!(stats.reads, 3);
    let mut skip = Vec::new();
    offsets([1. / 3f32.sqrt(); 3], &mut skip);
    skip.remove(0);
    assert_ne!(
        hit,
        trace(
            &grid, &rules, &filters, [0; 3], [0.; 3], &mut skip, &mut stats
        )
    );
    for dir in directions() {
        let len = dir.iter().map(|v| v * v).sum::<f32>().sqrt();
        let toward = dir.map(|v| v / len);
        let mut path = Vec::new();
        for x in -8..8 {
            for z in -8..8 {
                let cell = [x, 0, z];
                let mut visited = Vec::new();
                let mut b = Trial::default();
                assert_eq!(
                    march(&grid, &rules, &filters, cell, toward, |p| visited.push(p)),
                    trace(&grid, &rules, &filters, cell, toward, &mut path, &mut b)
                );
                assert_eq!(visited.len(), b.reads);
                for (point, delta) in visited.iter().zip(&path) {
                    assert_eq!(*point, [0, 1, 2].map(|a| cell[a] + delta[a]));
                }
            }
        }
    }
}

#[test]
fn palette_saturation_and_gate_checks_are_exact() {
    let mut grid = Grid::with_bounds([-32; 3], [64; 3]);
    let mut rules = LightRules::default();
    let mut filters = BTreeMap::new();
    for z in 0..32 {
        for x in -16..16 {
            let id = 3 + ((x + 16) + 32 * z) as u16;
            let rgb = [((x + 16) as f32) / 31., z as f32 / 31., 0.5];
            rules.set_clear(id);
            filters.insert(id, rgb);
            grid.set([x, 0, z], 1);
            grid.set([x, 3, z], id);
        }
    }
    let base = [-16, 0, 0];
    let field = LightField::compute(&grid, &rules, base, [32; 3]);
    let run = |reference: bool, daylight: f32, sun: [f32; 3]| {
        let mut trial = Trial {
            reference,
            ..Default::default()
        };
        let result = SunTint::compute(
            &grid, &rules, &filters, &field, daylight, sun, base, [32; 3], &mut trial,
        );
        (result, trial)
    };
    for dir in directions() {
        let sun = dir.map(|v| -v);
        let (original, a) = run(true, 1., sun);
        let (current, b) = run(false, 1., sun);
        if sun[0] == 0. {
            assert_eq!(original.tints.len(), 256);
        }
        assert_eq!(original.tints, current.tints);
        assert_eq!(original.index, current.index);
        assert_eq!(a.rays, b.rays);
        assert_eq!(a.reads, b.reads);
        assert_eq!(b.builds, 1);
    }
    assert_eq!(run(false, 0., [0., -1., 0.]).1.builds, 0);
    assert_eq!(run(false, 1., [0., 1., 0.]).1.builds, 0);
}

#[test]
fn path_reuse_observes_remote_edits_and_stops_at_the_same_reach() {
    let mut rules = LightRules::default();
    rules.set_clear(3);
    let rgb = [0.25, 0.75, 1.];
    let filters = BTreeMap::from([(3, rgb)]);
    for sign in [-1, 1] {
        let edge = if sign < 0 { -(1 << 30) } else { (1 << 30) - 1 };
        let map = |d| [edge - sign * (65 - d), 0, edge];
        let mut grid = Grid::with_bounds([edge.min(map(0)[0]), 0, edge], [96, 1, 32]);
        assert!(grid.contains(map(65)) && grid.contains(map(0)));
        let toward = [sign as f32, -0.0, 0.];
        let mut path = Vec::new();
        let mut trial = Trial::default();
        for (offset, id, expected) in [
            (65, 3, None),
            (64, 3, Some(rgb)),
            (39, 1, None),
            (39, 0, Some(rgb)),
        ] {
            grid.set(map(offset), id);
            let mut reads = 0;
            let cell = map(0);
            assert_eq!(
                march(&grid, &rules, &filters, cell, toward, |_| reads += 1),
                expected
            );
            let before = trial.reads;
            assert_eq!(
                trace(&grid, &rules, &filters, cell, toward, &mut path, &mut trial),
                expected
            );
            assert_eq!(trial.reads - before, reads);
        }
        assert_eq!(path.len(), 64);
        assert_eq!(trial.builds, 1);
        assert_eq!(
            trace(
                &grid,
                &rules,
                &filters,
                map(65),
                toward,
                &mut path,
                &mut trial
            ),
            None
        );
    }
}

#[test]
fn empty_and_invalid_sun_work_never_allocate_a_path() {
    let grid = Grid::with_bounds([0; 3], [16; 3]);
    let rules = LightRules::default();
    let filters = BTreeMap::from([(3, [0.3; 3])]);
    let field = LightField::compute(&grid, &rules, [0; 3], [16; 3]);
    for sun in [[0., -1., 0.], [f32::NAN, -1., 0.], [0., 0., 0.]] {
        let mut trial = Trial::default();
        SunTint::compute(
            &grid, &rules, &filters, &field, 1., sun, [0; 3], [16; 3], &mut trial,
        );
        assert_eq!((trial.builds, trial.rays, trial.bytes), (0, 0, 0));
    }
}

fn gallery(kind: usize) -> World {
    let mut w=World::new(&Settings{
        min_cell:[-32.,0.,0.],size:[64.,32.,32.],preset:"empty".into(),
        lighting:true,colored_sun:true, blocks:vec![
            r##"{"name":"rose","id":40,"color":"#ffffff","layer":"translucent","transmit":"#ff2090"}"##.into(),
            r##"{"name":"ocean","id":41,"color":"#ffffff","layer":"translucent","transmit":"#5099ff"}"##.into(),
        ],
        ..Default::default()
    }).unwrap();
    for x in -32..32 {
        for z in 0..32 {
            w.grid.set([x, 0, z], 1);
            if kind == 1 {
                w.grid.set([x, 2, z], 1);
            }
            if kind == 2 {
                for y in [4, 10, 17, 23, 28] {
                    if (x + z) % 3 != 0 {
                        w.grid
                            .set([x, y, z], if ((x + z + y) & 1) == 0 { 40 } else { 41 });
                    }
                }
                if x % 4 == 0 && z % 4 == 0 {
                    for y in 1..29 {
                        w.grid.set([x, y, z], 1);
                    }
                }
            }
        }
    }
    w
}

#[test]
#[ignore = "paired sun traversal timing"]
fn gallery_rebuilds() {
    for (kind, label) in ["open", "ceiling", "filters"].into_iter().enumerate() {
        let mut pair = [gallery(kind), gallery(kind)];
        for full in [true, false] {
            let mut times = [Vec::new(), Vec::new()];
            let mut outputs = [Vec::new(), Vec::new()];
            for i in 0..61 {
                let first = if full { i % 2 } else { (i / 2) % 2 };
                for side in [first, 1 - first] {
                    let w = &mut pair[side];
                    w.trace.begin(true);
                    w.trace.light.rays.reference = side == 0;
                    if full {
                        w.settings.sun_direction = directions()[i % 5].map(|v| -f64::from(v));
                        w.grid.mark_all_dirty();
                    } else {
                        w.grid.set([-11, 1, 9], if i % 2 == 0 { 1 } else { 0 });
                    }
                    let start = Instant::now();
                    outputs[side] = w.flush();
                    let total = start.elapsed().as_secs_f64() * 1000.;
                    let t = &w.trace.light.rays;
                    let tint = w.trace.tint;
                    if i == 0 {
                        println!("{label} full {full} side {side} cold {tint:.3} {total:.3}");
                    } else {
                        times[side].push([
                            tint,
                            total,
                            t.rays as f64,
                            t.reads as f64,
                            t.builds as f64,
                            (t.candidates - t.rays) as f64,
                            t.bytes as f64,
                        ]);
                    }
                }
                let a = &pair[0].trace.light.rays;
                let b = &pair[1].trace.light.rays;
                assert_eq!(a.rays, b.rays);
                assert_eq!(a.candidates, b.candidates);
                assert_eq!(a.reads, b.reads);
                assert!(outputs[0] == outputs[1], "{label} {full} {i}");
            }
            for (id, rows) in times.iter().enumerate() {
                let pair = (0..7)
                    .map(|k| {
                        let mut v = rows.iter().map(|r| r[k]).collect::<Vec<_>>();
                        v.sort_by(f64::total_cmp);
                        format!("{:.3}/{:.3}", v[29], v[56])
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                println!("{label} full {full} side {id} {pair}");
            }
        }
    }
}

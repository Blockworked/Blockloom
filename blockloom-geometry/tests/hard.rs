//! Models that fight back: a normal per face, two sides in one place, bits
//! and slivers, and ground that must not turn over.

mod common;

use blockloom_geometry::bake::{Fresh, Notes, Old, Settings};
use blockloom_geometry::cut::{Cut, NONE, covers};
use blockloom_geometry::edit::Stroke;
use blockloom_geometry::gltf::{Material, Part, Source};
use blockloom_geometry::measure;
use blockloom_geometry::mesh::Has;
use blockloom_geometry::simplify::Soup;
use common::*;
use glam::DVec3;
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

fn settings() -> Settings {
    Settings {
        cluster: 128,
        ..Settings::default()
    }
}

type Triangle = [DVec3; 3];

/// A lumpy closed ball of about `2 * n * n` triangles.
fn ball(n: usize, size: f64, at: DVec3) -> Vec<Triangle> {
    let spot = |i: usize, j: usize| {
        let (u, v) = ((i % n) as f64 / n as f64 * TAU, j as f64 / n as f64 * PI);
        let way = match j {
            0 => DVec3::Y,
            _ if j == n => DVec3::NEG_Y,
            _ => DVec3::new(v.sin() * u.cos(), v.cos(), v.sin() * u.sin()),
        };
        let lump = (u * 5.0).sin() * (v * 7.0).sin() * v.sin();
        at + way * size * (1.0 + 0.03 * lump)
    };
    let mut out = Vec::new();
    for j in 0..n {
        for i in 0..n {
            let (a, b) = (spot(i, j), spot(i + 1, j));
            let (c, d) = (spot(i, j + 1), spot(i + 1, j + 1));
            if j > 0 {
                out.push([a, b, c]);
            }
            if j + 1 < n {
                out.push([b, d, c]);
            }
        }
    }
    out
}

/// A model of these, with a normal per face or one per place.
fn model(triangles: &[Triangle], faceted: bool) -> Source {
    let mut part = Part {
        name: "part".into(),
        ..Part::default()
    };
    let mut ids: HashMap<[u64; 3], u32> = HashMap::new();
    for t in triangles {
        let way = (t[1] - t[0]).cross(t[2] - t[0]);
        if faceted {
            let first = part.positions.len() as u32;
            part.positions.extend(t);
            part.normals.extend([way.normalize_or(DVec3::Y); 3]);
            part.triangles.push([first, first + 1, first + 2]);
            continue;
        }
        part.triangles.push(t.map(|p| {
            let id = *ids
                .entry(p.to_array().map(f64::to_bits))
                .or_insert_with(|| {
                    part.positions.push(p);
                    part.normals.push(DVec3::ZERO);
                    part.positions.len() as u32 - 1
                });
            part.normals[id as usize] += way;
            id
        }));
    }
    for n in &mut part.normals {
        *n = n.normalize_or(DVec3::Y);
    }
    Source {
        parts: vec![part],
        materials: vec![Material {
            name: "stone".into(),
            has: Has::default(),
            double_sided: false,
            index: 0,
        }],
        ..Source::default()
    }
}

/// Stones in two materials that touch, with a normal per face.
fn wall() -> Source {
    let mut all = Source::default();
    for k in 0..40 {
        let at = DVec3::new((k % 8) as f64 * 1.9, (k / 8) as f64 * 1.9, 0.0);
        let one = model(&ball(16, 1.0, at), true);
        let mut part = one.parts.into_iter().next().unwrap();
        part.material = k % 2;
        all.parts.push(part);
        if k < 2 {
            all.materials.extend(one.materials);
        }
    }
    all
}

/// Every cut covers once, opens no edge that was closed, and is no further
/// from the model than it says.
fn holds(file: &[u8], name: &str) -> (u32, u32) {
    let pack = open(file);
    let graph = &pack.head.graph;
    let finest: Vec<u32> = (0..graph.clusters.len() as u32)
        .filter(|&c| graph.clusters[c as usize].maker == NONE)
        .collect();
    let of = |list: &[u32]| {
        Soup::of((list.iter()).flat_map(|&c| {
            (pack.clusters[c as usize].triangles())
                .map(move |t| (graph.clusters[c as usize].material, t))
        }))
    };
    let whole = of(&finest);
    let closed = loose_edges(finest.iter().map(|&c| &pack.clusters[c as usize])).is_empty();
    let mut dice = Dice(99);
    for k in 0..10 {
        let cut = match k {
            0 => Cut::coarsest(graph),
            _ => any_cut(graph, &mut dice),
        };
        let drawn = cut.drawn(graph);
        covers(graph, &cut.opened().collect::<Vec<_>>(), &drawn).unwrap();
        if closed {
            let loose = loose_edges(drawn.iter().map(|&c| &pack.clusters[c as usize]));
            assert!(loose.is_empty(), "{name}: {} edges don't meet", loose.len());
        }
        let said = (drawn.iter())
            .map(|&c| graph.clusters[c as usize].maker)
            .filter(|&maker| maker != NONE)
            .map(|maker| graph.groups[maker as usize].error)
            .fold(0.0, f64::max);
        let really = measure::apart(&whole, &of(&drawn)).at_least;
        assert!(really <= said + 1.0, "{name}: {really} and it said {said}");
    }
    (
        pack.head.triangles(finest.into_iter()) as u32,
        pack.head.triangles(0..graph.coarsest) as u32,
    )
}

#[test]
fn models_that_hold_every_corner_still_get_simple() {
    let round = ball(70, 1.0, DVec3::ZERO);
    let back = |t: &Triangle| [t[0], t[2], t[1]];
    let doubled: Vec<Triangle> = round.iter().chain(&round).copied().collect();
    let both: Vec<Triangle> = (round.iter().copied())
        .chain(round.iter().map(back))
        .collect();
    let split: Vec<Triangle> = (round.iter().enumerate())
        .flat_map(|(n, t)| match n % 9 {
            0 => {
                let m = (t[0] + t[1]) * 0.5;
                vec![[t[0], m, t[2]], [m, t[1], t[2]]]
            }
            _ => vec![*t],
        })
        .collect();
    let holed: Vec<Triangle> = (round.iter().enumerate())
        .filter(|(n, _)| n % 23 != 0)
        .map(|(_, t)| *t)
        .collect();
    let bits: Vec<Triangle> = (0..60)
        .flat_map(|k| ball(8, 0.05, DVec3::new((k % 8) as f64, (k / 8) as f64, 0.0)))
        .collect();
    for (name, triangles, faceted, most) in [
        ("smooth", round.clone(), false, 12),
        ("a normal per face", round.clone(), true, 12),
        ("every face twice", doubled, false, 8),
        ("two sides in one place", both, false, 8),
        ("ends against sides", split, false, 2),
        ("holes", holed, false, 2),
        ("bits", bits, false, 1),
    ] {
        let (fine, coarse) = holds(&fresh(&model(&triangles, faceted), &settings()), name);
        println!("{name}: {fine} down to {coarse}");
        assert!(coarse * most <= fine, "{name}: {fine} down to {coarse}");
    }
}

#[test]
fn a_wall_of_faceted_stones_in_two_materials_bakes() {
    let (fine, coarse) = holds(&fresh(&wall(), &settings()), "wall");
    println!("{fine} down to {coarse}");
    assert!(coarse * 6 < fine, "{fine} down to {coarse}");
}

#[test]
fn rough_ground_never_turns_over() {
    for (seed, rough) in [(1u64, 0.1), (2, 0.2), (3, 0.3), (5, 0.5)] {
        let (n, mut dice) = (90usize, Dice(seed));
        let heights: Vec<f64> = (0..(n + 1) * (n + 1))
            .map(|_| dice.next() * rough)
            .collect();
        let p = |i: usize, j: usize| DVec3::new(i as f64, heights[j * (n + 1) + i], j as f64);
        let mut triangles = Vec::new();
        for j in 0..n {
            for i in 0..n {
                triangles.push([p(i, j), p(i, j + 1), p(i + 1, j)]);
                triangles.push([p(i + 1, j), p(i, j + 1), p(i + 1, j + 1)]);
            }
        }
        let pack = open(&fresh(&model(&triangles, false), &settings()));
        let (mut over, mut all) = (0, 0);
        for cluster in &pack.clusters {
            for t in cluster.triangles() {
                let [a, b, c] = t.map(|c| c.place());
                all += 1;
                over += ((b - a).cross(c - a).y < 0.0) as usize;
            }
        }
        let coarsest = pack.head.triangles(0..pack.head.graph.coarsest);
        println!("{rough}: {over} of {all} over, {coarsest} at the coarsest");
        assert_eq!(over, 0, "{rough}");
        assert!(coarsest * 8 < triangles.len() as u64, "{rough}: {coarsest}");
    }
}

#[test]
fn what_the_grid_swallows_is_told() {
    let middle = DVec3::new(1000.0, 0.0, 0.0);
    let mut triangles = ball(30, 1.0, middle);
    let plain = baked(&model(&triangles, false), &[], &settings(), &Fresh);
    assert_eq!(plain.report.lost, 0);
    // A blade thinner than the grid is out there.
    let at = |y: f64, x: f64| middle + DVec3::new(x, y, 3.0);
    for k in 0..40 {
        let y = k as f64 * 0.1;
        triangles.push([at(y, 0.0), at(y, 5e-5), at(y + 0.1, 0.0)]);
    }
    let source = model(&triangles, false);
    let out = baked(&source, &[], &settings(), &Fresh);
    println!("{:?}", out.report);
    assert_eq!((out.report.flat, out.report.lost), (40, 40));
    assert!(out.report.coarsest_error > 2.0);
    let notes: Notes =
        serde_json::from_value(open(&fresh(&source, &settings())).head.about.notes.clone())
            .unwrap();
    assert!(
        notes.notes.iter().any(|n| n.contains("thinner")),
        "{:?}",
        notes.notes
    );
}

/// A push inwards makes nothing bigger, so the grid and with it every other
/// section stays.
#[test]
fn a_dent_near_the_end_of_the_grid_rebakes_only_its_place() {
    let source = model(&ball(260, 3.8, DVec3::ZERO), false);
    let first = fresh(&source, &settings());
    let old = Old::open(&first).unwrap();
    let dent = Stroke {
        at: [3.8, 0.0, 0.0],
        radius: 0.5,
        push: [-0.02, 0.0, 0.0],
    };
    let out = baked(&source, &[dent], &settings(), &old);
    println!("{} of {} kept", out.report.reused, out.report.sections);
    assert_eq!(out.lattice, old.head().about.lattice);
    assert!(out.report.reused > 0);
}

/// The furthest code there is must land with its neighbours.
#[test]
fn a_model_that_ends_on_a_power_of_two_splits_like_any_other() {
    let mut triangles = Vec::new();
    let n = 110;
    let p = |i: usize, j: usize| {
        let at = |v: usize| v as f64 / n as f64 * 2.0 - 1.0;
        DVec3::new(at(i), 1.0, at(j))
    };
    for side in [1.0, -1.0] {
        for j in 0..n {
            for i in 0..n {
                let mut put = |t: [DVec3; 3]| triangles.push(t.map(|p| p * side));
                put([p(i, j), p(i, j + 1), p(i + 1, j)]);
                put([p(i + 1, j), p(i, j + 1), p(i + 1, j + 1)]);
            }
        }
    }
    let out = baked(&model(&triangles, true), &[], &settings(), &Fresh);
    for (k, a) in out.sections.iter().enumerate() {
        for b in &out.sections[k + 1..] {
            let over = (0..3).all(|i| {
                let (low, high) = (a.low[i].max(b.low[i]), a.high[i].min(b.high[i]));
                high - low > (1 << 22) / n as i32 * 4 || (a.low[i] == a.high[i] && low == high)
            });
            assert!(
                !over,
                "{:?} and {:?} overlap",
                (a.low, a.high),
                (b.low, b.high)
            );
        }
    }
}

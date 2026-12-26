//! Compare the complete pipeline with the original queue of all direct sky.
use super::*;
use crate::{Settings, Value, World, subcell::Mask};

fn same_field(grid: &Grid, rules: &LightRules, base: [i32; 3], size: [i32; 3]) {
    let all = LightField::calculate::<false>(grid, rules, base, size, None);
    let edges = LightField::compute(grid, rules, base, size);
    for (name, a, b) in [
        ("sky", all.sky, edges.sky),
        ("block", all.block, edges.block),
    ] {
        assert_eq!(a.len(), b.len());
        let diff = a.iter().zip(&b).position(|(a, b)| a != b);
        assert_eq!(diff, None, "{name} levels for {base:?} {size:?}");
    }
}

#[test]
fn signed_fields_match_through_roofs_glass_carves_and_edited_graph_sky() {
    let mut rules = LightRules::default();
    rules.set_emit(2, 14);
    rules.set_clear(3);
    let mut grid = Grid::with_bounds([-64; 3], [128; 3]);
    for x in -32..32 {
        for z in -32..32 {
            // Alternate shadows from above the field with clear and opaque roofs inside it.
            if (x ^ z) & 1 == 0 {
                grid.set([x, 56, z], 1);
            }
            if z % 3 != 0 {
                grid.set([x, 9 + (z + x) % 4, z], if x % 5 == 0 { 3 } else { 1 });
            }
        }
    }
    let at = [-1, -1, -1];
    grid.set(at, 1);
    let pocket = Mask::block([0, 3, 3], [3, 7, 6]);
    grid.carve(at, pocket, None).unwrap();
    grid.place_part(at, 2, pocket, None).unwrap();
    for (base, extent) in [
        ([-16; 3], [32; 3]),
        ([-16, 0, -16], [16; 3]),
        ([-1; 3], [3, 5, 1]),
    ] {
        same_field(&grid, &rules, base, extent);
    }
    let mut island = super::tests::island_world();
    for x in [-55, 0, 37] {
        island.set([x, 3000, 0], 1);
        same_field(&island, &rules, [x, 100, -8], [16; 3]);
    }
}

fn hall() -> World {
    let mut w = World::new(&Settings {
        size: [64., 32., 32.],
        min_cell: [-32., 0., 0.],
        preset: "empty".into(),
        lighting: true,
        daylight: 0.7,
        blocks: vec![
            r##"{"name":"lamp","id":40,"color":"#ffffff","light":14}"##.into(),
            r##"{"name":"glass","id":41,"color":"#ffffff","layer":"translucent","transmit":"#55ccff"}"##.into(),
        ],
        ..Default::default()
    }).unwrap();
    for x in -26..26 {
        for z in 1..31 {
            w.grid.set([x, 0, z], 1);
            w.grid.set([x, 9, z], if x % 11 == 0 { 41 } else { 1 });
        }
    }
    w
}

fn change(w: &mut World, i: usize) {
    w.grid.set([-1, 9, 12], if i & 1 == 0 { 0 } else { 1 });
    w.grid.set([0, 3, 12], if i % 4 < 2 { 40 } else { 0 });
    w.touch([-1, 3, 12], [0, 9, 12]);
}

#[derive(Default)]
struct Samples(Vec<[f64; 8]>);

impl Samples {
    fn record(&mut self, w: &World, total: f64) {
        let t = &w.trace.light;
        if t.fields != 0 {
            self.0.push([
                t.proof + t.gather + t.init + t.seed + t.sky + t.block,
                total,
                t.gather,
                t.init,
                t.sky + t.seed,
                t.block,
                w.trace.meshing,
                t.queue as f64,
            ]);
        }
    }

    fn report(&self, tag: &str) {
        assert!(self.0.len() >= 60, "{tag} has only {} fields", self.0.len());
        println!("{tag}, {} calls with light", self.0.len());
        for (i, name) in [
            "field",
            "flush",
            "gather",
            "init",
            "sky + seed",
            "block",
            "meshing",
            "seeds",
        ]
        .iter()
        .enumerate()
        {
            let mut times = self.0.iter().map(|s| s[i]).collect::<Vec<_>>();
            times.sort_by(f64::total_cmp);
            let q = |percent| times[(times.len() - 1) * percent / 100usize];
            println!(
                "{name}: p50 {:.3}, p95 {:.3}, p99 {:.3}",
                q(50),
                q(95),
                q(99)
            );
        }
    }
}

#[derive(Default)]
struct Trial {
    samples: [Samples; 2],
    turn: usize,
}

impl Trial {
    fn compare(&mut self, worlds: &mut [World; 2]) {
        let mut outputs: [Vec<Value>; 2] = Default::default();
        for side in [self.turn % 2, 1 - self.turn % 2] {
            let w = &mut worlds[side];
            w.trace.begin(true);
            w.trace.light.all_direct = side == 0;
            let then = Instant::now();
            outputs[side] = w.flush();
            self.samples[side].record(w, then.elapsed().as_secs_f64() * 1000.);
        }
        assert_eq!(outputs[0].len(), outputs[1].len());
        for (a, b) in outputs[0].iter().zip(&outputs[1]) {
            assert!(a == b, "call {}, {} {}", self.turn, a["effect"], a["name"]);
        }
        assert_eq!(worlds[0].pending, worlds[1].pending);
        assert_eq!(worlds[0].relighting(), worlds[1].relighting());
        self.turn += 1;
    }

    fn report(&self, tag: &str) {
        self.samples[0].report(&format!("{tag} all"));
        self.samples[1].report(&format!("{tag} edges"));
    }
}

#[test]
fn effect_order_and_mesh_bytes_match_for_seam_edits_and_delayed_relights() {
    let mut pair = [hall(), hall()];
    let mut run = Trial::default();
    run.compare(&mut pair);
    for i in 0..4 {
        for w in &mut pair {
            change(w, i);
        }
        run.compare(&mut pair);
    }
    while pair[0].relighting() != 0 || !pair[0].pending.is_empty() {
        assert!(run.turn < 128);
        for w in &mut pair {
            w.relight_step();
        }
        run.compare(&mut pair);
    }
}

#[test]
#[ignore = "paired release timings"]
fn seam_edits_and_streamed_returns() {
    let mut pair = [hall(), hall()];
    Trial::default().compare(&mut pair);
    let mut edits = Trial::default();
    for i in 0..96 {
        for w in &mut pair {
            change(w, i);
        }
        edits.compare(&mut pair);
    }
    edits.report("seam");
    for height in [416., 768.] {
        let create = || {
            let mut w = World::new(&Settings {
                preset: "infinite".into(),
                seed: 7,
                streamed: true,
                lighting: true,
                size: [4096., height, 4096.],
                origin: [-2048., 0., -2048.],
                stream_radius: 1,
                vertical_radius: 1,
                pages_per_tick: 1,
                ..Default::default()
            })
            .unwrap();
            w.generate("infinite", 7).unwrap();
            w
        };
        let mut pair = [create(), create()];
        let mut run = Trial::default();
        for i in 0..10 {
            let at = 64 + (i % 2) * 3;
            for w in &mut pair {
                w.invoke(&[[at, 1, at]]);
            }
            while !pair[0].pending.is_empty() {
                assert!(run.turn < 2000);
                run.compare(&mut pair);
            }
        }
        run.report(&format!("height {height}"));
    }
}

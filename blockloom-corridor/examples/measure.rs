//! What a bake costs, by length and by number: what decides whether an edit
//! can afford a whole one.
//!
//!     cargo run --release -p blockloom-corridor --example measure

use blockloom_corridor::{Inputs, Path, Preset, Source, compile, glb};
use std::time::Instant;

/// A road that bends every 40 m and climbs a little, `long` metres of it.
fn road(long: f32, preset: Preset, seed: f32) -> Source {
    let knots = (long / 40.0) as usize + 1;
    let place = |i: usize| {
        let (t, i) = (i as f32 * 1.3 + seed, i as f32);
        [14.0 * t.sin(), 3.0 * (t * 0.7).cos(), -40.0 * i]
    };
    Source {
        path: Path::through((0..knots).map(place)),
        profile: preset.profile(),
        attachments: preset.attachments(),
        ..Source::default()
    }
}

/// The middle of five goes, in milliseconds.
fn timed(mut run: impl FnMut()) -> f64 {
    let mut all: Vec<f64> = (0..5)
        .map(|_| {
            let from = Instant::now();
            run();
            from.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    all.sort_by(f64::total_cmp);
    all[2]
}

fn main() {
    let inputs = Inputs::default();
    println!("| Corridor | Length | Rings | Rings every | Drawn triangles | Picture | Bake |");
    println!("|---|---|---|---|---|---|---|");
    for preset in Preset::ALL {
        for long in [1_000.0, 10_000.0] {
            let source = road(long, preset, 0.0);
            let bake = match compile(&source, &inputs) {
                Ok(bake) => bake,
                Err(why) => {
                    println!("| {} | {long} m | {why} | | | | |", preset.name());
                    continue;
                }
            };
            let picture = glb::write(&bake, &source.profile, &inputs, "measure").unwrap();
            let took = timed(|| {
                let bake = compile(&source, &inputs).unwrap();
                std::hint::black_box(
                    glb::write(&bake, &source.profile, &inputs, "measure").unwrap(),
                );
            });
            println!(
                "| {} | {:.0} m | {} | {:.1} m | {} | {:.1} MB | {took:.1} ms |",
                preset.name(),
                bake.stats.length,
                bake.stats.rings,
                bake.stats.length / bake.stats.rings as f64,
                bake.stats.triangles,
                picture.len() as f64 / 1e6,
            );
        }
    }
    println!("\n| Roads of 200 m | Bake all | One of them |\n|---|---|---|");
    for count in [1, 32, 128] {
        let all: Vec<Source> = (0..count)
            .map(|i| road(200.0, Preset::Road, i as f32 * 0.37))
            .collect();
        let one = |source: &Source| {
            let bake = compile(source, &inputs).unwrap();
            std::hint::black_box(glb::write(&bake, &source.profile, &inputs, "measure").unwrap());
        };
        let took = timed(|| all.iter().for_each(one));
        println!(
            "| {count} | {took:.1} ms | {:.2} ms |",
            took / f64::from(count)
        );
    }
}

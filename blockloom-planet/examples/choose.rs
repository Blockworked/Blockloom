//! How long it takes to choose what to show of a planet, while every eye
//! walks on: `cargo run --release -p blockloom-planet --example choose`.

use blockloom_planet::cut::{Cut, Known, Look, Scene, TileMap, plan};
use blockloom_planet::sphere::{CELLS, Tile, from_lat_lon};
use std::time::Instant;

fn main() {
    println!("| Radius | Up | Views | Tiles | Median | 95% | 99% |");
    println!("| --- | --- | --- | --- | --- | --- | --- |");
    for (radius, finest, allow) in [(2000.0, 8, 1.5), (8000.0, 10, 1.5), (8000.0, 10, 0.35)] {
        let make = |t: &Tile| {
            let grain = radius * 1.57 / f64::from(CELLS) / f64::from(1u32 << t.level);
            Known::new(t, -100.0, 200.0, grain * 0.1)
        };
        for up in [2.0, 300.0, 5000.0] {
            for views in [1, 2, 4] {
                let looks = |step: f64| -> Vec<Look> {
                    (0..views)
                        .map(|v| {
                            let far = f64::from(v) * 47.0;
                            let at = [31.0 + step * 0.002 - far, 18.0 + step * 0.003 + far];
                            Look {
                                eye: from_lat_lon(at) * (radius + up),
                                pixels: 935.0,
                                allow,
                            }
                        })
                        .collect()
                };
                let mut known: TileMap<Known> =
                    (Tile::roots().iter()).map(|t| (*t, make(t))).collect();
                let (mut cut, mut allowed) = (Cut::default(), 1.0);
                let mut took = Vec::new();
                for step in 0..440 {
                    let looks = looks(f64::from((step - 40i32).max(0)));
                    let have = |t: &Tile| known.get(t).copied();
                    let scene = Scene {
                        radius,
                        finest,
                        volumes: &[],
                        known: &have,
                        most: 12_000,
                        allowed,
                    };
                    let began = Instant::now();
                    let next = plan(&looks, &scene, &cut);
                    // The first ones only fill up.
                    if step >= 40 {
                        took.push(began.elapsed().as_secs_f64() * 1e3);
                    }
                    (cut, allowed) = (next.cut, next.allowed);
                    known.extend(next.missing.iter().map(|t| (*t, make(t))));
                }
                took.sort_by(f64::total_cmp);
                let at = |share: f64| took[(took.len() as f64 * share) as usize];
                println!(
                    "| {radius:.0} m | {up:.0} m | {views} | {} | {:.2} ms | {:.2} ms | {:.2} ms |",
                    6 + 3 * cut.split.len(),
                    at(0.5),
                    at(0.95),
                    at(0.99)
                );
            }
        }
    }
}

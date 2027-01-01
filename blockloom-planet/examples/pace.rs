//! How long the pieces take: `cargo run --release --example pace`.
use blockloom_planet::{
    Ground, Planet,
    mesh::Patch,
    sphere::{Tile, from_lat_lon},
};
use glam::{DQuat, DVec3};
use std::time::Instant;
fn main() {
    let planet = std::sync::Arc::new(Planet::default());
    let t = Instant::now();
    let ground = Ground::new(planet);
    println!("ground {:?}, finest level {}", t.elapsed(), ground.finest);
    for level in [0, 3, ground.finest] {
        let t = Instant::now();
        for k in 0..40 {
            let dir = from_lat_lon([f64::from(k) * 4.0 - 80.0, f64::from(k) * 9.0]);
            std::hint::black_box(Patch::new(&ground, Tile::at(dir, level), DQuat::IDENTITY));
        }
        println!("level {level}: {:?} a tile", t.elapsed() / 40);
    }
    let t = Instant::now();
    let o = blockloom_planet::air::Optics::new(&ground.planet).unwrap();
    std::hint::black_box(blockloom_planet::air::Table::new(&o));
    println!("air {:?}", t.elapsed());
    let t = Instant::now();
    for _ in 0..100 {
        std::hint::black_box(ground.cast(
            DVec3::new(0.0, 300.0, 9000.0),
            DVec3::new(0.0, -0.01, -1.0).normalize(),
            1e9,
        ));
    }
    println!("cast {:?}", t.elapsed() / 100);
}

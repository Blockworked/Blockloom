//! How long a bake takes and what comes out: `speed [side]`.

#[path = "../tests/common/mod.rs"]
mod common;

use blockloom_geometry::bake::{self, Fresh, Progress, Settings};
use std::time::Instant;

fn main() {
    let side = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(700);
    let source = common::boulder(side);
    let settings = Settings::default();
    let start = Instant::now();
    let baked = bake::bake(&source, &[], &settings, &Fresh, &Progress::default()).unwrap();
    let bake = start.elapsed();
    let written = bake::pack(&source, &[], &settings, &baked);
    println!("bake {bake:.1?}, pack {:.1?}", start.elapsed() - bake);
    println!("{:#?}", baked.report);
    let file = written.bytes();
    println!(
        "{} bytes, {:.1} a source triangle, {} groups, {} clusters",
        file.len(),
        file.len() as f64 / baked.report.triangles as f64,
        baked.groups.len(),
        baked.clusters.len()
    );
    let start = Instant::now();
    let opened = common::open(&file);
    println!(
        "read all {} clusters in {:.1?}",
        opened.clusters.len(),
        start.elapsed()
    );
    let mut by_error: Vec<(f64, usize)> = Vec::new();
    for group in &baked.groups {
        let faces: usize = group
            .coarse
            .iter()
            .map(|&c| baked.clusters[c as usize].triangle_count())
            .sum();
        by_error.push((group.error * baked.lattice.size(), faces));
    }
    by_error.sort_by(|a, b| a.0.total_cmp(&b.0));
    for share in [10, 50, 90, 100] {
        let (error, _) = by_error[(by_error.len() - 1) * share / 100];
        println!("{share}% of groups are under {error:.5}");
    }
}

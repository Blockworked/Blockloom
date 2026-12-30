//! Shared fixtures for timing and heap measurements in different processes.
use blockloom_core::matter::{CellSpec, FieldSpec, Link};
pub(super) fn grid(
    side: usize,
    percent: usize,
    layer: bool,
    mut seed: u64,
    thermal: bool,
) -> FieldSpec {
    let mut spec = FieldSpec {
        region: "lab".into(),
        ..Default::default()
    };
    for i in 0..side.pow(3) {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let selected = if layer {
            i * 100 < side.pow(3) * percent
        } else {
            (seed >> 32) % 100 < percent as u64
        };
        let n = (seed >> 32) as u32;
        let water = if selected { 500_000 + n % 500_001 } else { 0 };
        spec.cells.push(CellSpec {
            id: format!("n{i}"),
            water,
            capacity: 1_000_000,
            heat: if thermal { water / 2 } else { 0 },
            wet_at: 5000,
            ..Default::default()
        });
        for offset in [1, side, side * side] {
            if (i / offset) % side == 0 {
                continue;
            }
            spec.links.push(Link {
                from: (i - offset) as u32,
                to: i as u32,
                rate: 1,
                diffuse: 80,
                conduct: if thermal { 80 } else { 0 },
                ..Default::default()
            });
        }
    }
    spec
}
pub(super) fn with_advection(spec: &mut FieldSpec) {
    for cell in &mut spec.cells {
        cell.heat = 4 * cell.water;
    }
    for link in &mut spec.links {
        link.rate = 64;
    }
}
pub(super) fn joined(neighbors: usize, edits: usize, seed: u64) -> FieldSpec {
    let mut field = grid(16, 10, true, seed, true);
    for n in 1..=4 {
        let mut outer = grid(16, 10, false, seed + n as u64, true);
        for cell in &mut outer.cells {
            cell.id = format!("b{n}_{}", cell.id);
        }
        let start = field.cells.len() as u32;
        for l in &mut outer.links {
            l.from += start;
            l.to += start;
        }
        field.cells.extend(outer.cells);
        field.links.extend(outer.links);
        if n > neighbors {
            continue;
        }
        let stride = if n <= 2 { 1 } else { 16 };
        let low = if n % 2 == 1 { 0 } else { 15 };
        for z in 0..16 {
            for i in 0..16 {
                let pos = z * 256 + i * (16 / stride);
                field.links.push(Link {
                    from: pos + low * stride,
                    to: pos + (15 - low) * stride + start,
                    rate: 1,
                    diffuse: 80,
                    conduct: 80,
                    ..Default::default()
                });
            }
        }
    }
    for i in 0..edits {
        field.links[i * 97].valve = format!("gate{i}");
    }
    field
}

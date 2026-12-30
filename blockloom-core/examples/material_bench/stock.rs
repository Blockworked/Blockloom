//! Match actor wicking on existing faces. There is no reservoir or phase change.
use super::*;
use blockloom_core::material_flow::{Edge, Flow, Material, Node};

pub(super) fn run(percent: usize, run: usize, steps: usize) {
    const CAP: u32 = 1_000_000_000;
    const WET: u32 = 5_000_000;
    let mut spec = grid(16, percent, false, 468 + run as u64, false);
    for c in &mut spec.cells {
        c.capacity = CAP;
        c.water *= 1000;
        c.wet_at = WET;
    }
    for l in &mut spec.links {
        l.rate = CAP;
    }
    let edges: Vec<_> = spec
        .links
        .iter()
        .map(|l| Edge { a: l.from, b: l.to })
        .collect();
    let mut cheap = Flow::default();
    cheap.reset(
        spec.cells
            .iter()
            .map(|c| Node::new(Material::new(1., 1.), f64::from(c.water) / f64::from(CAP))),
    );
    let mut field = Field::new(&spec).unwrap();
    let mut plan = Stepper::new(&spec).unwrap();
    let mut observed: Vec<_> = cheap
        .nodes
        .iter()
        .map(|node| (node.moisture * f64::from(CAP) >= f64::from(WET)).then_some(0))
        .collect();
    for (actual, onset) in field.inventories().iter().zip(&observed) {
        assert_eq!(actual.first_wet, *onset);
    }
    let initial: u64 = spec.cells.iter().map(|c| u64::from(c.water)).sum();
    let mut worst = 0f64;
    let mut timing = (Vec::with_capacity(steps), Vec::with_capacity(steps));
    let stock = |cheap: &mut Flow| {
        let start = Instant::now();
        cheap.step(&edges, 0.08);
        start.elapsed().as_nanos()
    };
    for t in 1..=steps + 100 {
        let (ours, theirs) = if (run + t).is_multiple_of(2) {
            (time(&mut plan, &mut field), stock(&mut cheap))
        } else {
            let theirs = stock(&mut cheap);
            (time(&mut plan, &mut field), theirs)
        };
        if t > 100 {
            timing.0.push(ours);
            timing.1.push(theirs);
        }
        let mut sum = 0u64;
        let mut error = 0f64;
        for ((mark, c), n) in observed
            .iter_mut()
            .zip(field.inventories())
            .zip(&cheap.nodes)
        {
            let moisture = n.moisture * f64::from(CAP);
            if moisture >= f64::from(WET) {
                mark.get_or_insert(t as u64);
            }
            let drift = (moisture - f64::from(c.water)).abs();
            assert!(drift <= 6. * t as f64 + 1e-3);
            error += drift;
            sum += u64::from(c.water);
        }
        assert_eq!(sum, initial);
        worst = worst.max(error / (initial.max(1) as f64));
    }
    assert!(worst < 0.02);
    let (mut missing, mut shift) = (0, 0);
    for (c, tick) in field.inventories().iter().zip(observed) {
        match (c.first_wet, tick) {
            (Some(x), Some(y)) => shift = shift.max(x.abs_diff(y)),
            (None, None) => {}
            _ => missing += 1,
        }
    }
    println!(
        "{}",
        json!({"stock_percent":percent,"run":run,"steps":steps,"worst_l1":worst,
        "different_onset_existence":missing,"max_onset_shift":shift,
        "field_ns":distribution(timing.0),"wicking_ns":distribution(timing.1)})
    );
}

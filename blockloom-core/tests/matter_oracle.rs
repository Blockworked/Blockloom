//! Local field checks against independent solutions. Tick boundaries are the observations.

#[path = "matter_oracle/mixed.rs"]
mod mixed;

use blockloom_core::{
    material_flow::{Edge, Flow, Material, Node},
    matter::{CellSpec, Field, FieldSpec, Link, Stepper, Transition},
};
use std::f64::consts::PI;

fn line(initial: &[u32], capacity: u32, diffuse: u32) -> FieldSpec {
    FieldSpec {
        region: "yard".into(),
        cells: initial
            .iter()
            .enumerate()
            .map(|(i, &water)| CellSpec {
                id: format!("p{i}"),
                capacity,
                water,
                ..Default::default()
            })
            .collect(),
        links: (1..initial.len() as u32)
            .map(|to| Link {
                from: to - 1,
                to,
                rate: capacity,
                diffuse,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

fn read(f: &Field, s: &FieldSpec, i: usize, key: &str) -> i64 {
    f.read(s, &s.cells[i].id, key).unwrap()
}

// First six share a histogram. The rest use Study 468's default_rng(468)
// draws in [0, 9), keeping rows where the left cell starts below four.
const CASES: [[u32; 4]; 54] = [
    [3, 0, 1, 8],
    [3, 0, 8, 1],
    [3, 1, 0, 8],
    [3, 1, 8, 0],
    [3, 8, 0, 1],
    [3, 8, 1, 0],
    [0, 7, 3, 8],
    [0, 3, 8, 0],
    [3, 4, 0, 6],
    [0, 8, 4, 4],
    [3, 1, 8, 4],
    [0, 0, 2, 8],
    [2, 3, 5, 7],
    [2, 1, 1, 2],
    [1, 3, 7, 3],
    [2, 6, 4, 1],
    [0, 3, 0, 6],
    [0, 0, 4, 1],
    [2, 8, 7, 6],
    [0, 4, 1, 3],
    [2, 8, 4, 0],
    [1, 8, 4, 1],
    [1, 1, 5, 4],
    [3, 0, 0, 2],
    [1, 2, 7, 8],
    [1, 3, 1, 1],
    [3, 0, 2, 3],
    [0, 1, 7, 7],
    [0, 7, 2, 4],
    [3, 3, 0, 0],
    [0, 7, 4, 8],
    [1, 8, 2, 7],
    [0, 3, 0, 1],
    [3, 0, 8, 5],
    [3, 3, 4, 5],
    [2, 8, 2, 8],
    [2, 7, 1, 1],
    [3, 8, 3, 2],
    [2, 2, 8, 8],
    [1, 2, 5, 4],
    [0, 3, 1, 7],
    [3, 1, 1, 0],
    [0, 6, 4, 1],
    [3, 5, 2, 1],
    [3, 2, 3, 4],
    [3, 2, 5, 4],
    [1, 2, 1, 6],
    [0, 6, 6, 2],
    [2, 8, 3, 8],
    [1, 7, 8, 1],
    [3, 4, 3, 4],
    [0, 2, 7, 3],
    [3, 5, 1, 8],
    [1, 7, 3, 7],
];

// Solve the no-flux path by cosine modes of its graph Laplacian.
fn exact(initial: [u32; 4]) -> impl Fn(f64) -> [f64; 4] {
    let mut modes = [[0.; 4]; 4];
    let mut rates = [0.; 4];
    for (k, mode) in modes.iter_mut().enumerate() {
        let a = PI * k as f64 / 4.;
        rates[k] = 2. * (a.cos() - 1.);
        let values = [0.5, 1.5, 2.5, 3.5].map(|i| (a * i).cos());
        let norm = values.iter().map(|v| v * v).sum::<f64>();
        let amplitude = initial
            .iter()
            .zip(values)
            .map(|(&x, v)| x as f64 * v)
            .sum::<f64>()
            / norm;
        *mode = values.map(|v| amplitude * v);
    }
    move |t| {
        let mut result = [0.; 4];
        for (mode, rate) in modes.iter().zip(rates) {
            let decay = (rate * t).exp();
            for (sum, v) in result.iter_mut().zip(mode) {
                *sum += decay * v;
            }
        }
        result
    }
}

#[test]
fn coarse_euler_can_preserve_every_drop_and_still_invent_wetting() {
    let mut wrong = 0;
    let mut worst = 0f64;
    for x in CASES {
        let solve = exact(x);
        let mut amounts = x.map(|n| i64::from(n) * 100_000_000);
        let total = amounts.iter().sum::<i64>();
        assert!(Stepper::new(&line(&x, 8, 500)).is_err());
        let (mut actual, mut expected) = (false, false);
        for tick in 1..=16 {
            // Run the rejected dt=0.5 stencil as an independent negative control.
            let [a, b, c, d] = amounts;
            let (p, q, r) = ((a - b) / 2, (b - c) / 2, (c - d) / 2);
            amounts = [a - p, b + p - q, c + q - r, d + r];
            let reference = solve(f64::from(tick) * 0.5);
            assert_eq!(amounts.iter().sum::<i64>(), total);
            assert!(amounts.iter().all(|&n| (0..=800_000_000).contains(&n)));
            let error = amounts
                .iter()
                .zip(reference)
                .map(|(&n, y)| (n as f64 - y * 1e8).abs())
                .sum::<f64>();
            worst = worst.max(error / total as f64);
            actual |= amounts[0] >= 400_000_000;
            expected |= reference[0] >= 4.;
        }
        wrong += usize::from(actual != expected);
    }
    eprintln!("Rejected dt 0.5, worst relative L1 {worst:.7}, occurrence errors {wrong}");
    assert_eq!(wrong, 5);
}

#[test]
fn sampled_onset_and_every_cell_against_spectral_and_stock_wicking() {
    const UNIT: u32 = 100_000_000;
    let mut previous = 1.;
    for diffuse in [40, 20, 10, 5] {
        let dt = diffuse as f64 / 1000.;
        let mut worst = 0f64;
        let mut onsets = 0;
        let mut wrong = 0;
        let mut early_or_late = Vec::new();
        for x in CASES {
            let solve = exact(x);
            let initial = x.map(|v| v * UNIT);
            let total = initial.iter().map(|&v| i64::from(v)).sum::<i64>();
            let mut spec = line(&initial, 8 * UNIT, diffuse);
            spec.cells[0].wet_at = 4 * UNIT;
            let mut f = Field::new(&spec).unwrap();
            let mut kernel = Stepper::new(&spec).unwrap();
            let mut cheap = Flow::default();
            cheap.reset(x.map(|v| Node::new(Material::new(8., 1.), v as f64)));
            let edges = [0, 1, 2].map(|a| Edge { a, b: a + 1 });
            let mut first = None;
            let mut expected = None;
            for tick in 1..=8000 / diffuse {
                kernel.step(&mut f, |_, _| 0).unwrap();
                cheap.step(&edges, dt);
                let reference = solve(tick as f64 * dt);
                let mut sum = 0;
                let mut error = 0.;
                for (i, truth) in reference.into_iter().enumerate() {
                    let n = kernel.read(&f, &spec.cells[i].id, "water").unwrap();
                    assert!((0..=i64::from(8 * UNIT)).contains(&n));
                    sum += n;
                    error += (n as f64 - truth * UNIT as f64).abs();
                    // The averaging matrix cannot increase max error. Two faces round per tick.
                    let drift = n as f64 - cheap.nodes[i].moisture * UNIT as f64;
                    assert!(drift.abs() <= 2. * tick as f64 + 1e-3);
                }
                assert_eq!(sum, total);
                worst = worst.max(error / total as f64);
                let wet = kernel.read(&f, &spec.cells[0].id, "wet").unwrap();
                assert_eq!(wet, i64::from(f.inventories()[0].water >= 4 * UNIT));
                if wet == 1 {
                    first.get_or_insert(tick);
                }
                assert_eq!(f.inventories()[0].first_wet, first.map(u64::from));
                if reference[0] >= 4. {
                    expected.get_or_insert(tick);
                }
            }
            onsets += usize::from(expected.is_some());
            wrong += usize::from(first.is_some() != expected.is_some());
            if let (Some(a), Some(b)) = (first, expected)
                && a.abs_diff(b) > 1
            {
                early_or_late.push((x, a, b));
            }
            if diffuse == 5 && x[1] == 8 && x[0] == 3 && total == 12 * i64::from(UNIT) {
                let crossing = if x[2] == 0 {
                    0.37893174200095187
                } else {
                    0.3514428175122008
                };
                assert!((first.unwrap() as f64 * dt - crossing).abs() <= dt);
            }
        }
        eprintln!(
            "54 paths dt {dt}, worst relative L1 {worst:.7}, occurrence errors {wrong}, outside one tick {early_or_late:?}"
        );
        assert_eq!(onsets, 16);
        assert_eq!(wrong, 0);
        assert!(worst < previous * 0.55);
        previous = worst;
        if diffuse == 5 {
            assert!(worst < 0.02);
            // Keep the measured limit of this discrete rule visible.
            assert_eq!(early_or_late, vec![([2, 8, 4, 0], 189, 191)]);
        }
    }
}

#[test]
fn refining_a_closed_slab_converges_to_the_cell_averages() {
    let mut previous = 1.;
    for n in [8usize, 16, 32] {
        let angle = PI / n as f64;
        let mean = 50_000_000.;
        let scale = 30_000_000. * (angle / 2.).sin() / (angle / 2.);
        let average = |i: usize, t: f64| {
            mean + scale * ((i as f64 + 0.5) * angle).cos() * (-PI * PI * t).exp()
        };
        let initial: Vec<_> = (0..n).map(|i| average(i, 0.).round() as u32).collect();
        let total = initial.iter().map(|&v| i64::from(v)).sum::<i64>();
        let spec = line(&initial, 100_000_000, 125);
        let mut f = Field::new(&spec).unwrap();
        let mut kernel = Stepper::new(&spec).unwrap();
        let mut worst = 0f64;
        for tick in 1..=n * n / 2 {
            kernel.step(&mut f, |_, _| 0).unwrap();
            let t = tick as f64 / (8 * n * n) as f64;
            let mut sum = 0;
            let mut error = 0.;
            for i in 0..n {
                let actual = i64::from(f.inventories()[i].water);
                assert!((0..=100_000_000).contains(&actual));
                sum += actual;
                error += (actual as f64 - average(i, t)).abs();
            }
            assert_eq!(sum, total);
            worst = worst.max(error / total as f64);
        }
        eprintln!("slab n {n}, worst relative L1 {worst:.8}");
        assert!(worst < 0.02 && worst < previous * 0.3);
        previous = worst;
    }
}

// The two stores have a shared closed ledger. Integrate only the left store.
// The right store has a latent interval from 1,000 to 201,000.
fn reference_step(state: [f64; 2], dt: f64) -> [f64; 2] {
    let rate = |[water, heat]: [f64; 2]| {
        let q = (water / 50_000_000. - (50_000_000. - water) / 20_000_000.) * 20_000_000.;
        let right = 800_000. - heat;
        let temp = if right < 1000. {
            right
        } else if right <= 201_000. {
            1000.
        } else {
            right - 200_000.
        };
        let advected = q * heat / (50_000_000. + water);
        [-q, temp - heat - advected]
    };
    let integrate = |v: [f64; 2], h: f64| [state[0] + v[0] * h, state[1] + v[1] * h];
    let a = rate(state);
    let b = rate(integrate(a, dt / 2.));
    let c = rate(integrate(b, dt / 2.));
    let d = rate(integrate(c, dt));
    integrate(
        std::array::from_fn(|i| a[i] + 2. * (b[i] + c[i]) + d[i]),
        dt / 6.,
    )
}

#[test]
fn unequal_porosity_advection_conduction_and_latent_heat_against_rk4() {
    let mut previous = [1.; 2];
    for diffuse in [40, 20, 10, 5] {
        let mut spec = line(&[50_000_000, 0], 50_000_000, diffuse);
        spec.cells[0].heat = 800_000;
        spec.cells[1].capacity = 20_000_000;
        spec.cells[1].wet_at = 10_000_000;
        spec.cells[1].latent = 200_000;
        spec.links[0].conduct = diffuse;
        let mut f = Field::new(&spec).unwrap();
        let mut kernel = Stepper::new(&spec).unwrap();
        let mut reference = [50_000_000., 800_000.];
        let mut errors = [0f64; 2];
        let mut expected = [None; 2];
        let mut observed = [None; 2];
        for tick in 1..=4000 / diffuse {
            kernel.step(&mut f, |_, _| 0).unwrap();
            for _ in 0..32 {
                reference = reference_step(reference, diffuse as f64 / 32_000.);
            }
            for (i, (property, total, level, flag)) in [
                ("water", 50_000_000, 10_000_000, "wet"),
                ("heat", 800_000, 201_000, "hot"),
            ]
            .into_iter()
            .enumerate()
            {
                let left = read(&f, &spec, 0, property);
                let right = read(&f, &spec, 1, property);
                assert!(left >= 0 && right >= 0);
                assert_eq!(left + right, total);
                assert_eq!(read(&f, &spec, 1, flag), i64::from(right >= level));
                errors[i] = errors[i].max(2. * (left as f64 - reference[i]).abs() / total as f64);
                if total as f64 - reference[i] >= level as f64 {
                    expected[i].get_or_insert(tick);
                }
                if right >= level {
                    observed[i].get_or_insert(tick);
                }
            }
            assert!((0..=20_000_000).contains(&read(&f, &spec, 1, "water")));
        }
        eprintln!(
            "coupled per mille {diffuse}, relative L1 {errors:?}, wet/hot {observed:?}, reference {expected:?}"
        );
        for i in 0..2 {
            assert!(errors[i] < 0.02 && errors[i] < previous[i] * 0.6);
            assert!(expected[i].unwrap().abs_diff(observed[i].unwrap()) <= 1);
        }
        previous = errors;
    }
}

#[test]
fn pumps_do_not_respend_incoming_water_or_publish_intermediate_heat() {
    let mut masked = 0;
    for case in 0..3125u32 {
        let [a, b, c, r, s] = [1, 5, 25, 125, 625].map(|place| case / place % 5);
        let mut spec = line(&[a, b, c], 4, 0);
        for (link, rate) in spec.links.iter_mut().zip([r, s]) {
            link.rate = rate;
            link.pump = true;
        }
        spec.cells[0].heat = (a + 4) * 8;
        spec.cells[1].heat = (b + 4) * 17;
        spec.cells[2].heat = 980;
        spec.cells[2].heater = "heater".into();
        spec.cells[2].latent = 5;
        spec.cells[2].wet_at = 2;
        spec.cells[2].load = 1;
        spec.cells[2].strength = 6;
        // Both cuts use the same frozen inventories, including the free space.
        let x = r.min(a).min(4 - b);
        let y = s.min(b).min(4 - c);
        let water = [a - x, b + x - y, c + y];
        let heat = [(a + 4 - x) * 8, (b + 4 - y) * 17 + x * 8, 955 + y * 17];
        let flags =
            |w: u32, h: u32| u8::from(w >= 2) + 2 * u8::from(h >= 1005) + 4 * u8::from(w > 2);
        let before = flags(c, 980);
        let after = flags(water[2], heat[2]);
        masked += usize::from(heat[2] + 25 >= 1005 && heat[2] < 1005);
        let mut f = Field::new(&spec).unwrap();
        f.step(&spec, |_, _| 0).unwrap();
        assert_eq!((f.supplied, f.removed), (0, 25));
        for i in 0..3 {
            assert_eq!(read(&f, &spec, i, "water"), i64::from(water[i]));
            assert_eq!(read(&f, &spec, i, "heat"), i64::from(heat[i]));
        }
        let expected = (before != after).then_some(Transition {
            cell: 2,
            before,
            after,
        });
        assert_eq!(f.transitions(), expected.as_slice());
        assert_eq!(read(&f, &spec, 2, "changed"), i64::from(before != after));
        assert_eq!(read(&f, &spec, 2, "stress"), i64::from(water[2] + 1));
        assert_eq!(read(&f, &spec, 2, "failed"), i64::from(water[2] > 2));
    }
    assert!(masked > 0);
}

#[test]
fn competing_pumps_follow_the_declared_priority_and_both_budgets() {
    for incoming in [false, true] {
        for reverse in [false, true] {
            for stock in 0..=5 {
                for room in 0..=5 {
                    let mut spec = line(&[stock, 5 - room, stock], 5, 0);
                    if !incoming {
                        spec.cells[1].water = stock;
                        spec.cells[0].water = 5 - room;
                        spec.cells[2].water = 5 - room;
                    }
                    for (i, link) in spec.links.iter_mut().enumerate() {
                        link.pump = true;
                        let edge = i as u32 * 2;
                        (link.from, link.to) = if incoming { (edge, 1) } else { (1, edge) };
                        link.rate = 4;
                    }
                    if reverse {
                        spec.links.reverse();
                    }
                    // Exhaust the feasible pairs in the authored priority order.
                    let (x, y) = (0..=4)
                        .flat_map(|x| (0..=4).map(move |y| (x, y)))
                        .filter(|&(x, y)| {
                            if incoming {
                                x <= stock && y <= stock && x + y <= room
                            } else {
                                x <= room && y <= room && x + y <= stock
                            }
                        })
                        .max()
                        .unwrap();
                    let mut f = Field::new(&spec).unwrap();
                    f.step(&spec, |_, _| 0).unwrap();
                    let [left, right] = if reverse { [y, x] } else { [x, y] };
                    let expected = if incoming {
                        [stock - left, 5 - room + x + y, stock - right]
                    } else {
                        [5 - room + left, stock - x - y, 5 - room + right]
                    };
                    for (i, value) in expected.into_iter().enumerate() {
                        assert_eq!(read(&f, &spec, i, "water"), i64::from(value));
                    }
                }
            }
        }
    }
}

#[test]
fn passive_ring_survives_face_and_cell_permutation_at_large_inventories() {
    let mut a = line(
        &[1_000_000_000, 0, 13, 2, 500_000_000, 71],
        1_000_000_000,
        250,
    );
    a.links.push(Link {
        from: 5,
        to: 0,
        rate: u32::MAX,
        diffuse: 250,
        ..Default::default()
    });
    for (i, c) in a.cells.iter_mut().enumerate() {
        c.capacity -= i as u32 * 11_111;
        c.wet_at = 200_000_000;
        c.heat = if i % 2 == 0 { u32::MAX } else { 0 };
        c.latent = i as u32 * 100_000_000;
    }
    for l in &mut a.links {
        l.conduct = 250;
    }
    let mut b = a.clone();
    b.cells.reverse();
    b.links.reverse();
    for l in &mut b.links {
        (l.from, l.to) = (5 - l.from, 5 - l.to);
    }
    let mut f = Field::new(&a).unwrap();
    let mut g = Field::new(&b).unwrap();
    let mut left = Stepper::new(&a).unwrap();
    let mut right = Stepper::new(&b).unwrap();
    for _ in 0..100 {
        left.step(&mut f, |_, _| 0).unwrap();
        right.step(&mut g, |_, _| 0).unwrap();
        assert!(f.inventories().iter().eq(g.inventories().iter().rev()));
        let events = g.transitions().iter().rev().map(|e| Transition {
            cell: 5 - e.cell,
            ..*e
        });
        assert!(f.transitions().iter().copied().eq(events));
        let water = f
            .inventories()
            .iter()
            .map(|s| u64::from(s.water))
            .sum::<u64>();
        let heat = f.inventories().iter().map(|s| s.heat).sum::<u64>();
        assert_eq!((water, heat), (1_500_000_086, 3 * u64::from(u32::MAX)));
        for (s, c) in f.inventories().iter().zip(&a.cells) {
            assert!(s.water <= c.capacity);
        }
    }
}

#[test]
fn actor_reservoir_supply_is_explicit_and_does_not_refill_a_finite_store() {
    let spec = line(&[100, 0], 100, 250);
    let mut f = Field::new(&spec).unwrap();
    let mut cheap = Flow::new([
        Material {
            reservoir: true,
            ..Material::new(100., 1.)
        },
        Material::new(100., 1.),
    ]);
    cheap.step(&[Edge { a: 0, b: 1 }], 0.25);
    cheap.set_moisture(1, 60.);
    assert_eq!(cheap.imbalance(), 0.);
    assert_eq!((cheap.total(), cheap.supplied), (160., 60.));
    f.step(&spec, |_, _| 0).unwrap();
    assert_eq!([0, 1].map(|i| read(&f, &spec, i, "water")), [75, 25]);
}

#[test]
fn yard_tape_survives_reopening_before_each_transition() {
    let spec = FieldSpec::demo();
    let mut field = Field::new(&spec).unwrap();
    let mut stepper = Stepper::new(&spec).unwrap();
    let mut tape = Vec::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.json");
    for t in 1u64..=141 {
        if matches!(t, 36 | 65 | 84 | 88 | 141) {
            std::fs::write(&path, serde_json::to_vec(&field).unwrap()).unwrap();
            field = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            field.validate(&spec).unwrap();
            stepper = Stepper::new(&spec).unwrap();
        }
        stepper
            .step(&mut field, |region, key| {
                assert_eq!(region, "yard");
                i64::from(match key {
                    "valve" => t <= 80,
                    "dig" => (26..=80).contains(&t),
                    "heat" => (41..=80).contains(&t),
                    "return" => (81..=140).contains(&t),
                    other => panic!("unexpected control {other}"),
                })
            })
            .unwrap();
        assert_eq!(field.tick, t);
        let revision: u64 = match t {
            1..=25 => 1,
            26..=80 => 2,
            81..=140 => 3,
            _ => 4,
        };
        assert_eq!(field.topology, revision);
        let water = [0, 1, 2].map(|i| read(&field, &spec, i, "water"));
        let heat = [0, 1, 2].map(|i| read(&field, &spec, i, "heat"));
        assert_eq!(water.iter().sum::<i64>(), 10_000);
        assert_eq!(field.supplied, 50 * t.saturating_sub(40).min(40));
        assert_eq!(
            heat.iter().sum::<i64>() as u64 + field.removed,
            field.supplied
        );
        for e in field.transitions() {
            assert_eq!(e.cell, 2);
            tape.push((t, e.before, e.after, water, heat));
        }
    }
    // Independently evaluated by rational face fluxes and integer parcel heat.
    assert_eq!(
        tape,
        [
            (36, 0, 5, [5680, 3797, 523], [0, 0, 0]),
            (65, 5, 7, [4561, 4546, 893], [0, 0, 1250]),
            (84, 7, 2, [5512, 4066, 422], [322, 0, 1578]),
            (88, 2, 0, [6414, 3586, 0], [589, 0, 1211]),
        ]
    );
    assert_eq!(field.inventories()[2].first_wet, Some(36));
    assert_eq!(field.removed, 1411);
    assert_eq!(
        [0, 1, 2].map(|i| read(&field, &spec, i, "water")),
        [10_000, 0, 0]
    );
}

#[test]
fn refined_transport_observes_only_the_accepted_boundary() {
    for substeps in [2, 4, 8] {
        let mut worst = 0.0f64;
        let mut late = 0;
        let mut count = 0;
        for x in CASES {
            let mut spec = line(&x.map(|x| x * 100_000_000), 800_000_000, 5);
            spec.cells[0].wet_at = 400_000_000;
            spec.substeps = substeps;
            let mut f = Field::new(&spec).unwrap();
            let mut k = Stepper::new(&spec).unwrap();
            let reference = exact(x);
            let mut first = None;
            for tick in 1..=1600 {
                k.step(&mut f, |_, _| 0).unwrap();
                let r = reference(tick as f64 * 0.005);
                if r[0] >= 4. {
                    first.get_or_insert(tick);
                }
                let total = x.iter().sum::<u32>() as u64;
                assert_eq!(
                    f.inventories()
                        .iter()
                        .map(|s| u64::from(s.water))
                        .sum::<u64>(),
                    total * 100_000_000
                );
                let error = f
                    .inventories()
                    .iter()
                    .zip(r)
                    .map(|(s, y)| (s.water as f64 / 1e8 - y).abs())
                    .sum::<f64>()
                    / total as f64;
                worst = worst.max(error);
            }
            let actual = f.inventories()[0].first_wet;
            assert_eq!(actual.is_some(), first.is_some(), "{x:?}");
            if let Some(t) = actual {
                count += 1;
                late = late.max(t.abs_diff(first.unwrap()));
            }
        }
        eprintln!("refined {substeps} L1 {worst:.8} maximum onset error {late} observations");
        assert_eq!(count, 16);
        assert!(worst < 0.02 && late <= 1);
    }
}

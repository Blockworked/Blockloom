//! Rebuild each store from retained stock and incoming parcels in a small mixed network.
use super::*;
use blockloom_core::matter::Response;

const SPACE: [i128; 5] = [47, 211, 83, 97, 31];
const LATENT: [i128; 5] = [237, 0, 51, 400, 3];
const INLETS: [(usize, usize); 7] = [(0, 1), (1, 2), (2, 3), (3, 4), (4, 1), (1, 3), (2, 0)];

fn temperature(h: i128, i: usize) -> i128 {
    h.min(1000) + (h - 1000 - LATENT[i]).max(0)
}

fn load(w: [i128; 5]) -> [i128; 5] {
    // Two stacks, 0 on 1 on 2 and 4 on 3. Each empty store weighs seven.
    [0, w[0] + 7, w[0] + w[1] + 14, w[4] + 7, 0]
}

fn flags(w: [i128; 5], h: [i128; 5], i: usize) -> u8 {
    let wet = w[i] >= SPACE[i] / 2;
    let failed = load(w)[i] + w[i] + 7 > if wet { 65 } else { 131 };
    let hot = h[i] >= 1000 + LATENT[i];
    u8::from(wet) | (u8::from(hot) << 1) | (u8::from(failed) << 2)
}

fn network(w: [i128; 5], h: [i128; 5]) -> FieldSpec {
    let cells = (0..5)
        .map(|i| CellSpec {
            id: format!("p{i}"),
            capacity: SPACE[i] as u32,
            water: w[i] as u32,
            heat: h[i] as u32,
            wet_at: (SPACE[i] / 2) as u32,
            load: 7,
            strength: 131,
            rests_on: ["p1", "p2", "", "", "p3"][i].into(),
            heater: ["boil", "", "cool", "", "boil"][i].into(),
            latent: LATENT[i] as u32,
        })
        .collect();
    let links = INLETS
        .iter()
        .enumerate()
        .map(|(i, &(a, b))| Link {
            from: a as u32,
            to: b as u32,
            pump: i >= 4,
            diffuse: 175,
            conduct: 125,
            rate: 97,
            valve: ["", "", "", "gate", "gate", "fill", "fill"][i].into(),
            watch: ["", "", "p2", "", "", "p3", "p0"][i].into(),
            when: match i {
                2 => Response::Failed,
                5 => Response::Cold,
                6 => Response::Dry,
                _ => Response::Wet,
            },
        })
        .collect();
    FieldSpec {
        region: "bench".into(),
        cells,
        links,
        ..Default::default()
    }
}

#[test]
fn mixed_cycles_reconstruct_every_reservation_bearing_and_phase() {
    let mut seed = 468u64;
    let mut draw = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        i128::from(seed >> 32)
    };
    let (mut crossings, mut capped, mut reopens) = (0, 0, 0);
    for run in 0..512 {
        let mut w = SPACE.map(|c| draw() % (c + 1));
        let mut h = LATENT.map(|l| 924 + draw() % (l + 170));
        let water: i128 = w.iter().sum();
        let heat: i128 = h.iter().sum();
        let spec = network(w, h);
        let mut engine = Stepper::new(&spec).unwrap();
        let mut f = Field::new(&spec).unwrap();
        let mut first = std::array::from_fn::<_, 5, _>(|i| (w[i] >= SPACE[i] / 2).then_some(0));
        let mut changed = [0; 5];
        let mut previous = [
            true,
            true,
            flags(w, h, 2) & 4 != 0,
            false,
            false,
            false,
            false,
        ];
        let (mut source, mut sink, mut revision) = (0i128, 0i128, 0);
        for tick in 1..=80 {
            let [gate, fill, boil, cool] = [0; 4].map(|_| draw() % 2 != 0);
            let before = std::array::from_fn::<_, 5, _>(|i| flags(w, h, i));
            let on = [
                true,
                true,
                before[2] & 4 != 0,
                gate,
                gate,
                fill && before[3] & 2 == 0,
                fill && before[0] & 1 == 0,
            ];
            revision += u64::from(on != previous);
            previous = on;
            let mut parcels = [[0; 5]; 5];
            let mut incoming = [0; 5];
            let mut remaining = w;
            for (i, &(a, b)) in INLETS.iter().enumerate().filter(|(i, _)| on[*i]) {
                let head = w[a] * SPACE[b] - w[b] * SPACE[a];
                let request = if i >= 4 {
                    97
                } else {
                    (head * 7 / (40 * SPACE[a].max(SPACE[b]))).clamp(-97, 97)
                };
                let (from, to) = if request < 0 { (b, a) } else { (a, b) };
                let n = request
                    .abs()
                    .min(remaining[from])
                    .min(SPACE[to] - w[to] - incoming[to]);
                capped += usize::from(n < request.abs());
                remaining[from] -= n;
                incoming[to] += n;
                parcels[from][to] += n;
            }
            let mut mixed = h;
            for a in 0..5 {
                for b in 0..5 {
                    let parcel = parcels[a][b] * h[a] / (SPACE[a] + w[a]);
                    mixed[b] += parcel;
                    mixed[a] -= parcel;
                }
                w[a] = remaining[a] + incoming[a];
            }
            h = mixed;
            for (i, &(a, b)) in INLETS.iter().enumerate() {
                if on[i] {
                    let q = (temperature(mixed[a], a) - temperature(mixed[b], b)) / 8;
                    h[a] -= q;
                    h[b] += q;
                }
            }
            for (i, active) in [(0, boil), (2, cool), (4, boil)] {
                let q = if active { 50 } else { -25.min(h[i]) };
                h[i] += q;
                source += q.max(0);
                sink += (-q).max(0);
            }
            engine
                .step(&mut f, |region, k| {
                    assert_eq!(region, "bench");
                    if match k {
                        "gate" => gate,
                        "fill" => fill,
                        "boil" => boil,
                        "cool" => cool,
                        _ => unreachable!(),
                    } {
                        1
                    } else {
                        -1
                    }
                })
                .unwrap();
            assert_eq!(
                (f.tick, f.topology, f.supplied, f.removed),
                (tick, revision, source as u64, sink as u64)
            );
            assert_eq!(w.iter().sum::<i128>(), water);
            assert_eq!(h.iter().sum::<i128>(), heat + source - sink);
            let mut expected = Vec::new();
            for i in 0..5 {
                let now = flags(w, h, i);
                if now != before[i] {
                    changed[i] = tick;
                    expected.push(Transition {
                        cell: i as u32,
                        before: before[i],
                        after: now,
                    });
                }
                if now & 1 != 0 {
                    first[i].get_or_insert(tick);
                }
                let stock = &f.inventories()[i];
                assert!((0..=SPACE[i]).contains(&w[i]) && h[i] >= 0);
                assert_eq!(
                    (
                        i128::from(stock.water),
                        i128::from(stock.heat),
                        i128::from(stock.supported)
                    ),
                    (w[i], h[i], load(w)[i]),
                    "run {run} tick {tick} store {i}"
                );
                assert_eq!((stock.first_wet, stock.changed), (first[i], changed[i]));
                assert_eq!(stock.open, [false, true, true, on[2], gate][i]);
            }
            assert_eq!(f.transitions(), expected);
            crossings += expected.len();
            if tick % 11 == 0 {
                f = serde_json::from_slice(&serde_json::to_vec(&f).unwrap()).unwrap();
                f.validate(&spec).unwrap();
                engine = Stepper::new(&spec).unwrap();
                reopens += 1;
            }
        }
    }
    eprintln!(
        "Mixed oracle, {crossings} flag changes, {capped} capped proposals and {reopens} reopens"
    );
    assert!(crossings > 10000 && capped > 10000);
}

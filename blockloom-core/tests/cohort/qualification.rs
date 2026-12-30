use super::*;
use std::mem::size_of;
use std::time::Duration;

fn times(label: &str, mut measurements: Vec<Duration>) {
    measurements.sort();
    let p = |n: usize| measurements[(measurements.len() * n).div_ceil(100) - 1];
    eprintln!(
        "{label} n={} p50 {:?} p95 {:?} p99 {:?} max {:?}",
        measurements.len(),
        p(50),
        p(95),
        p(99),
        p(100)
    );
}

#[test]
#[ignore = "native timings, run separately with --release --ignored --nocapture"]
fn cost_of_one_receipt_and_full_reprediction() {
    for r in [
        rules(Profile::Rollback),
        Rules {
            profile: Profile::Rollback,
            arena: Arena {
                sluice_ticks: 18,
                ..Arena::relay()
            },
        },
    ] {
        eprintln!("Fill ticks {}", r.arena.sluice_ticks);
        measure(r);
    }
}

fn measure(r: Rules) {
    let mut h = host(&r);
    for t in 0..600 {
        for (seat, dx) in [(0, 1), (1, -1)] {
            let cmd = command(
                &h,
                seat,
                Input {
                    dx,
                    dy: 0,
                    dash: t % 91 == 0,
                },
            );
            h.submit(seat as usize, cmd);
        }
        seal(&mut h);
    }
    let (base, tail) = h.history();
    let serialized = serde_json::to_vec(&(base, tail)).unwrap().len();
    let guesses = size_of::<(Command, State)>() * WINDOW;
    let receipts = size_of::<Receipt>() * WINDOW
        + tail
            .iter()
            .map(|row| row.effects.capacity() * size_of::<Effect>())
            .sum::<usize>();
    eprintln!(
        "checkpoint {} B, sealed suffix {} B, guesses {} B, checkpoint+suffix JSON {} B",
        size_of::<Checkpoint>(),
        receipts,
        guesses,
        serialized
    );
    let mut restore = Vec::new();
    for _ in 0..250 {
        let start = Instant::now();
        let recovered = Authority::restore(
            r.arena.clone(),
            BUILD,
            base,
            base.anchor(),
            tail.iter().cloned(),
        )
        .unwrap();
        restore.push(start.elapsed());
        assert_eq!(recovered.sealed(), h.sealed());
    }
    times("restore 120", restore);

    for depth in [0, 1, 6, 12, 30, 60, 120] {
        let mut measurements = Vec::new();
        for t in 0..1_000 {
            let mut p = player(&r, &h, 0);
            for i in 0..depth {
                p.propose(Input {
                    dash: i == 0,
                    ..if (i + t) % 13 < 7 { RIGHT } else { LEFT }
                })
                .unwrap();
            }
            h.submit(1, command(&h, 1, if t % 2 == 0 { RIGHT } else { LEFT }));
            let receipt = seal(&mut h);
            let start = Instant::now();
            let effects = std::hint::black_box(p.receive(std::slice::from_ref(&receipt)).unwrap());
            measurements.push(start.elapsed());
            assert_eq!(effects, receipt.effects);
            assert_eq!(p.depth(), depth);
            assert_eq!(p.confirmed(), h.sealed());
        }
        times(&format!("repredict {depth}"), measurements);
    }
}

//! Requested heap bytes, isolated from the uninstrumented timing process.
#[path = "../tests/support/allocated.rs"]
mod allocated;
#[path = "material_bench/workload.rs"]
mod workload;

use allocated::{LIVE, PEAK};
use blockloom_core::living::{
    Answer, LivingSpec, Providers, World,
    spec::{CommandSpec, StepSpec},
    state::Outcome,
    store,
};
use blockloom_core::matter::{Field, FieldSpec, Stepper};
use serde_json::json;
use std::sync::atomic::Ordering;

#[derive(serde::Serialize)]
struct Bytes {
    retained: usize,
    peak: usize,
}

fn measure<T>(action: impl FnOnce() -> T) -> (T, Bytes) {
    let start = LIVE.load(Ordering::Relaxed);
    PEAK.store(start, Ordering::Relaxed);
    let output = action();
    let end = LIVE.load(Ordering::Relaxed);
    let high = PEAK.load(Ordering::Relaxed);
    (
        output,
        Bytes {
            retained: end.saturating_sub(start),
            peak: high.saturating_sub(start),
        },
    )
}

fn exercise(label: &str, build: impl FnOnce() -> Option<FieldSpec>, edits: usize) {
    let (recipe, authored) = measure(|| {
        let keys: serde_json::Map<_, _> =
            (0..edits).map(|i| (format!("gate{i}"), json!(0))).collect();
        let mut spec: LivingSpec = serde_json::from_value(json!({
            "enabled":true,"regions":[{"id":"lab","fields":keys}]
        }))
        .unwrap();
        spec.materials = build();
        spec
    });
    let kernel = recipe.materials.as_ref().map(|spec| {
        let (mut field, state) = measure(|| Field::new(spec).unwrap());
        let (mut solver, compiled) = measure(|| Stepper::new(spec).unwrap());
        let (_, steps) = measure(|| {
            for t in 0..100 {
                solver.step(&mut field, |_, _| t % 2).unwrap();
            }
        });
        field.validate(spec).unwrap();
        json!({"field":state,"compiled":compiled,"scratch":solver.scratch_bytes(),
               "plan":solver.plan_bytes(),"steps":steps})
    });
    let (mut world, created) = measure(|| World::new(&recipe, &Providers::default()).unwrap());
    let (snapshot, kept) = measure(|| world.save());
    let mut queue = world.queue_bytes();
    let (_, catch_up) = measure(|| {
        if recipe.materials.is_some() {
            assert_eq!(world.pass(1000), 100);
            for i in 0..100 {
                if edits > 0 {
                    let reply = world.ask(CommandSpec {
                        from: "bench".into(),
                        number: i + 1,
                        region: "lab".into(),
                        steps: (0..edits)
                            .map(|n| StepSpec::Set {
                                of: "here".into(),
                                field: format!("gate{n}"),
                                value: ((i + 1) % 2).to_string(),
                            })
                            .collect(),
                        ..Default::default()
                    });
                    assert!(
                        matches!(reply,Answer::Did(r) if matches!(r.outcome,Outcome::Done{..}))
                    );
                }
                assert_eq!(world.run(|done| done == 0).events, 1);
                queue = queue.max(world.queue_bytes());
            }
        }
        assert!(world.settled());
    });
    assert_eq!(snapshot.state.tick, 0);
    drop(snapshot);
    let (bytes, encode) = measure(|| store::copy_bytes(&world.save()).unwrap());
    let (copy, parse) = measure(|| store::copy_from(&bytes).unwrap());
    let (mut restored, rebuild) = measure(|| World::open(copy, &Providers::default()).unwrap());
    let decode = Bytes {
        retained: parse.retained + rebuild.retained,
        peak: parse.peak.max(parse.retained + rebuild.peak),
    };
    assert_eq!(world.digest(), restored.digest());
    println!(
        "{}",
        json!({"label":label,"authored":authored,"kernel":kernel,
        "world":created,"save_held":kept,"catch_up":catch_up,"queue_bytes":queue,
        "encode":encode,"parse":parse,"rebuild":rebuild,"decode":decode,"compressed":bytes.len()})
    );
}

fn main() {
    exercise("empty", || None, 0);
    for (side, p) in [(16, 1), (16, 100), (32, 1), (32, 100)] {
        exercise(
            &format!("{side}/{p}"),
            || {
                let mut grid = workload::grid(side, p, false, 468, true);
                workload::with_advection(&mut grid);
                Some(grid)
            },
            0,
        );
    }
    exercise("edits", || Some(workload::joined(4, 100, 468)), 100);
}

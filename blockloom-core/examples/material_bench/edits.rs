//! Five equal bricks. Change only how many share faces with the centre.
use super::*;
use blockloom_core::living::{
    Answer,
    spec::{CommandSpec, StepSpec},
    state::Outcome,
};

use super::workload::joined;
pub(super) fn run(neighbors: usize, edits: usize, run: usize, batches: usize) {
    let spec = joined(neighbors, edits, 468 + 5 * run as u64);
    let mut control = Field::new(&spec).unwrap();
    let mut reference = Stepper::full(&spec).unwrap();
    let keys: Vec<_> = (0..edits).map(|i| format!("gate{i}")).collect();
    let fields: serde_json::Map<_, _> = keys.iter().map(|k| (k.clone(), json!(0))).collect();
    let mut recipe: LivingSpec = serde_json::from_value(json!({
        "enabled":true, "regions":[{"id":"lab","fields":fields}]
    }))
    .unwrap();
    recipe.materials = Some(spec);
    let mut world = World::new(&recipe, &Providers::default()).unwrap();
    let mut cpu = Vec::new();
    let mut apply = Vec::new();
    let mut reopen = Vec::new();
    let mut high_water = 0;
    let mut journal = 0;
    let mut waits = Vec::new();
    let mut held = 0;
    let mut ready_age = Vec::new();
    for cycle in 0..=batches as i64 {
        // Work skipped by the time policy creates no interval. Accepted work stays owed.
        let accepted = world.pass(1_000);
        held += 1_000 - accepted;
        assert_eq!(accepted, 100);
        high_water = high_water.max(world.behind());
        assert_eq!(world.run(|_| false).events, 0);
        assert_eq!(world.behind(), accepted);
        let mut queued = 0;
        for i in 0..accepted {
            let on = (i + 1) & 1;
            let command = CommandSpec {
                from: "bench".into(),
                number: (cycle * accepted + i + 1) as u64,
                region: "lab".into(),
                steps: keys
                    .iter()
                    .map(|field| StepSpec::Set {
                        of: "here".into(),
                        field: field.clone(),
                        value: on.to_string(),
                    })
                    .collect(),
                ..Default::default()
            };
            let start = Instant::now();
            let reply = world.ask(command);
            let edit = start.elapsed().as_nanos();
            assert!(
                matches!(reply, Answer::Did(ref r) if matches!(r.outcome, Outcome::Done{tick} if tick == world.tick())),
                "{reply:?}"
            );
            let progress = world.run(|n| n == 0);
            let elapsed = start.elapsed().as_nanos();
            queued += elapsed;
            if cycle != 0 {
                apply.push(edit);
                cpu.push(elapsed);
                ready_age.push(queued);
            }
            assert_eq!(progress.events, 1);
            assert_eq!(progress.behind, accepted - i - 1);
            reference.step(&mut control, |_, _| on).unwrap();
            assert_eq!(Some(&control), world.materials());
            assert_eq!(control.topology, control.tick);
            if i == 37 {
                journal = journal.max(serde_json::to_vec(&world.take_log()).unwrap().len());
                let bytes = store::copy_bytes(&world.save()).unwrap();
                let now = Instant::now();
                let mut recovered =
                    World::open(store::copy_from(&bytes).unwrap(), &Providers::default()).unwrap();
                reopen.push(now.elapsed().as_micros());
                assert_eq!(world.digest(), recovered.digest());
                world = recovered;
            }
        }
        assert!(world.settled());
        if cycle != 0 {
            waits.push(queued);
        }
    }
    println!(
        "{}",
        json!({
            "run":run,"neighbors":neighbors,"edits":edits,"cells":control.inventories().len(),
            "intervals":cpu.len(),"command_ns":distribution(apply),"combined_ns":distribution(cpu),
            "pending_max":high_water,"pending_end":world.behind(),"drain_cpu_ns":waits,
            "log_high_bytes":journal,"load_us":reopen, "ready_to_commit_cpu_ns":distribution(ready_age),
            "held_including_warmup":held
        })
    );
}

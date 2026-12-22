//! Steady contact bookkeeping, independent of the Rapier solve.
use blockloom_core::physics::{ColliderId, ContactKind, ContactPayload, ContactTracker, Endpoint};
use std::time::Instant;

#[test]
#[ignore = "timing probe, run alone in release with --ignored --nocapture"]
fn contact_cost() {
    let mut tracker = ContactTracker::default();
    let end = |actor: String| Endpoint {
        collider: ColliderId::from(actor.as_str()),
        body: Some(actor.clone()),
        actor,
    };
    for i in 0..1024 {
        tracker.started(
            end(format!("crate{i}")),
            end("floor".into()),
            ContactKind::Collision,
            Some(ContactPayload::default()),
        );
    }
    tracker.end_tick(0, |_| true);
    assert_eq!(tracker.deliver(1).len(), 1024);
    let mut tick = 0;
    for awake in [true, false] {
        let mut times = Vec::new();
        for _ in 0..21 {
            let start = Instant::now();
            for _ in 0..30 {
                tick += 1;
                tracker.end_tick(tick, |_| awake);
                assert_eq!(
                    tracker.deliver(tick + 1).len(),
                    if awake { 1024 } else { 0 }
                );
            }
            times.push(start.elapsed().as_secs_f64() * 1e6 / 30.);
        }
        times.sort_by(f64::total_cmp);
        println!("1024 pairs, awake={awake}: {:.2} us/tick", times[10]);
    }
}

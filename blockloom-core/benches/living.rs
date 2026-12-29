//! What a living world costs. Run with `cargo bench -p blockloom-core
//! --bench living`; name a case after `--` to run only that one.
//!
//! The workloads are the ones study 466 asks for: named entities that each
//! come up on their own time, with none, 1, 10 and all of them due every
//! tick, a crowd that comes due at once, and regions that send each other
//! something every tick so nothing can be worked out ahead. Each runs with
//! the three ways of keeping the calendar, which have to agree. `hour` is the
//! study's own: two settlements, 128 people, 128 shipments and 64 regions.

use blockloom_core::living::World;
use blockloom_core::living::calendar::Strategy;
use blockloom_core::living::provider::Providers;
use blockloom_core::living::spec::*;
use blockloom_core::living::store;
use serde_json::{Value, json};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

#[path = "../tests/living/hour.rs"]
mod hour;

/// Counts what is in use, for saying how big a world is.
struct Counted;

static IN_USE: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        IN_USE.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static MEMORY: Counted = Counted;

fn in_use() -> usize {
    IN_USE.load(Ordering::Relaxed)
}

fn world(mut value: Value) -> World {
    // The cases say themselves how far behind they get.
    value["limits"]["behind"] = 1_000_000.into();
    let spec: LivingSpec = serde_json::from_value(value).unwrap();
    World::new(&spec, &Providers::default()).unwrap_or_else(|problems| {
        panic!(
            "{}",
            problems
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        )
    })
}

/// `people` spread over `regions`, each coming up every `period` ticks at
/// their own offset: they eat, work and now and then send some on.
fn busy(regions: usize, people: usize, period: i64, history: usize) -> Value {
    json!({
        "enabled": true,
        "limits": {"history": history},
        "resources": [{"id": "food"}, {"id": "goods"}],
        "kinds": [{"id": "person"}],
        "regions": (0..regions).map(|r| json!({"id": format!("r{r}"), "stock": {"food": 1000}})).collect::<Vec<_>>(),
        "routes": (0..regions).map(|r| json!({"id": format!("w{r}"), "from": format!("r{r}"),
            "to": format!("r{}", (r + 1) % regions), "ticks": 30})).filter(|_| regions > 1).collect::<Vec<_>>(),
        "entities": (0..people).map(|p| json!({"id": format!("p{p}"), "kind": "person",
            "home": format!("r{}", p % regions)})).collect::<Vec<_>>(),
        "rules": if period == 0 { json!([]) } else { json!([
            {"id": "start", "trigger": {"on": "every", "ticks": 1_000_000_000, "offset": 1}, "each": "person",
                "steps": [{"do": "signal", "signal": "up", "about": "them", "after": format!("1 + roll({period})")}]},
            {"id": "live", "trigger": {"on": "signal", "signal": "up"}, "steps": [
                {"do": "use", "resource": "food", "amount": "1", "up_to": true},
                {"do": "make", "resource": "food", "amount": "1"},
                {"do": "make", "resource": "goods", "amount": "1", "to": "them"},
                {"do": "set", "field": "mood", "of": "them", "value": "stock.food"},
                {"do": "signal", "signal": "up", "about": "them", "after": period.to_string()}]},
        ]) },
    })
}

/// Everybody wakes at the same moment every 300 ticks.
fn burst(regions: usize, people: usize) -> Value {
    let mut value = busy(regions, people, 1, 64);
    value["rules"] = json!([{"id": "all", "trigger": {"on": "every", "ticks": 300}, "each": "person", "steps": [
        {"do": "make", "resource": "goods", "amount": "1", "to": "them"},
        {"do": "set", "field": "mood", "of": "them", "value": "stock.food"}]}]);
    value
}

/// Every region sends the next one something every tick, over a road that
/// takes one tick.
fn dense(regions: usize) -> Value {
    let mut value = busy(regions, 0, 1, 64);
    for route in value["routes"].as_array_mut().unwrap() {
        route["ticks"] = 1.into();
    }
    value["rules"] = json!([]);
    value["rules"] = (0..regions)
        .map(|r| json!({"id": format!("pass{r}"), "regions": [format!("r{r}")], "trigger": {"on": "every", "ticks": 1},
            "steps": [{"do": "send", "resource": "food", "amount": "1", "to": format!("r{}", (r + 1) % regions)}]}))
        .collect();
    value
}

struct Times(Vec<u64>);

impl Times {
    fn at(&mut self, part: f64) -> f64 {
        self.0.sort_unstable();
        let at = ((self.0.len() as f64 * part) as usize).min(self.0.len() - 1);
        self.0[at] as f64 / 1000.0
    }
}

/// Runs `ticks` one at a time and prints how long each took.
fn run(name: &str, value: Value, warm: i64, ticks: i64) {
    let mut digests = Vec::new();
    for strategy in [Strategy::Wheel, Strategy::Heap, Strategy::Scan] {
        let before = in_use();
        let mut w = world(value.clone());
        // The list is only timed once it is warm: warming it up with it
        // would take longer than everything else together.
        w.use_strategy(Strategy::Wheel);
        w.pass(warm);
        w.catch_up();
        w.use_strategy(strategy);
        let mut times = Times(Vec::new());
        let mut events = 0;
        let whole = Instant::now();
        for _ in 0..ticks {
            w.pass(1);
            let start = Instant::now();
            events += w.catch_up().events;
            times.0.push(start.elapsed().as_nanos() as u64);
            if strategy == Strategy::Scan && whole.elapsed().as_secs() >= 2 {
                break;
            }
        }
        let whole = whole.elapsed();
        if times.0.len() as i64 == ticks {
            digests.push(w.digest());
        }
        println!(
            "{name:<34} {:<6} {:>9} events {:>7.0} ns each   per tick p50 {:>8.1} p95 {:>8.1} p99 {:>8.1} max {:>8.1} us   {:>6} KiB queue of {:>6} KiB",
            format!("{strategy:?}"),
            events,
            whole.as_nanos() as f64 / events.max(1) as f64,
            times.at(0.5),
            times.at(0.95),
            times.at(0.99),
            times.at(1.0),
            w.queue_bytes() / 1024,
            in_use().saturating_sub(before) / 1024,
        );
    }
    assert!(
        digests.windows(2).all(|d| d[0] == d[1]),
        "{name}: they disagree"
    );
}

/// How a budget holds: each frame gets `micros`, and the world is behind by
/// a burst or an absence.
fn drain(name: &str, value: Value, behind: i64, micros: u128) {
    let mut w = world(value);
    // Once before, so the memory freed while building it is tidied up.
    w.pass(behind);
    w.catch_up();
    w.pass(behind);
    let mut times = Times(Vec::new());
    let mut events = 0;
    while w.behind() > 0 {
        let start = Instant::now();
        let progress = w.run(|done| done == 0 || start.elapsed().as_micros() < micros);
        times.0.push(start.elapsed().as_nanos() as u64);
        events += progress.events;
    }
    println!(
        "{name:<34} {behind} ticks behind, {events} events, {micros} us a frame: {} frames, p50 {:.0} p99 {:.0} max {:.0} us",
        times.0.len(),
        times.at(0.5),
        times.at(0.99),
        times.at(1.0),
    );
}

/// Saving, opening and working a journal out again.
fn keep(name: &str, value: Value, ticks: i64) {
    let mut w = world(value);
    w.pass(ticks);
    w.catch_up();
    let time = |what: &mut dyn FnMut()| {
        let start = Instant::now();
        what();
        start.elapsed().as_secs_f64() * 1000.0
    };
    let mut saved = None;
    let copy = time(&mut || saved = Some(w.save()));
    let saved = saved.unwrap();
    let mut bytes = Vec::new();
    let pack = time(&mut || bytes = store::copy_bytes(&saved).unwrap());
    let mut again = None;
    let open = time(&mut || {
        again =
            Some(World::open(store::copy_from(&bytes).unwrap(), &Providers::default()).unwrap());
    });
    let mut digest = String::new();
    let name_it = time(&mut || digest = w.digest());
    assert_eq!(again.unwrap().digest(), digest);
    println!(
        "{name:<34} copy {copy:.2} ms, pack {pack:.1} ms into {} KiB, open {open:.1} ms, digest {name_it:.1} ms",
        bytes.len() / 1024
    );
}

fn main() {
    let only: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .collect();
    let wanted = |name: &str| only.is_empty() || only.iter().any(|o| name.contains(o));
    if wanted("hour") {
        run("hour of two settlements", hour::world(), 0, hour::TICKS);
    }
    for (regions, people) in [(256, 2_000), (1_024, 20_000)] {
        for (part, period) in [("0%", 0), ("1%", 100), ("10%", 10), ("100%", 1)] {
            let name = format!("{regions} regions, {people}, {part} due");
            if wanted(&name) || wanted("due") {
                let ticks = if period == 1 { 100 } else { 600 };
                run(&name, busy(regions, people, period, 64), 210, ticks);
            }
        }
        if wanted("city") {
            // Everybody in one place, waiting for the same signal.
            let name = format!("one city, {people}, 1% due");
            run(&name, busy(1, people, 100, 64), 210, 600);
        }
        if wanted("burst") {
            run(
                &format!("{regions} regions, {people}, burst"),
                burst(regions, people),
                0,
                900,
            );
        }
        if wanted("dense") {
            run(
                &format!("{regions} regions, dense roads"),
                dense(regions),
                10,
                300,
            );
        }
        if wanted("drain") {
            let name = format!("drain {regions}, {people}");
            drain(&format!("{name}, burst"), burst(regions, people), 300, 1500);
            drain(
                &format!("{name}, 10% due"),
                busy(regions, people, 10, 64),
                60,
                1500,
            );
        }
        if wanted("keep") {
            keep(
                &format!("keep {regions}, {people}"),
                busy(regions, people, 100, 64),
                1000,
            );
        }
    }
}

//! Time actual accepted boundaries. Compare complete cuts outside each timer.
#[path = "material_bench/edits.rs"]
mod edits;
#[path = "material_bench/stock.rs"]
mod stock;
use blockloom_core::living::{LivingSpec, Providers, World, store};
use blockloom_core::matter::{Field, FieldSpec, Stepper};
use serde_json::json;
use std::time::Instant;

#[path = "material_bench/workload.rs"]
mod workload;
use workload::{grid, with_advection};
fn distribution(mut v: Vec<u128>) -> [u128; 3] {
    v.sort_unstable();
    [50, 95, 99].map(|p| v[(p * v.len()).div_ceil(100) - 1])
}
fn time(kernel: &mut Stepper, f: &mut Field) -> u128 {
    let now = Instant::now();
    kernel.step(f, |_, _| 0).unwrap();
    now.elapsed().as_nanos()
}
fn recipe(side: usize, p: usize, pattern: &str, thermal: bool, run: usize) -> FieldSpec {
    let layered = matches!(pattern, "layer" | "columns");
    let mut spec = grid(side, p, layered, 468 + run as u64, thermal);
    if pattern == "advective" {
        with_advection(&mut spec);
    }
    if pattern == "columns" {
        // Turn the surface layer on its side without changing the faces.
        for z in 0..side {
            for y in 0..side {
                for x in 0..z {
                    let i = (z * side + y) * side + x;
                    let j = (x * side + y) * side + z;
                    let (low, high) = spec.cells.split_at_mut(i);
                    std::mem::swap(&mut low[j].water, &mut high[0].water);
                    std::mem::swap(&mut low[j].heat, &mut high[0].heat);
                }
            }
        }
    }
    spec
}
fn run(side: usize, p: usize, pattern: &str, thermal: bool, run: usize, steps: usize) {
    let spec = recipe(side, p, pattern, thermal, run);
    let mut f = Field::new(&spec).unwrap();
    let mut g = f.clone();
    let mut fast = Stepper::new(&spec).unwrap();
    let mut full = Stepper::full(&spec).unwrap();
    let totals = |field: &Field| {
        field
            .inventories()
            .iter()
            .zip(&spec.cells)
            .fold((0u64, 0u64), |(w, h), (s, c)| {
                assert!(s.water <= c.capacity);
                (w + u64::from(s.water), h + s.heat)
            })
    };
    let initial = totals(&f);
    let mut a = Vec::with_capacity(steps);
    let mut b = Vec::with_capacity(steps);
    let mut changed = 0;
    for t in 0..100 + steps {
        let (x, y) = if (run + t).is_multiple_of(2) {
            (time(&mut fast, &mut f), time(&mut full, &mut g))
        } else {
            let y = time(&mut full, &mut g);
            (time(&mut fast, &mut f), y)
        };
        if t >= 100 {
            a.push(x);
            b.push(y)
        }
        if t == 100 + steps - 1 {
            let mut next = f.clone();
            time(&mut fast, &mut next);
            changed = next
                .inventories()
                .iter()
                .zip(f.inventories())
                .filter(|(a, b)| a.water != b.water || a.heat != b.heat)
                .count();
        }
        assert_eq!(f, g, "divergence at {t}");
        assert_eq!(totals(&f), initial, "inventory at {t}");
    }
    f.validate(&spec).unwrap();
    let recipe = serde_json::to_vec(&spec).unwrap().len();
    let state = serde_json::to_vec(&f).unwrap();
    let now = Instant::now();
    let reopened: Field = serde_json::from_slice(&state).unwrap();
    reopened.validate(&spec).unwrap();
    let reload = now.elapsed().as_micros();
    assert_eq!(reopened, f);
    println!(
        "{}",
        json!({"run":run,"side":side,"percent":p,"pattern":pattern,"thermal":thermal,"steps":steps,"changed":changed,"fast_ns":distribution(a),"full_ns":distribution(b),"plan":fast.plan_bytes(),"resident":f.storage_bytes(),"scratch":fast.scratch_bytes(),"recipe":recipe,"state":state.len(),"reload_us":reload})
    );
}
fn checkpoint() {
    let spec = grid(32, 100, false, 468, true);
    let mut living: LivingSpec =
        serde_json::from_value(json!({"enabled":true,"regions":[{"id":"lab"}]})).unwrap();
    let mut w = World::new(&living, &Providers::default()).unwrap();
    let base = store::copy_bytes(&w.save()).unwrap().len();
    living.materials = Some(spec);
    let mut w = World::new(&living, &Providers::default()).unwrap();
    let admitted = w.pass(120);
    let held = w.held();
    let mut costs = Vec::new();
    for _ in 0..admitted {
        let now = Instant::now();
        let step = w.run(|n| n < 1);
        assert_eq!(step.events, 1);
        costs.push(now.elapsed().as_nanos());
    }
    let now = Instant::now();
    let bytes = store::copy_bytes(&w.save()).unwrap();
    let save = now.elapsed().as_micros();
    let now = Instant::now();
    let mut other = World::open(store::copy_from(&bytes).unwrap(), &Providers::default()).unwrap();
    let load = now.elapsed().as_micros();
    assert_eq!(w.digest(), other.digest());
    println!(
        "{}",
        json!({"growth":bytes.len()-base,"save_us":save,"open_us":load,"admitted":admitted,"held":held,"behind":w.behind(),"interval_ns":distribution(costs)})
    );
}
fn check_control(fast: &FieldSpec, reference: &FieldSpec) {
    let mut a = Field::new(fast).unwrap();
    let mut b = Field::new(reference).unwrap();
    let mut split = Stepper::new(fast).unwrap();
    let mut full = Stepper::new(reference).unwrap();
    for t in 0..2200 {
        let read = |_: &str, key: &str| {
            i64::from(match key {
                "valve" => t % 150 < 100,
                "dig" => t % 210 < 120,
                "heat" => t % 90 < 70,
                "return" => t % 150 >= 100,
                _ => false,
            })
        };
        split.step(&mut a, read).unwrap();
        full.step(&mut b, read).unwrap();
        assert_eq!(a.inventories(), b.inventories());
        assert_eq!(a.transitions(), b.transitions());
        assert_eq!(
            (a.tick, a.topology, a.supplied, a.removed),
            (b.tick, b.topology, b.supplied, b.removed)
        );
    }
    a.validate(fast).unwrap();
    b.validate(reference).unwrap();
}

// Keep the visible yard, blocks and settings identical while adding a closed background field.
fn packs(out: &std::path::Path) {
    use blockloom_core::{pack::GamePack, physics::sample, scene::Mode};
    blockloom_core::init();
    std::fs::create_dir(out).unwrap();
    let mut base = sample::build("sluice-yard", "Sluice yard", Mode::ThreeD).unwrap();
    // Return in one accepted interval for a repeatable empty-to-wet input test.
    let field = base.living.materials.as_mut().unwrap();
    for link in &mut field.links {
        if link.valve == "return" {
            link.rate = 10000;
        }
    }
    let mut paired = None;
    for (name, side, p) in [
        ("yard", 0, 0),
        ("sparse", 16, 1),
        ("sparse_control", 16, 1),
        ("dense", 16, 100),
        ("dense_control", 16, 100),
        ("stress", 32, 100),
        ("control", 32, 100),
    ] {
        let mut project = base.clone();
        let spec = project.living.materials.as_mut().unwrap();
        if side != 0 {
            let mut extra = grid(side, p, false, 468, true);
            with_advection(&mut extra);
            let offset = spec.cells.len() as u32;
            extra.cells.truncate(32768 - spec.cells.len());
            extra.links.retain(|l| l.to < extra.cells.len() as u32);
            if name.ends_with("control") {
                // An invariant read selects the general solver without changing any gate.
                assert_eq!(spec.cells[0].wet_at, 0);
                extra.links[0].watch = spec.cells[0].id.clone();
                extra.links[0].when = blockloom_core::matter::Response::Dry;
            }
            for link in &mut extra.links {
                link.from += offset;
                link.to += offset;
            }
            spec.cells.extend(extra.cells);
            spec.links.extend(extra.links);
            if name.ends_with("control") {
                check_control(&paired.take().unwrap(), spec);
            } else {
                paired = Some(spec.clone());
            }
        }
        GamePack::new(project)
            .write(&out.join(format!("{name}.pack")))
            .unwrap();
    }
}
fn group_time(plan: &mut Stepper, fields: &mut [Field]) -> u128 {
    let now = Instant::now();
    for field in fields {
        plan.step(field, |_, _| 0).unwrap();
    }
    now.elapsed().as_nanos()
}

fn stress(run: usize, domains: usize, p: usize, pattern: &str, steps: usize, paired: bool) {
    // Independent fields only. There are no exchanges between these owners.
    let spec = recipe(32, p, pattern, false, run);
    let mut k = Stepper::new(&spec).unwrap();
    let mut fields = vec![Field::new(&spec).unwrap(); domains];
    let mut full = Stepper::full(&spec).unwrap();
    let mut controls = vec![fields[0].clone(); if paired { domains } else { 1 }];
    let mut times = Vec::with_capacity(steps);
    let mut baseline = Vec::with_capacity(steps);
    for i in 0..100 + steps {
        let (a, b) = if paired && (i + run).is_multiple_of(2) {
            let b = group_time(&mut full, &mut controls);
            (group_time(&mut k, &mut fields), b)
        } else {
            let a = group_time(&mut k, &mut fields);
            (a, group_time(&mut full, &mut controls))
        };
        if i >= 100 {
            times.push(a);
            baseline.push(b);
        }
        assert!(
            fields
                .iter()
                .zip(controls.iter().cycle())
                .all(|(f, g)| f == g)
        );
    }
    let reference = &controls[0];
    reference.validate(&spec).unwrap();
    if paired {
        println!(
            "{}",
            json!({"run":run,"independent_cells":domains*32768,"steps":steps,
                   "percent":p,"pattern":pattern,"fast_median_ns":distribution(times)[0],
                   "general_median_ns":distribution(baseline)[0]})
        );
        return;
    }
    let mut next = reference.clone();
    k.step(&mut next, |_, _| 0).unwrap();
    let changed = next
        .inventories()
        .iter()
        .zip(reference.inventories())
        .filter(|(a, b)| a.water != b.water)
        .count();
    println!(
        "{}",
        json!({"run":run,"independent_cells":domains*32768,"elapsed_ns":distribution(times),
                "steps":steps,"percent":p,"pattern":pattern,"changed":domains*changed,
                "resident":domains * reference.storage_bytes(),"plan":k.plan_bytes(),"scratch":k.scratch_bytes()})
    );
}
const WATER_CASES: [(usize, &str); 7] = [
    (0, "scattered"),
    (1, "scattered"),
    (10, "scattered"),
    (50, "scattered"),
    (100, "scattered"),
    (10, "layer"),
    (10, "columns"),
];
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|s| s == "inspect") {
        assert!(args.len() >= 3, "Missing world: supply a world-N file");
        for path in &args[2..] {
            let bytes = std::fs::read(path).unwrap();
            let saved = store::copy_from(&bytes).unwrap();
            let mut world = World::open(saved, &Providers::default()).unwrap();
            let fixed = world.take_participant().map(|owner| owner.fixed_tick);
            world.audit().unwrap();
            let field = world
                .materials()
                .expect("Missing inventory: use a field save");
            let ids = &world.spec().materials.as_ref().unwrap().cells;
            let stores: Vec<_> = ids.iter().zip(field.inventories()).map(|(cell, stock)| {
                json!({"cell":cell.id,"inventory":stock,"moved":world.material_value(&cell.id,"moved").unwrap()})
            }).collect();
            println!(
                "{}",
                json!({"path":path,"field_tick":field.tick,"physics_tick":fixed,
                "topology":field.topology,"supplied":field.supplied,"removed":field.removed,
                "behind":world.behind(),"stores":stores})
            );
        }
        return;
    }
    if args.get(1).is_some_and(|s| s == "edits") {
        let count = args.get(2).map_or(1, |s| s.parse().unwrap());
        let batches = args.get(3).map_or(2, |s| s.parse().unwrap());
        assert!(count > 0 && batches > 0);
        for run in 0..count {
            for n in [0, 1, 4] {
                for e in [1, 10, 100] {
                    edits::run(n, e, run, batches);
                }
            }
        }
        return;
    }
    if args.get(1).is_some_and(|s| s == "packs") {
        packs(std::path::Path::new(&args[2]));
        return;
    }
    let paired = args.get(1).is_some_and(|s| s == "paired");
    if paired || args.get(1).is_some_and(|s| s == "stress") {
        let count = args.get(2).map_or(1, |s| s.parse().unwrap());
        let steps = args.get(3).map_or(50, |s| s.parse().unwrap());
        let start = args.get(4).map_or(0, |s| s.parse().unwrap());
        assert!(steps > 0 && count > start);
        for run in start..count {
            for i in 0..WATER_CASES.len() {
                let (p, pattern) = WATER_CASES[(i + run) % WATER_CASES.len()];
                for domains in if (i + run) % 2 == 0 { [8, 64] } else { [64, 8] } {
                    stress(run, domains, p, pattern, steps, paired);
                }
            }
        }
        return;
    }
    if args.get(1).is_some_and(|s| s == "checkpoint") {
        checkpoint();
        return;
    }
    let count = args.get(1).map_or(10, |s| s.parse().unwrap());
    let steps = args.get(2).map_or(2000, |s| s.parse().unwrap());
    assert!(steps > 0 && count > 0);
    for n in 0..count {
        for p in [1, 100] {
            stock::run(p, n, steps);
        }
        for side in [16, 32] {
            for (p, pattern) in WATER_CASES {
                run(side, p, pattern, false, n, steps);
            }
            for p in [1, 100] {
                run(side, p, "scattered", true, n, steps);
                run(side, p, "advective", true, n, steps);
            }
        }
    }
    checkpoint()
}

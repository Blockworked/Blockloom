//! One Linux test process, no renderer. Diagnostic reads are outside the timed calls.

use super::*;
use crate::plugin_meshes::{PluginMeshes, sync, sync_material};
use crate::plugins::MeshOp;
use std::collections::BTreeMap;
use std::time::Instant;

const WARMUP: usize = 8;
const MOVES: usize = 128;
const STEPS: u64 = 4;

fn process_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts is writable for the call. Include the engine's worker threads.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts) },
        0
    );
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

#[derive(Clone, Copy, Default)]
struct Cost {
    elapsed: u64,
    cpu: u64,
}

fn measure<T>(call: impl FnOnce() -> T) -> (T, Cost) {
    let cpu = process_ns();
    let start = Instant::now();
    let output = call();
    (
        output,
        Cost {
            elapsed: start.elapsed().as_nanos() as u64,
            cpu: process_ns() - cpu,
        },
    )
}

impl Cost {
    fn plus(self, other: Cost) -> Self {
        Self {
            elapsed: self.elapsed + other.elapsed,
            cpu: self.cpu + other.cpu,
        }
    }
}

#[derive(Default)]
struct Samples(BTreeMap<String, Vec<u64>>);

impl Samples {
    fn add(&mut self, name: &str, value: u64) {
        self.0.entry(name.to_owned()).or_default().push(value);
    }

    fn cost(&mut self, name: &str, time: Cost) {
        self.add(&format!("{name}_elapsed_ns"), time.elapsed);
        self.add(&format!("{name}_process_ns"), time.cpu);
    }

    fn summary(self) -> Value {
        let mut result = json!({});
        for (name, mut values) in self.0 {
            values.sort_unstable();
            let n = values.len();
            let p = |q: usize| values[(n * q).div_ceil(100) - 1];
            result[name] = json!({"n":n,"mean":values.iter().sum::<u64>() as f64/n as f64,
                "p50":p(50),"p95":p(95),"p99":p(99),"max":p(100)});
        }
        result
    }
}

// Sample both drains, including work created and consumed inside a single update.
#[derive(Resource, Default)]
struct Queue {
    ops: usize,
    buffers: usize,
}

fn queued(engine: NonSend<Engine>, mut peak: ResMut<Queue>) {
    let ops = &engine.plugins.meshes;
    peak.ops = peak.ops.max(ops.len());
    let mut bytes = 0;
    for op in ops {
        if let MeshOp::Put { mesh, .. } = op {
            bytes += (mesh.positions.len()
                + mesh.normals.len()
                + mesh.colors.len()
                + mesh.indices.len()
                + mesh.uvs.len())
                * 4;
        }
    }
    peak.buffers = peak.buffers.max(bytes);
}

fn move_one(reverse: bool) -> Value {
    if reverse {
        json!({"from":[0,1,4],"to":[-1,1,4],"before":3,"after":2})
    } else {
        change()
    }
}

fn tiles(app: &App) -> [Value; 2] {
    [-1, 0].map(|x| query(app, "tile_status", json!({"x":x,"y":1,"z":4})))
}

fn generation(app: &App) -> Vec<u64> {
    let mut shapes: Vec<_> = app
        .world()
        .resource::<PluginMeshes>()
        .members
        .values()
        .map(|member| member.shape_revision)
        .collect();
    shapes.sort_unstable();
    shapes
}

fn tick() -> u64 {
    crate::mesh_installation::counts()["tick"].as_u64().unwrap()
}

fn run(streamed: bool, material: bool) {
    let (mut app, actor) = bank(streamed, -3.5);
    app.init_resource::<Queue>()
        .add_systems(
            FixedUpdate,
            queued
                .before(sync_material)
                .in_set(crate::simulation::SimStep::Joints),
        )
        .add_systems(Update, queued.before(sync));
    let actor_y = |app: &App| app.world().get::<Transform>(actor).unwrap().translation.y;
    let floor = actor_y(&app);
    let mut stats = Samples::default();
    let mut prior = None;
    let mut retries = 0;
    for i in 0..WARMUP + MOVES {
        if i == WARMUP {
            stats = Samples::default();
            retries = 0;
        }
        *app.world_mut().resource_mut::<Queue>() = Queue::default();
        let reverse = i % 2 != 0;
        let request = move_one(reverse);
        let stroke = json!({"ops":[{"op":"remove","cell":request["from"]},
            {"op":"place","cell":request["to"],"material":request["after"]}]});
        let initial = tiles(&app);
        assert!(initial.iter().all(|t| t["ready"] == true));
        let shapes = generation(&app);
        let start = tick();
        let (accepted, admission) = measure(|| {
            if !material {
                return act(&mut app, "edit_batch", stroke);
            }
            let probe = query(&app, "material_probe", request);
            assert_eq!(probe["status"], "ready", "{probe}");
            act(&mut app, "material_transition", probe["cut"].clone())
        });
        assert_eq!(accepted["status"], "accepted", "{accepted}");
        assert_eq!(tick(), start);
        assert_eq!(blocks(&app), if reverse { [2, 0] } else { [0, 3] });
        stats.cost("admission", admission);
        let publication = &accepted["publication"];
        if material {
            assert_eq!(publication["cut"]["fixed_tick"], start);
            assert_eq!(publication["submitted"].as_array().unwrap().len(), 2);
            stats.add(
                "publication_json_bytes",
                serde_json::to_vec(publication).unwrap().len() as u64,
            );
            let queued = app.world().non_send::<Engine>().plugins.meshes.len();
            let (duplicate, cost) =
                measure(|| act(&mut app, "material_transition", publication["cut"].clone()));
            assert_eq!(duplicate["status"], "duplicate");
            assert_eq!(duplicate["publication"], *publication);
            assert_eq!(duplicate["effects"], json!([]));
            stats.cost("duplicate", cost);
            let blocked = query(&app, "material_probe", move_one(!reverse));
            assert_eq!(blocked["status"], "not_ready", "{blocked}");
            if let Some(last) = prior.replace(publication.clone()) {
                assert_eq!(query(&app, "material_installed", last)["status"], "stale");
                retries += 1;
            }
            assert_eq!(
                app.world().non_send::<Engine>().plugins.meshes.len(),
                queued
            );
        } else {
            assert_eq!(accepted["changed"], 2);
        }

        let mut work = admission;
        let mut seen = None;
        let mut meshed = None;
        let mut peak = [0; 4];
        for age in 0..=STEPS {
            if age > 0 {
                let (_, update) = measure(|| app.update());
                work = work.plus(update);
                stats.cost("update", update);
                if age == 1 {
                    stats.cost("admission_and_first_update", work);
                }
            }
            assert_eq!(tick() - start, age);
            let host = crate::mesh_installation::counts();
            let world = query(&app, "count", json!({}));
            let sites = tiles(&app);
            let ready = sites[0]["ready"] == true;
            assert_eq!(sites[1]["ready"], ready, "{sites:?}");
            let queued = sites
                .iter()
                .filter(|s| s["collision"]["queued"] == true)
                .count() as u64;
            for (max, n) in peak.iter_mut().zip([
                world["pending"].as_u64().unwrap(),
                host["pending"].as_u64().unwrap(),
                queued,
                world["allocated_bytes"].as_u64().unwrap(),
            ]) {
                *max = (*max).max(n);
            }
            let new_mesh = generation(&app) != shapes;
            let wet = new_mesh != reverse;
            check_cap(&mut app, if wet { 0 } else { -1 }, wet);
            if new_mesh {
                meshed.get_or_insert(age);
            } else {
                assert!(meshed.is_none());
            }
            let elevated_right = ready != reverse;
            assert_eq!(
                heights(&mut app),
                if elevated_right { [1., 2.] } else { [2., 1.] }
            );
            if material {
                let report = query(&app, "material_installed", publication.clone());
                assert_eq!(
                    report["status"],
                    if ready { "installed" } else { "not_ready" },
                    "{report}"
                );
                if ready {
                    assert_eq!(report["fixed_tick"], start + age);
                }
            }
            if ready {
                assert!(age > 0 && new_mesh);
                for j in 0..2 {
                    let collision = &sites[j]["collision"];
                    assert_eq!(collision["submitted"], collision["installed"]);
                    assert_ne!(collision["installed"], initial[j]["collision"]["installed"]);
                }
                if seen.is_none() {
                    seen = Some(age);
                    stats.cost("work_to_install", work);
                }
            } else {
                assert!(seen.is_none() && age < STEPS, "{sites:?}");
            }
            assert!((actor_y(&app) - floor).abs() < 0.002);
            if age == STEPS {
                assert_eq!(host["pending"], 0);
                assert_eq!(world["pending"], 0);
                assert_eq!(queued, 0);
                assert!(app.world().non_send::<Engine>().plugins.meshes.is_empty());
            }
        }
        let age = seen.unwrap();
        if material {
            assert_eq!(age, 1);
        }
        stats.add("fixed_ticks_to_install", age);
        stats.add("deferred_fixed_ticks", age - 1);
        stats.add("updates_to_cpu_mesh", meshed.unwrap());
        stats.cost("equal_window", work);
        for (name, n) in [
            "pending_pages_peak",
            "pending_colliders_peak",
            "queued_tiles_peak",
            "grid_bytes_peak",
        ]
        .into_iter()
        .zip(peak)
        {
            stats.add(name, n);
        }
        let queue = app.world().resource::<Queue>();
        assert!(queue.buffers > 0);
        stats.add("queued_mesh_ops_peak", queue.ops as u64);
        stats.add("queued_vertex_index_bytes_peak", queue.buffers as u64);
        check_walker(&app);
    }
    eprintln!(
        "U468_VOXEL {}",
        json!({"arm":if material {"material_transition"} else {"edit_batch"},
        "streamed":streamed,"window_fixed_ticks":STEPS,"moves":MOVES,"stale_publications_rejected":retries,
        "duplicates":if material {MOVES} else {0},"pending_reverse_probes":if material {MOVES} else {0},
        "metrics":stats.summary()})
    );
}

fn obstructed() {
    let (mut app, _) = bank(true, 0.5);
    let mut stats = Samples::default();
    for _ in 0..MOVES {
        let old = probe(&app);
        app.update();
        let before = query(&app, "world.save", json!({}));
        for (cut, status) in [(old, "stale"), (probe(&app), "occupied")] {
            let (denied, cost) = measure(|| act(&mut app, "material_transition", cut));
            assert_eq!(denied["status"], status, "{denied}");
            assert!(denied.get("effects").is_none());
            assert!(app.world().non_send::<Engine>().plugins.meshes.is_empty());
            stats.cost(status, cost);
        }
        assert_eq!(query(&app, "world.save", json!({})), before);
        assert_eq!(heights(&mut app), [2., 1.]);
    }
    eprintln!(
        "U468_VOXEL {}",
        json!({"arm":"refused","streamed":true,"metrics":stats.summary()})
    );
}

#[test]
#[ignore = "Linux process CPU and elapsed time: run this test alone with --nocapture"]
fn native_voxel_publication_age() {
    for streamed in [false, true] {
        run(streamed, false);
        run(streamed, true);
    }
    obstructed();
}

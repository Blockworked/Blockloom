//! Time the native checkpoint, bridge and store separately. Use a disposable directory.
use super::*;
use blockloom_plugin_host::storage::{BlobStore, DiskStore, MemoryStore, hash_of};
use blockloom_voxel::{Settings, World};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

const ID: &str = "com.blockworked.voxel";
const FULL: i32 = -1;
const CHECKER: i32 = -2;
const MIXED: i32 = -3;

fn history(pages: i32, count: i32) -> (Settings, World) {
    let settings = Settings {
        min_cell: [-512., -32., -256.],
        size: [1024., 64., 512.],
        preset: "empty".into(),
        streamed: true,
        stream_radius: 1,
        vertical_radius: 0,
        stream_center: [-1., 4., 0.],
        lighting: false,
        ticks: false,
        persistent: true,
        ..Settings::default()
    };
    let mut world = World::new(&settings).unwrap();
    world.generate("empty", settings.seed).unwrap();
    for n in 0..pages {
        // Scatter visits in x, y and z. The last page also exercises the final offset.
        let [x, z] = [(n % 32 - 16) * 32, (n / 32 - 8) * 32];
        let writes = match count {
            FULL | CHECKER => 32768,
            MIXED if n == 0 => 32768,
            MIXED => 8,
            _ => count,
        };
        for i in 0..writes {
            let k = (i * 1867 + 32767) % 32768;
            let at = [x + k % 32, k / 32 % 32, z + k / 1024];
            let block = if count == FULL { 1 } else { 1 + (i & 1) as u16 };
            assert!(world.grid.set(at, block));
        }
    }
    assert_eq!(world.grid.snapshot().pages.len(), pages as usize);
    (settings, world)
}

fn native(store: Arc<dyn BlobStore>, writes: Arc<AtomicUsize>) -> NativeModule {
    let service = HostServices::new("0.0.1")
        .with_save_store(store)
        .for_plugin(ID);
    unsafe {
        NativeModule::from_entry(
            blockloom_voxel::blockloom_plugin_entry_v1,
            BTreeSet::from([Capability::ProjectStorage]),
            Box::new(move |name, input| {
                if name == "save.write" {
                    writes.fetch_add(1, Ordering::Relaxed);
                }
                service(name, input)
            }),
        )
    }
    .unwrap()
}

fn sample(mut run: impl FnMut(usize), rounds: usize) -> (u128, u128, u128) {
    let mut samples = Vec::with_capacity(rounds);
    for i in 0..rounds + 2 {
        let start = Instant::now();
        run(i);
        let nanos = start.elapsed().as_nanos();
        if i >= 2 {
            samples.push(nanos)
        }
    }
    samples.sort_unstable();
    (
        samples[rounds / 2],
        samples[(rounds * 95).div_ceil(100) - 1],
        samples[rounds - 1],
    )
}

fn exercise(pages: i32, count: i32, rounds: usize, disk: &std::path::Path) {
    let (settings, world) = history(pages, count);
    let snapshot = world.checkpoint();
    let bytes = serde_json::to_vec(&snapshot).unwrap();
    let cook = sample(
        |_| {
            std::hint::black_box(world.grid.snapshot());
        },
        rounds,
    );
    let encode = sample(
        |_| {
            std::hint::black_box(world.checkpoint().to_string());
        },
        rounds,
    );
    println!(
        "save-bench pages={pages} edits={count} bytes={} hash={} grid_ns={cook:?} json_ns={encode:?}",
        bytes.len(),
        hash_of(&bytes)
    );
    let seam = |i: usize| json!({"x":-1,"y":1,"z":0,"material":1+(i%2)});
    let dir = tempfile::tempdir_in(disk).unwrap();
    for kind in ["off", "memory", "disk"] {
        let store: Arc<dyn BlobStore> = if kind == "disk" {
            Arc::new(DiskStore::new(dir.path(), false))
        } else {
            Arc::new(MemoryStore::new())
        };
        let writes = Arc::new(AtomicUsize::new(0));
        let m = native(store.clone(), writes.clone());
        let mut payload = serde_json::to_value(&settings).unwrap();
        payload["persistent"] = json!(kind != "off");
        start(&m, payload);
        m.call_json("world.restore", &json!({"state":snapshot}))
            .unwrap();
        let at = json!({"x":-1,"y":4,"z":0});
        for _ in 0..64 {
            if m.call_json("stream", &at).unwrap()["pending"] == 0 {
                break;
            }
        }
        assert_eq!(m.call_json("stream", &at).unwrap()["pending"], 0);
        let write_count = || writes.load(Ordering::Relaxed);
        if kind != "off" {
            let n = write_count();
            let save = sample(
                |_| {
                    assert_eq!(m.call_json("save", &json!({})).unwrap()["saved"], true);
                },
                rounds,
            );
            assert_eq!(write_count() - n, rounds + 2);
            let data = store
                .read(&format!("{ID}/voxel/world.json"))
                .unwrap()
                .unwrap();
            assert!(
                data == bytes,
                "saved bytes differ for {kind}, {pages} pages ({}, {})",
                data.len(),
                bytes.len()
            );
            println!("save-bench pages={pages} edits={count} store={kind} save_ns={save:?}");
        }
        let n = write_count();
        let set = sample(
            |i| {
                let reply = m.call_json("set", &seam(i)).unwrap();
                assert!(
                    !reply["effects"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|e| e["effect"] == "error")
                );
            },
            rounds,
        );
        let persistent = usize::from(kind != "off");
        assert_eq!(write_count() - n, persistent * (rounds + 2));
        let n = write_count();
        m.call_json("set", &seam(rounds + 1)).unwrap();
        assert_eq!(write_count() - n, persistent);
        println!(
            "save-bench pages={pages} edits={count} store={kind} edit_ns={set:?} noop_writes={}",
            write_count() - n
        );
        if kind == "disk" {
            let n = write_count();
            let load = sample(
                |_| {
                    m.call_json("load", &json!({})).unwrap();
                },
                rounds,
            );
            assert_eq!(write_count(), n);
            assert_eq!(
                m.call_json("get", &seam(0)).unwrap()["material"],
                seam(rounds + 1)["material"]
            );
            println!("save-bench pages={pages} edits={count} store={kind} load_ns={load:?}");
        }
    }
}

#[test]
#[ignore = "release measurement, p50, p95 and max nanoseconds"]
fn streamed_checkpoint_cost() {
    let rounds = std::env::var("VOXEL_SAVE_ROUNDS")
        .map(|s| s.parse().unwrap())
        .unwrap_or(60);
    assert!(rounds > 0);
    let disk = std::env::var_os("VOXEL_SAVE_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let only = std::env::var("VOXEL_SAVE_CASE").ok();
    let mut measured = false;
    for pages in [1, 128, 512] {
        for count in [1, 8, 32, FULL, CHECKER, MIXED] {
            if (matches!(count, FULL | CHECKER) && pages != 1) || (count == MIXED && pages != 128) {
                continue;
            }
            if only
                .as_ref()
                .is_some_and(|s| s != &format!("{pages}/{count}"))
            {
                continue;
            }
            exercise(pages, count, rounds, &disk);
            measured = true;
        }
    }
    assert!(
        measured,
        "Unknown VOXEL_SAVE_CASE: choose pages/edits, such as 512/1"
    );
}

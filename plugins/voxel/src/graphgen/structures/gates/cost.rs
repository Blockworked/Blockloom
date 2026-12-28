//! Compare identical full pages with and without a hand-built prefab.
use super::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::Instant;

// Count requested heap bytes on the benchmark thread only.
struct Meter;
thread_local! {
    static BYTES: Cell<usize> = const { Cell::new(0) };
}

#[global_allocator]
static METER: Meter = Meter;

unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        BYTES.with(|n| n.set(n.get().wrapping_add(layout.size())));
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        BYTES.with(|n| n.set(n.get().wrapping_add(layout.size())));
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        BYTES.with(|n| n.set(n.get().wrapping_add(size)));
        unsafe { System.realloc(ptr, layout, size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

const FILE: &str = "assets/stamps/sample.blockstamp";
const SPARSE: &str = r#"{"version":1,"size":[256,1,1],"pivot":[128,0,0],
    "palette":{"states":{"1":{"block":"stone","properties":{},"model":"cube"}},"solids":{}},
    "place":[{"at":[0,0,0],"slot":1},{"at":[255,0,0],"slot":1}],"clear":[[128,0,0]]}"#;

fn doc(stamp: bool, sparse: bool, count: usize) -> String {
    let mut doc: Value = serde_json::from_str(DOC).unwrap();
    let boxes = |x: i32, x1, y: i32, y1, material: u16| {
        json!({
            "type":"box","from":[x,y,0],"to":[x1,y1,0],
            "material":if material == 0 {"air".into()} else {material.to_string()}
        })
    };
    let pieces = if stamp {
        vec![json!({"type":"prefab","file":FILE,"turns":u8::from(!sparse)})]
    } else if sparse {
        [-128, 0, 127]
            .map(|x| boxes(x, x, 0, 0, if x == 0 { 0 } else { 1 }))
            .to_vec()
    } else {
        vec![
            boxes(-2, -2, 0, 0, 1),
            boxes(2, 2, 0, 0, 1),
            boxes(-2, -2, 1, 2, 5),
            boxes(2, 2, 1, 2, 5),
            boxes(-1, 1, 0, 2, 0),
            boxes(-2, -2, 3, 3, 41),
            boxes(-1, 1, 3, 3, 5),
            boxes(2, 2, 3, 3, 43),
            boxes(-1, -1, 4, 4, 47),
            boxes(0, 0, 4, 4, 7),
            boxes(1, 1, 4, 4, 45),
        ]
    };
    let points: Vec<_> = (0..count.min(16)).map(|i| [8 + i, 16]).collect();
    let rule = json!({"points":points,"y":[0,0],"pieces":pieces});
    doc["structures"] = json!(vec![rule; count.div_ceil(16)]);
    doc.to_string()
}

fn measure<T>(f: impl FnOnce() -> T) -> (T, u128, usize) {
    BYTES.set(0);
    let start = Instant::now();
    let value = std::hint::black_box(f());
    (value, start.elapsed().as_nanos(), BYTES.get())
}

#[test]
#[ignore = "release page and allocation measurement"]
fn stamp_page_cost() {
    let world = world();
    let block = |name: &str| {
        name.parse()
            .or_else(|_| super::super::super::tests::blocks(name))
    };
    let too_wide = SPARSE.replace("256,1,1", "257,1,1");
    assert!(
        crate::edit::prefab_stamp(&world, FILE, |_| Ok(too_wide))
            .unwrap_err()
            .contains("256")
    );
    println!(
        "span,candidates,seed,stamp,source_bytes,bake_ns,bake_bytes,page_ns,page_bytes,samples"
    );
    for (sparse, count) in [(false, 1), (false, 128), (true, 1), (true, 128)] {
        let docs = [false, true].map(|s| doc(s, sparse, count));
        let raw = if sparse { SPARSE } else { GATE };
        for seed in 0..32u32 {
            let mut pair = Vec::new();
            for i in [seed as usize % 2, 1 - seed as usize % 2] {
                let (graph, ns, bytes) = measure(|| {
                    let mut prefabs = Prefabs::new();
                    if i == 1 {
                        let result =
                            crate::edit::prefab_stamp(&world, FILE, |_| Ok(raw.into())).unwrap();
                        prefabs.insert(FILE.into(), Arc::new(result));
                    }
                    parse_with(&docs[i], seed.into(), &block, &prefabs).unwrap()
                });
                assert_eq!(graph.plans_in([0; 3], [31; 3]).len(), count);
                let page = graph.page(seed, [0; 3]).unwrap();
                let mut runs: Vec<_> = (0..7)
                    .map(|_| {
                        let (next, time, size) = measure(|| graph.page(seed, [0; 3]).unwrap());
                        assert_eq!(next, page);
                        (time, size)
                    })
                    .collect();
                runs.sort_unstable();
                let (time, size) = runs[runs.len() / 2];
                if seed >= 2 {
                    println!(
                        "{},{count},{seed},{i},{},{ns},{bytes},{time},{size},{}",
                        if sparse { 256 } else { 5 },
                        docs[i].len() + i * raw.len(),
                        page.samples
                    );
                }
                pair.push((graph, page));
            }
            let [(a, first), (b, second)] = &pair[..] else {
                unreachable!()
            };
            assert_eq!(first, second);
            if sparse {
                for x in [-4, 4] {
                    assert_eq!(
                        a.page(seed, [x, 0, 0]).unwrap(),
                        b.page(seed, [x, 0, 0]).unwrap()
                    );
                }
            }
        }
    }
}

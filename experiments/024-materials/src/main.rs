//! Budgets from study 024, measured headless after warm-up. `--check`
//! exits non-zero when one is missed. Run in release: debug numbers mean
//! nothing.

use blockloom_materials_probe::contacts::{ContactRules, Contacts};
use blockloom_materials_probe::geometry::Obb;
use blockloom_materials_probe::grid::Grid;
use blockloom_materials_probe::scene::{CLOTH, DT, RESERVOIR, Scene, Variant, WORLD};
use blockloom_materials_probe::sparse::{Flow, Material, Node};
use glam::Vec2;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

/// Counts every allocation, so a steady tick can be held to zero.
struct Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const WARM: usize = 600;
const MEASURE: usize = 3_000;

struct Timing {
    contacts_ms: f64,
    step_ms: f64,
    allocs: usize,
    bytes: usize,
    scratch: usize,
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Contact upkeep and transport, timed apart, every tick rebuilding the
/// whole edge set as if every body moved.
fn time_sparse(shapes: &[Obb], materials: &[Material]) -> (Timing, usize) {
    let ids: Vec<u32> = (0..shapes.len() as u32).collect();
    let wicks = vec![true; shapes.len()];
    let mut flow = Flow::new(materials.iter().copied());
    let mut contacts = Contacts::default();
    let rules = ContactRules::default();
    let (mut c, mut s) = (Vec::with_capacity(MEASURE), Vec::with_capacity(MEASURE));
    for _ in 0..WARM {
        contacts.update(shapes, &ids, &wicks, rules);
        flow.step(contacts.edges(), DT);
    }
    let before = ALLOCS.load(Ordering::Relaxed);
    for _ in 0..MEASURE {
        let t = Instant::now();
        contacts.update(shapes, &ids, &wicks, rules);
        let mid = Instant::now();
        flow.step(contacts.edges(), DT);
        let end = Instant::now();
        c.push((mid - t).as_secs_f64() * 1e3);
        s.push((end - mid).as_secs_f64() * 1e3);
    }
    let allocs = ALLOCS.load(Ordering::Relaxed) - before;
    let edges = contacts.edges().len();
    // Kept between ticks: nodes, plus each edge and its stable key. The
    // previous tick's keys, flows and broad phase buffers are scratch.
    let state = flow.nodes.len() * size_of::<Node>() + edges * (8 + 16);
    let scratch = flow.state_bytes() - flow.nodes.capacity() * size_of::<Node>()
        + contacts.scratch_bytes()
        + edges * 16;
    (
        Timing {
            contacts_ms: median(c),
            step_ms: median(s),
            allocs,
            bytes: state,
            scratch,
        },
        edges,
    )
}

fn time_grid(shapes: &[Obb], materials: &[Material], origin: Vec2, size: Vec2) -> (Timing, usize) {
    let mut grid = Grid::rasterise(shapes, materials, origin, size, 0.25);
    for _ in 0..WARM {
        grid.step(DT);
    }
    let mut s = Vec::with_capacity(MEASURE);
    let before = ALLOCS.load(Ordering::Relaxed);
    for _ in 0..MEASURE {
        let t = Instant::now();
        grid.step(DT);
        s.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let allocs = ALLOCS.load(Ordering::Relaxed) - before;
    (
        Timing {
            contacts_ms: 0.0,
            step_ms: median(s),
            allocs,
            bytes: grid.state_bytes(),
            scratch: 0,
        },
        grid.cells(),
    )
}

/// 512 one-unit tiles, 0.15 apart: each touches its four side neighbours
/// (inside the 0.2 margin) and none of its diagonals, about 1,000 edges.
fn stress() -> (Vec<Obb>, Vec<Material>) {
    let mut shapes = Vec::new();
    let mut materials = Vec::new();
    for y in 0..32 {
        for x in 0..16 {
            let min = Vec2::new(x as f32 * 1.15, y as f32 * 1.15);
            shapes.push(Obb::from_corners(min, min + Vec2::ONE));
            materials.push(if x == 0 && y == 0 { RESERVOIR } else { CLOTH });
        }
    }
    (shapes, materials)
}

fn main() {
    let check = std::env::args().any(|a| a == "--check");
    let scene = Scene::puzzle(Variant::default());
    let (canon, canon_edges) = time_sparse(&scene.shapes(), &scene.materials());
    let (canon_grid, canon_cells) =
        time_grid(&scene.shapes(), &scene.materials(), Vec2::ZERO, WORLD);
    let (sh, mat) = stress();
    let (big, big_edges) = time_sparse(&sh, &mat);
    let (big_grid, big_cells) = time_grid(&sh, &mat, Vec2::ZERO, Vec2::new(18.4, 36.8));

    println!(
        "canonical sparse: {} nodes, {canon_edges} edges, contacts {:.4} ms + step {:.4} ms = {:.4} ms/tick, {} allocs, state {} B, scratch {} B",
        scene.bodies.len(),
        canon.contacts_ms,
        canon.step_ms,
        canon.contacts_ms + canon.step_ms,
        canon.allocs,
        canon.bytes,
        canon.scratch
    );
    println!(
        "canonical grid:   {canon_cells} cells, step {:.4} ms/tick, {} allocs, {} B",
        canon_grid.step_ms, canon_grid.allocs, canon_grid.bytes
    );
    println!(
        "stress sparse:    {} nodes, {big_edges} edges, contacts {:.4} ms + step {:.4} ms = {:.4} ms/tick, {} allocs, state {} B, scratch {} B",
        sh.len(),
        big.contacts_ms,
        big.step_ms,
        big.contacts_ms + big.step_ms,
        big.allocs,
        big.bytes,
        big.scratch
    );
    println!(
        "stress grid:      {big_cells} cells, step {:.4} ms/tick, {} allocs, {} B",
        big_grid.step_ms, big_grid.allocs, big_grid.bytes
    );

    let canon_total = canon.contacts_ms + canon.step_ms;
    let big_total = big.contacts_ms + big.step_ms;
    let misses: Vec<String> = [
        (canon_total > 0.1).then(|| format!("canonical {canon_total:.4} ms over 0.1")),
        (big_total > 0.5).then(|| format!("stress {big_total:.4} ms over 0.5")),
        (big.bytes > 64 * 1024).then(|| format!("stress state {} B over 64 KiB", big.bytes)),
        (canon.allocs + big.allocs > 0)
            .then(|| format!("{} steady-state allocations", canon.allocs + big.allocs)),
        (canon_total > 2.0 * canon_grid.step_ms)
            .then(|| "canonical sparse costs over twice the grid".to_string()),
    ]
    .into_iter()
    .flatten()
    .collect();
    for m in &misses {
        println!("over budget: {m}");
    }
    if misses.is_empty() {
        println!("all budgets met");
    }
    if check && !misses.is_empty() {
        std::process::exit(1);
    }
}

//! Called only from a temporary benchmark crate created by mesh_cost.py.
use crate::{
    grid::{Grid, Shape},
    mesher,
    palette::Palette,
    shape::Facing,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufRead, Write};
use std::time::Instant;

struct Meter;
thread_local! {
    static TOTAL: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

fn count(bytes: usize) {
    TOTAL.with(|t| {
        let (n, b) = t.get();
        t.set((n + 1, b + bytes))
    });
}

unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(size);
        unsafe { System.realloc(ptr, layout, size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static METER: Meter = Meter;

#[cfg(feature = "definitions")]
fn bind(grid: &mut Grid) {
    use blockloom_plugin_sdk::json;
    let mut catalog = crate::solid::Catalog::default();
    let slab = catalog
        .parse(&json!({"kind":"solid_v1","id":"bench:slab","revision":1,
        "boxes":[[[0,0,0],[1,0.5,1]]]}))
        .unwrap();
    let ramp = catalog
        .parse(&json!({"kind":"solid_v1","id":"bench:ramp","revision":1,
        "wedge":true,"facing":"south"}))
        .unwrap();
    grid.set_models(
        BTreeMap::from([
            (4, Shape::Defined(slab.facing)),
            (5, Shape::Defined(ramp.facing)),
        ]),
        BTreeMap::from([(4, slab), (5, ramp)]),
    );
}

#[cfg(not(feature = "definitions"))]
fn bind(_: &mut Grid) {
    unreachable!()
}

fn scene(case: &str, defined: bool) -> Grid {
    let mut grid = Grid::with_bounds([-32, 0, 0], [64, 32, 32]);
    let seam = case == "seam";
    if case.starts_with("mix") || seam {
        if defined {
            bind(&mut grid)
        } else {
            grid.set_block_shapes(
                BTreeMap::from([(4, Shape::Slab), (5, Shape::Ramp(Facing::South))]).into(),
            );
        }
    }
    for x in -32i32..if seam { 32 } else { 0 } {
        for z in 0..32 {
            let height = match case {
                "land" => 12 + (3 * x + z * 5).rem_euclid(7),
                _ => 32,
            };
            for y in 0..height {
                let index = ((z * 32 + y) * 32 + x + 32) as u32;
                let rank = index.wrapping_mul(28533).wrapping_add(221) % 32768;
                let shaped = match case {
                    "mix2" => rank < 655,
                    "mix25" => rank < 8192,
                    "seam" => x == -1 || x == 0,
                    _ => false,
                };
                let id = if shaped {
                    4 + ((x + y + z) & 1) as u16
                } else if case == "stripes" {
                    1 + ((y / 2) & 1) as u16
                } else {
                    1
                };
                grid.set([x, y, z], id);
            }
        }
    }
    grid
}

fn measure(
    grid: &mut Grid,
    palette: &Palette,
    seam: bool,
    mut verify: Option<&mut DefaultHasher>,
) -> (u128, usize, usize, usize, usize) {
    let mut elapsed = 0;
    let mut allocations = 0;
    let mut heap = 0;
    let mut triangles = 0;
    let mut output = 0;
    // Count a remove and a restore together so both seam states contribute every time.
    for i in 0..if seam { 2 } else { 1 } {
        TOTAL.set((0, 0));
        let start = Instant::now();
        if seam {
            grid.set([-1, 16, 16], if i == 0 { 0 } else { 5 });
        }
        let first = mesher::mesh_region(grid, palette, [-32, 0, 0], [32; 3], 1.);
        let other = seam.then(|| mesher::mesh_region(grid, palette, [0, 0, 0], [32; 3], 1.));
        std::hint::black_box((&first, &other));
        elapsed += start.elapsed().as_nanos();
        let (n, allocated) = TOTAL.get();
        allocations += n;
        heap += allocated;
        for (key, g) in first.iter().chain(other.iter().flat_map(|v| v.iter())) {
            triangles += g.indices.len() / 3;
            output += 4
                * (g.indices.len()
                    + g.positions.len()
                    + g.normals.len()
                    + g.colors.len()
                    + g.uvs.len());
            if let Some(h) = verify.as_deref_mut() {
                key.hash(h);
                g.indices.hash(h);
                for values in [&g.positions, &g.normals, &g.colors, &g.uvs] {
                    values.len().hash(h);
                    for &value in values {
                        if value == 0.0 { 0 } else { value.to_bits() }.hash(h);
                    }
                }
            }
        }
    }
    (elapsed, allocations, heap, triangles, output)
}

pub fn run() {
    let palette = Palette::new(&[], &[]).unwrap();
    let mut current = None;
    println!("ready");
    for input in io::stdin().lock().lines() {
        let line = input.unwrap();
        let mut parts = line.split_whitespace();
        let case = parts.next().unwrap();
        let defined = parts.next().unwrap() == "defined";
        let steps: usize = parts.next().unwrap().parse().unwrap();
        let key = (case.to_string(), defined);
        let seam = case == "seam";
        if current.as_ref().is_none_or(|(k, _, _)| k != &key) {
            let mut grid = scene(case, defined);
            let mut h = DefaultHasher::new();
            measure(&mut grid, &palette, seam, Some(&mut h));
            current = Some((key, grid, h.finish()));
        }
        let (_, grid, fingerprint) = current.as_mut().unwrap();
        let mut rows: Vec<_> = (0..steps)
            .map(|_| measure(grid, &palette, seam, None))
            .collect();
        rows.sort_unstable();
        let (time, n, heap, tri, bytes) = rows[rows.len() / 2];
        println!("{time},{n},{heap},{tri},{bytes},{fingerprint}");
        io::stdout().flush().unwrap();
    }
}

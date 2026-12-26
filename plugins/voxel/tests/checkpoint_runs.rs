//! Check the saved bytes against independent, dense, x-fastest pages.
use blockloom_voxel::grid::{Grid, KEEP, MAX_BLOCK, Page, SECTION_CELLS, Shape};

fn expected(chunk: [i32; 3], cells: &[u16]) -> Page {
    assert_eq!(cells.len(), SECTION_CELLS);
    let runs = cells
        .chunk_by(|a, b| a == b)
        .map(|span| (span.len() as u16, span[0]))
        .collect();
    Page { chunk, runs }
}

fn assert_round_trip(grid: &Grid, pages: &[Page]) {
    let first = grid.snapshot();
    assert_eq!(first.pages, pages);
    let bytes = serde_json::to_vec(&first).unwrap();
    let grid = Grid::restore(serde_json::from_slice(&bytes).unwrap(), MAX_BLOCK).unwrap();
    assert_eq!(serde_json::to_vec(&grid.snapshot()).unwrap(), bytes);
}

#[test]
fn signed_sparse_and_busy_pages_follow_wire_order() {
    let mut grid = Grid::with_bounds([-64, -32, -64], [128, 96, 128]);
    grid.stream("empty", 3);
    assert_round_trip(&grid, &[]);
    let mut pages = Vec::new();
    for (chunk, n) in [
        ([-2, 0, -1], 1),
        ([-1, -1, 0], 32),
        ([-1, 0, -1], 2048),
        ([-1, 0, 0], 2049),
        ([-1, 0, 1], 32768),
        ([0, -1, -1], 32768),
        ([0, 0, -2], 8),
        ([1, 1, 1], 73),
    ] {
        let [x, y, z] = chunk.map(|v| 32 * v);
        let mut cells = vec![KEEP; SECTION_CELLS];
        for i in 0..n {
            let k = if n == 32 {
                i
            } else {
                (i * 1867 + 32767) % 32768
            };
            let at = [x + k % 32, y + k / 32 % 32, z + k / 1024];
            let block = if chunk[0] == 0 {
                MAX_BLOCK
            } else {
                1 + (k % 2) as u16
            };
            assert!(grid.set(at, block));
            cells[k as usize] = block;
        }
        pages.push(expected(chunk, &cells));
    }
    assert_round_trip(&grid, &pages);
    assert!(grid.set([-33, 31, -1], 0));
    assert_round_trip(&grid, &pages[1..]);
}

#[test]
fn air_is_an_edit_and_only_materials_create_streamed_pages() {
    let mut grid = Grid::new([96, 64, 32]);
    grid.stream("flat", 3);
    let base = grid.get([31, 0, 0]);
    assert_ne!(base, 0);
    assert!(grid.reshape([32, 0, 0], Shape::Slab));
    assert!(grid.set_density([64, 50, 0], 57, 0));
    assert_eq!(grid.snapshot().shapes.len(), 1);
    assert_eq!(grid.snapshot().densities.len(), 1);
    assert_round_trip(&grid, &[]);
    for x in [31, 30, 0] {
        assert!(grid.set([x, 0, 0], 0));
    }
    let pages = [Page {
        chunk: [0, 0, 0],
        runs: vec![(1, 0), (29, KEEP), (2, 0), (32736, KEEP)],
    }];
    assert_round_trip(&grid, &pages);
    let mut saved = grid.snapshot();
    saved.pages[0].runs.pop();
    assert!(Grid::restore(saved, MAX_BLOCK).is_err());
    for x in [0, 30, 31] {
        assert!(grid.set([x, 0, 0], base));
    }
    assert_round_trip(&grid, &[]);
}

#[test]
fn finite_edge_padding_is_air() {
    let mut grid = Grid::with_bounds([-32, -32, -32], [33, 34, 35]);
    assert!(grid.set([-1, -1, -1], 300));
    assert!(grid.set([0, 1, 2], 1));
    let pages = [
        Page {
            chunk: [-1, -1, -1],
            runs: vec![(32767, 0), (1, 300)],
        },
        Page {
            chunk: [0, 0, 0],
            runs: vec![(2080, 0), (1, 1), (30687, 0)],
        },
    ];
    assert_round_trip(&grid, &pages);
}

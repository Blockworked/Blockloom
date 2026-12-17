# Distant terrain: streamed page cost (studies 045 to 047)

Study 045 asks to measure before changing anything. Its first fix, a bulk
fill for `graph` pages, had already shipped, so this starts with timings.

## What a streamed page costs

Release build, one page per tick, stream radius 4, timing each `flush`
(fill, light and mesh) on a fresh world as the window fills.

| preset   | pages | generate p50 | whole page p50 | p95     | max     |
|----------|-------|--------------|----------------|---------|---------|
| infinite | 405   | 0.57 ms      | 7.1 ms         | 8.6 ms  |         |
| graph    | 243   | 1.41 ms      | 6.9 ms         | 13.5 ms | 31 ms   |

Under callgrind (infinite), meshing was three quarters of a page. It read
its tile and a one-cell halo through `Grid::get` cell by cell: a map
lookup for edits, the section and residency each time, and for halo cells
in pages not yet loaded, a fresh worldgen column, because the 4096-column
cache evicted columns before the neighbouring page came back for them.

## First slice

- `Grid::gather` and `Grid::gather_cubes` read a box a section slice at a
  time, with range queries for edits and shapes. The mesher's halo and its
  custom-model pass use them. A test checks they match `get` and
  `shape_at` cell for cell, across resident, air, generated and edited
  pages, shaped cells and block models.
- The column caches keep 65536 columns (about 5 MB) instead of 4096.

| preset   | generate p50 | whole page p50 | p95     | max     |
|----------|--------------|----------------|---------|---------|
| infinite | 0.11 ms      | 3.0 ms         | 5.1 ms  | 6.7 ms  |
| graph    | 1.38 ms      | 3.6 ms         | 12.5 ms | 30.5 ms |

Mesh counts are unchanged (713 infinite, 648 graph).

## Next

- `graph` still has slow outliers (p95 12.5 ms); find which pages.
- Study 045 experiment 2: generate pages ahead of the mesher, off the
  frame, and cancel pages that leave the window.

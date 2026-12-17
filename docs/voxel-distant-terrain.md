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

## Second slice: the slow graph pages

The pages that still took 12 to 30 ms were not slow to mesh. Each one's
halo read cells in pages not generated yet, and every such read made a
whole page: 18 for the first page, 6 for each page after it along an axis.

- An empty tile in a streamed cube world draws nothing, so it is skipped
  before its halo is read. Air pages above the ground cost almost nothing.
- Cube faces only look across faces, so the halo leaves air in pages it
  touches only along an edge or corner. Diagonal pages go unmade.
- A graph page the generator proves is air (as sky light already does) is
  not generated to answer a halo read.

| preset   | whole page p50 | p95    | max     |
|----------|----------------|--------|---------|
| infinite | 1.07 ms        | 3.8 ms | 5.2 ms  |
| graph    | 1.38 ms        | 7.0 ms | 11.8 ms |

Mesh counts are unchanged. The slowest graph pages now make two to five
pages each, all of them face neighbours the window loads next anyway.

## Third slice: one graph page a frame (045 experiment 2)

Before drawing a streamed graph page, a frame now makes at most one page:
the page itself, then each face neighbour its mesh reads, one a frame. The
page draws on the frame its last neighbour is made. Pages the player
stands in still load at once, and pages that leave the window are dropped
from the queue as before, so nothing is made for them.

This stays on the frame rather than on a worker thread, so it works the
same in the browser build. A test holds every frame to one new page.

| preset | whole frame p50 | p95    | max     | frames for 243 pages |
|--------|-----------------|--------|---------|----------------------|
| before | 1.38 ms         | 7.0 ms | 11.8 ms | 243                  |
| after  | 1.41 ms         | 5.2 ms | 6.0 ms  | 279                  |

Mesh counts are unchanged.

## Next

- Studies 046 (coarse terrain first) and 047 (fading terrain in) are mostly
  Architect work; the VOXEL side of 046 is a headless coarse-first fixture.

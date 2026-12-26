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

## Study 046: does coarse terrain come first?

046 asks whether coarse tiles can show distant ground before the full
pages under them load. Blockloom already has the coarse path (levels 1 to
4, complete-cut publication), and its edit and stale-tile cases are
covered by `lod_publish` and `lod_mesh` tests. What was never measured is
how soon a coarse surface appears. The ignored test
`lod_mesh::coarse_first::coarse_first_against_full_first` times one coarse
tile against loading and meshing the pages it covers (infinite preset):

| coarse tile                  | full pages first | coarse first | frames to first surface |
|------------------------------|------------------|--------------|-------------------------|
| level 2 (4-cell samples, 32 wide) | 4.0 ms      | 13.9 ms      | 90                      |
| level 3 (8-cell samples, 64 wide) | 26.5 ms     | 108.8 ms     | 720                     |

Coarse first is about four times the CPU of full first and, at its frame
budget, takes 12 seconds at 60 frames a second to show a 64-cell tile. It
fails 046's own test (coarse-first convergence more than 10% slower than
full-first). The reason: a coarse sample reduces every cell under it, read
one at a time through `Grid::get`, so an 8-cell sample reads 512 cells; and
the per-frame budget for procedural worlds (1024 cell visits) was set when
each read could generate a column, leaving frames at 0.3 ms.

### Bulk coarse reads

`Grid::lod_box` now gives a whole row of coarse samples from one bulk read
of the cells beneath (a column lookup per x and z, a page lookup per graph
section) and reduces them in one pass. `Tile::advance` fills its samples a
row at a time through it. A test holds `lod_box` to `lod_sample` sample for
sample at every level, with edits, shaped cells, block shapes, densities and
samples out of bounds, in infinite and finite worlds. Bulk reads cost about
40 ns a cell, so the procedural budget is now 16384 cells, near 0.7 ms a
frame:

| coarse tile | full pages first | coarse first | frames to first surface | slowest frame |
|-------------|------------------|--------------|-------------------------|---------------|
| level 2     | 5.1 ms           | 5.6 ms       | 6                       | 1.2 ms        |
| level 3     | 30.0 ms          | 21.7 ms      | 60                      | 1.2 ms        |

A 64-cell coarse tile now shows in one second at 60 frames a second, not
twelve, and costs about a quarter less than the pages it covers. Level 2
reads a wider halo than the page it stands for, so it sits about even.

## Streamed cubes and player builds

The presentation hook now draws a distant section as soon as it is ready.
The simulation stream keeps its own near meshes and colliders. The camera
can see a build outside the resident window without loading a physics page.
The distance in chunks scales with voxel size. Zero removes the far meshes.

As in Architect, saved and live edits take priority over terrain generation.
The grid counts block and shape overrides by signed 32³ section, including
air edits. It rebuilds the index on checkpoint restore. The visual queue reads
the same generated cells, overrides and face neighbours as the near mesher.
A changed section and its affected neighbours rebuild. A complete near section
retires its distant mesh. Moving assemblies keep their own meshes.

The camera traverses a sparse octree near to far, with at most 256 nodes
visited, one graph prefetch and one far section meshed per presentation.
Infinite terrain shares a conservative column top across vertical levels.
The queue holds at most 8192 nodes. The renderer keeps up to 4096 sections
or 32 MiB of positions, normals, colors, indices, UVs and texture layer
indices. This excludes renderer copies, textures and GPU records. When full,
nearer or edited sections can evict distant generated ones. The distance
setting limits the search. Dense scenes can exhaust the budget sooner.

Edited sections always keep full resolution. Projected size and hysteresis
choose one, two or four cells across for generated terrain. Infinite terrain
uses a real column near the median canopy or ground height with its original
layers and air gaps. Other presets only merge gentle steps with matching
surface materials and continuous ground. The outermost cells on every face
stay exact so mixed resolutions share a boundary. Row bit masks skip buried
faces before the greedy mesher runs. Lit distant cubes approximate contact
shadows from the face halo and follow daylight. Glowing blocks retain emission.
The full light flood and colored sun stay near the player.

### Reproducing the checks

Run `cargo test -p blockloom-voxel --lib lod_far` and
`cargo test -p blockloom-voxel --test live_world distant_build`.
For mesh counts run `cargo test -p blockloom-voxel --lib compare_generated_sections -- --ignored --nocapture`.
For seed 7 over 64 generated sections, the reference mesher and the full-detail
row masks each emitted 68,470 triangles. Two-cell and four-cell samples
emitted 31,244 and 16,746. These counts exclude the renderer and collision.
The test prints CPU timings for local profiling. Use a release build for timing.

## Distant tiles in the browser

Desktop builds the horizon's tiles on worker threads. The Web player uses
the compute pool described in [Shipping](architecture/shipping.md). Each
job samples the ground and sky graph, applies the tile's edits, welds faces
and returns two opposite packed corners per rectangle plus batch bounds.
The renderer restores the other two corners along horizontal edges so
water keeps its level. It reconstructs triangle winding from the face tag
and budgets uploads by the expanded geometry. Replanning drops obsolete
tickets. When an exact tile covers the first ring in a packed Web world,
up to 4 MiB of its old GPU geometry can stay hidden for reuse. At most
four tiles qualify. A world reset or an edit discards stale geometry.

### Initial Cairnlight flight benchmark

Cairnlight 1.2.3, local Loom sandbox, headless Chromium 159, Vulkan WebGPU,
RTX 5080 Laptop GPU, 1280 by 720. The same release player ran four times
on a shared development machine, with workers on, off, off and on. The off
runs exposed two logical CPUs to the page to select the sliced path.

Create a fresh Creative world with the default seed (15679), set speed
to 12x, double tap Space and climb to about Y 372. Let the view settle,
then hold W for 25 seconds without turning. Each flight covered 3282 to
3298 blocks. Both worker flights returned 519 tile builds during travel.

| Mode | FPS | p95 frame | p99 frame | Worst frame | Over 33 ms | Over 100 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Local slices | 37.2 | 63.6 ms | 170.9 ms | 333.4 ms | 380 | 53 |
| Four workers | 58.9 | 21.2 ms | 35.7 ms | 82.1 ms | 43 | 0 |

Each row combines two flights. Intervals between WebGPU canvas texture
acquisitions measure render cadence, excluding duplicates within 1 ms.
The counts cover 50 seconds per row. Startup and screenshots fall outside
the measured interval. This test covers fast flight on one machine.

### Compact meshes and reuse

Replay the first worker build (`2273ad3a`) and this build with the same
600 requests captured from startup and the flight above. Load each release
player in Node 26, warm it up with 50 jobs, then alternate which player
runs first for each tile. Reverse that order for the second pass. Compare
the expanded result bytes after every job, outside the timed region.

| Player | Seconds, pass 1 | Seconds, pass 2 | Output per pass |
| --- | ---: | ---: | ---: |
| First worker build | 25.52 | 26.48 | 719,472,364 bytes |
| Compact mesh | 23.73 | 24.92 | 194,997,704 bytes |

The single-worker replay took 6.4% less time on average and sent 72.9%
fewer bytes. All expanded corners, indices, bounds and batch metadata
matched. The smaller result changes how much data travels between threads.
The renderer still uploads the same vertex and index formats.

For live comparisons, resume the same Creative save at [0.5, 372, -1.5],
12x speed, render distance 16, default graphics, using the same local
sandbox and hardware as above. Start timing at W down and stop at W up
after 25 seconds. Keep the simulation worker running even in the local
terrain runs. Each worker row combines two flights. Each local row covers
one flight.

| Desktop, 1280 by 720 | FPS | p95 | p99 | Worst | Over 100 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Original, four workers | 59.0 | 20.8 ms | 34.4 ms | 89.5 ms | 0 |
| Optimized, four workers | 59.0 | 22.0 ms | 34.1 ms | 65.7 ms | 0 |
| Original, local | 39.3 | 63.3 ms | 148.9 ms | 260.1 ms | 26 |
| Optimized, local | 53.4 | 30.9 ms | 43.5 ms | 93.6 ms | 0 |

Both worker builds covered 267 distinct tile locations during travel.
Keeping the first ring under exact tiles cut the number of results
received during each timed flight from 513 to 470. With compact meshes,
traffic fell from 611.7 to 148.3 MB per flight. This desktop was already
close to its 60 Hz ceiling. The p95 frame time increased slightly, while
the number of frames over 50 ms across both flights fell from nine to two.

### Android WebGPU

A Pixel 9 Pro running Android 17 and Brave 1.101.68 (Chromium 159) loaded
the same local Loom sandbox over USB. The portrait canvas was 960 by 1701.
The browser reported six logical CPUs and 4 GiB of device memory, so the
pool picked two terrain workers alongside the simulation worker. Each row
is one 25-second flight. Timing measures WebGPU canvas acquisition as above.

| Pixel 9 Pro | Speed | FPS | p95 | p99 | Worst | Over 100 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Original, two workers | 12x | 43.5 | 37.7 ms | 60.8 ms | 85.4 ms | 0 |
| Original, two workers | 12x | 29.1 | 48.5 ms | 85.1 ms | 102.5 ms | 3 |
| Optimized, two workers | 12x | 39.2 | 43.4 ms | 83.4 ms | 151.6 ms | 5 |
| Original, local | 12x | 5.6 | 525.9 ms | 698.7 ms | 876.4 ms | 101 |
| Optimized, local | 12x | 15.2 | 94.6 ms | 133.5 ms | 151.6 ms | 16 |
| Optimized, two workers | 1x | 34.8 | 56.1 ms | 85.9 ms | 100.4 ms | 1 |

At 12x the optimized workers returned 318 tiles and 129.3 MB during
travel. The original workers returned 273 tiles and 448 to 454 MB. The
last result arrived 0.67 seconds after stopping, down from 1.51 to 1.65
seconds. Phone frame rates varied enough between runs that the strongest
evidence is in throughput and traffic. The phone was charging and warm.
The original local run only covered about 2625 blocks. The others covered
about 3300 at 12x. The optimized local run still outran visible terrain.

Two 12x probes changed the pool limit in the original test page. One
worker returned 148 tiles at 33.9 FPS and finished 8.03 seconds after
stopping. Three returned 394 tiles at 28.9 FPS and finished after 0.41
seconds. Extra throughput came without a clear frame rate gain.

At 1x, start at Y 110 and fly about 275 blocks. The two workers returned
45 tiles and 12.9 MB. Across both workers, 77% of their time had no job
outstanding. Of 54 frame intervals over 50 ms, 36 overlapped no terrain
jobs. A diagnostic run at 640 by 1134 with the same 45 jobs reached 39.0
FPS and a 36.3 ms p95. Rendering cost deserves further measurement. The
player keeps the original resolution and worker limits.

### Local fallback

On the rendering thread a tile with sky islands took 60 to 230 ms.
Flying over new ground could require several at once.

The local fallback in `horizon/slice.rs` yields between rows. Its budget
starts at 32 ms while less than half the view is present, falls to 12 ms
while filling the rest, and drops to 4 ms once settled. These are targets.
A row can run past the deadline. Tiles invalidated by edits still finish
in one go. Workers never pause.

The initial slicing study used Cairnlight 1.2.2 in Chromium, flying
straight for 25 seconds. For frames over 25 ms, lost time counts the time
beyond a 60 FPS frame. Each run includes two slow frames from starting
and stopping the profiler.

| flight   |        | over 33 ms | over 100 ms | max    | lost time |
|----------|--------|------------|-------------|--------|-----------|
| creative | before | 25         | 11          | 250 ms | 2503 ms   |
| creative | after  | 3          | 1           | 133 ms | 268 ms    |
| airship  | before | 26         | 9           | 203 ms | 1972 ms   |
| airship  | after  | 2          | 1           | 149 ms | 317 ms    |

A test holds sliced tiles to the same meshes as whole ones. A new tile can
appear a second or two later, at the far edge of the view.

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
The distance in chunks scales with voxel size. Setting both visual
radii to zero removes distant meshes.

### Set the three distances

One chunk spans 32 cells. Enable streaming and use ordinary cube meshes
to control all three radii. The defaults keep the existing world settings.

| Setting | Values | Effect |
| --- | --- | --- |
| `simulation_chunks` | -1 or 0 to 64 | Horizontal radius around each viewer. At -1 the infinite preset follows `render_distance` in cells and other presets follow `stream_radius`. |
| `detail_chunks` | 0 to 64 | Request full resolution within this distance of the camera. Zero leaves selection to projected size. |
| `distant_chunks` | 0 to 256 | Search for visual terrain out to this distance or the detail radius, whichever is larger. |

For example, use `set_voxel_ranges` with 1, 3 and 6 to simulate one
chunk out, request full resolution through three and draw reduced
terrain through six. Full resolution uses the same cell geometry as
nearby terrain. The distant lighting approximation still applies.
The vertical simulation radius stays independent. A movement sweep
can temporarily request adjacent pages within the page budget.

Use the voxel stream reporter to check loaded simulation pages, pending
work, visual bytes, full and reduced sections outside the simulation
window and whether the current selection has hit a budget. A requested
distance is a search limit. At capacity, a resolution upgrade that
cannot fit keeps the current valid geometry. An edit invalidates that
geometry and takes priority over generated terrain.

### Keep moving bodies in range

Assemblies and fragments have separate draws. In a streamed world,
`member_pixels` sets a minimum projected diameter in logical pixels.
It defaults to 12. Use 0 to disable the size test or up to 256 to
hide small bodies earlier. The visual radius still applies.

The estimate uses the rotated grid bounds, the camera's vertical
field of view and the distance to the near edge of a bounding sphere.
A hidden body returns at 90% of the radius and 125% of the pixel limit.
Overlap with the simulation window, a nearby viewer or a pilot keeps a
body visible. Joined members stay together. Check **hidden bodies** in
the stream reporter. A hidden draw still has its body and collider.

### Keep builds and excavations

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

Native streamed CPU cubes use a temporary render-only copy when a
visible section moves between near and distant draws. The group is
`section/x/y/z`, named with the signed section address. Every material
in its replacement must be ready before the copy goes away. A second
edit changes which handles must be ready. Turning away, clearing a
world or replacing a section with air releases the old copy. See the
[upload limits](architecture/rendering.md#replacing-plugin-geometry).
This does not extend collision, actor simulation or fluid ticks.

### Reproducing the checks

Run `cargo test -p blockloom-voxel --lib lod_far` and
`cargo test -p blockloom-voxel --test live_world distant_build`.
For mesh counts run `cargo test -p blockloom-voxel --lib compare_generated_sections -- --ignored --nocapture`.
For seed 7 over 64 generated sections, the reference mesher and the full-detail
row masks each emitted 68,470 triangles. Two-cell and four-cell samples
emitted 31,244 and 16,746. These counts exclude the renderer and collision.
The test prints CPU timings for local profiling. Use a release build for timing.

The [signed dock survey](../plugins/voxel/samples/signed-dock/README.md#check-the-distant-view)
checks the actual player at a near radius of one section. The Vulkan
readback test adds a five-update delay before the replacement is submitted.

```sh
WGPU_BACKEND=vulkan cargo test -p blockloom-runtime --lib readback_has_no_empty_frame -- --ignored
```

## Distant tiles in the browser

Desktop builds the horizon's tiles on worker threads. A browser gives the
game one thread, where a tile with sky islands takes 60 to 230 ms, and
flying over new ground built several at once.

- `horizon/slice.rs` lets a build pause between rows. In the browser, tiles
  get 4 ms of each frame. Workers never pause.
- The first fill, a jump into terrain nobody has seen and tiles an edit
  left out of date still build in one go.

Cairnlight 1.2.2 in Chromium, flying straight for 25 seconds. Lost time is
what frames over 25 ms took beyond a 60 fps frame. Each run includes two
slow frames from starting and stopping the profiler.

| flight   |        | over 33 ms | over 100 ms | max    | lost time |
|----------|--------|------------|-------------|--------|-----------|
| creative | before | 25         | 11          | 250 ms | 2503 ms   |
| creative | after  | 3          | 1           | 133 ms | 268 ms    |
| airship  | before | 26         | 9           | 203 ms | 1972 ms   |
| airship  | after  | 2          | 1           | 149 ms | 317 ms    |

A test holds sliced tiles to the same meshes as whole ones. A new tile can
appear a second or two later, at the far edge of the view.

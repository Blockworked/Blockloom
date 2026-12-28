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
FPS and a 36.3 ms p95. That probe scaled the whole canvas, including
the HUD.

### Mobile rendering

Repeat the two flights on the Pixel 9 Pro above with the same Cairnlight
1.2.3 opening and the player from `77007caa` as the baseline. In this
session Brave reported seven logical CPUs and 8 GiB, so both players
started four terrain workers. The simulation worker stayed on. Use the
default quality settings and wait for the initial terrain jobs to settle.
Hold W for 25 seconds at Y 110 for 1x or Y 372 for 12x. These are local
release builds in Loom's sandbox. FPS and frame gaps use canvas texture
acquisition times, excluding startup, screenshots and duplicate calls
within 1 ms. They measure render cadence. Display presentation can differ.

The [mobile policy](architecture/rendering.md#quality-and-scaling) left
the canvas and HUD at 960 by 1701. The 3D scene dropped to 720 by 1276,
about 44% fewer pixels. Four-sample antialiasing, the three shadow
cascades and the render distance stayed unchanged.

| Pixel 9 Pro | Speed | FPS | p95 | p99 | Worst | Over 50 ms | Over 100 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline | 1x | 34.0 | 40.9 ms | 74.2 ms | 107.5 ms | 51 | 3 |
| Mobile renderer | 1x | 36.7 | 39.1 ms | 74.4 ms | 104.3 ms | 52 | 1 |
| Baseline | 12x | 34.9 | 54.6 ms | 97.3 ms | 141.4 ms | 49 | 8 |
| Mobile renderer | 12x | 35.6 | 48.9 ms | 69.1 ms | 109.0 ms | 41 | 1 |

The 1x rows pool two flights per build. Test the new build first, then
the baseline twice and the new build again. Each flight covered about
275 blocks and returned 51 tiles and 14.44 MB. Median frame time fell
from 29.3 to 24.5 ms. The 99th percentile and the count above 50 ms
barely moved. Individual averages ranged from 31.5 to 36.4 FPS on the
baseline and 31.6 to 41.8 FPS on the new build. The phone was warm and
connected over USB. Each flight began at Android thermal status 1 with
the GPU cooling control at zero.

At 12x each row is one flight of roughly 3300 blocks. The baseline ran
first. It returned 443 tiles and 144.94 MB during travel. The new build
returned 439 and 144.35 MB. The last replies arrived 51 and 39 ms after
releasing W. These are small samples on one phone.

Two separate 1x probes counted WebGPU resources over 159 frames each.
They compared the scaled player before and after binding reuse. Both
processed 20 terrain jobs and 4.63 MB during the 10.8-second flight.
New bind groups fell from 59.3 to 41.3 per frame and texture views from
18.7 to 9.7. The missing groups were ten unused skin bindings and eight
bloom bindings. These probes are excluded from the frame timing table.

GPU timestamps were collected in separate flights with no CPU profiler.
They span the earliest pass start to the latest pass end in one sampled
frame. Passes can overlap, so individual durations are not additive.
In one 1x flight per build, the median GPU span fell from 24.4 to
18.2 ms and p95 from 25.7 to 20.4 ms. The profiler sampled every
sixth frame when a query slot was free, recording 145 baseline frames
and 178 with the mobile renderer. Reads of WebGPU device limits fell
from 419 to 45 per frame on average.

### Collision checks during mobile rendering

The terrain workers build distant meshes. A moving body still needs an
immediate answer about the cells in its path. At 1x, even with the player
at Y 110, the airships circling the sky islands were asking for terrain.
An 8 by 8 by 8 box could generate a whole 32 by 32 by 32 page on the
main thread. In an 18-second Pixel CPU profile, 10 of 13 game callbacks
over 50 ms spent most of their samples in `Grid::generates_air`.

A narrow query now checks 8 by 8 columns using the same generator as a
full page. It caches a 32-bit [height mask](architecture/plugins.md)
and falls back to the full page if a block could be in the box. A local
check compared 16,265 boxes against 628 full pages around the three ship
routes and nearby islands. It used the same seed, graph ID, 28 block
definitions and 18 prefabs as the worker. All answers matched, including
1,760 occupied boxes.

In a repeat profile, all 393 air-query samples used the smaller fill.
No game callback took over 50 ms. Two canvas frame intervals still did.
These profiles use a 700 microsecond sampling interval and omit the
first 100 ms of callbacks after starting the profiler. The initial
profile preceded bloom binding reuse. Compare the unprofiled runs below
to isolate the collision change.

| Pixel 9 Pro, 1x | FPS | p95 | p99 | Worst | Over 50 ms | Over 100 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Renderer only | 41.8 | 37.5 ms | 65.7 ms | 101.0 ms | 47 | 1 |
| Renderer and height masks | 40.3 | 33.6 ms | 40.9 ms | 53.5 ms | 4 | 0 |

Each row pools two more 25-second flights using the same 1x protocol.
Both renderer-only runs preceded the mask runs. The four terrain workers
finished 51 jobs per flight. Three replies fell just outside the timing
window on the second renderer-only run. Individual averages ranged from
38.4 to 44.8 FPS. The clearest gain here was fewer long gaps.

### Combined mobile results

The browser backend now records the features and limits granted to each
WebGPU device at creation. In an 18-second profile at 1x, the renderer
with height masks read `GPUDevice.features` 8.06 times and
`GPUDevice.limits` 45 times per frame on average across 808 frames.
In a repeat profile with the device cache, neither getter ran during
703 flight frames. A replacement device gets its own values.

Compare the complete player against the compact worker build
(`77007caa`) using the [mobile protocol](#mobile-rendering) above.
These flights ran without the CPU profiler or GPU timestamp collection.
Both builds used the same opening pack, seed 15679 and four terrain
workers. The measurements include all three changes together.

| Pixel 9 Pro | Speed | FPS | Median | p95 | p99 | Worst | Over 50 ms | Over 100 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Compact workers | 1x | 37.5 | 23.5 ms | 46.8 ms | 76.7 ms | 113.9 ms | 86 | 1 |
| All changes | 1x | 45.3 | 20.6 ms | 31.7 ms | 43.6 ms | 76.8 ms | 8 | 0 |
| Compact workers | 12x | 35.0 | 25.6 ms | 47.8 ms | 74.4 ms | 99.4 ms | 39 | 0 |
| All changes | 12x | 37.1 | 23.9 ms | 45.6 ms | 62.3 ms | 100.0 ms | 27 | 0 |

At 1x, run four flights in the order new, baseline, baseline, new.
Each run covered 274 to 275 blocks and received 51 replies totaling
14.44 MB. The new player averaged 46.4 and 44.1 FPS. The baseline
averaged 35.0 and 40.1 FPS. Android reported mild thermal pressure at
the start of each run, with GPU cooling at zero. Cooling rose to level
four by the end of the first baseline flight and ended at zero in the
other three. The second pair alone had 19 gaps over 50 ms on the
baseline and four on the new player.

Across both baseline flights, 74 of the 86 long gaps occurred while no
terrain job was pending. All eight remaining long gaps on the new
player overlapped a job. Two included a reply. Overlap alone cannot
tell which work caused a delay.

At 12x, run the baseline first and the new player second, once each.
They covered 3292 and 3309 blocks and finished all 440 and 445 jobs.
During travel the baseline received 436 replies totaling 143.76 MB.
The new player received 443 totaling 145.25 MB. The last replies arrived
96 and 103 ms after releasing W. Both flights began and ended with GPU
cooling at zero. The worst gap stayed near 100 ms. Of the new player's
27 gaps above 50 ms, 18 included a reply and nine overlapped a pending job.

The final player also recorded 183 GPU timestamp samples in a separate
1x flight. The median span was 18.2 ms and p95 was 20.3 ms, close to
the renderer-only result above. The baseline measured 24.4 and 25.7 ms.
The scaled 3D depth texture still used four samples per pixel. The UI
texture stayed at 960 by 1701 throughout the scaled portion.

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

# VOXEL edit latency (study 034, gate 0)

What one block edit costs VOXEL, from the `set` call to the answer that
carries the remeshed tiles. Release build, caves preset 128x64x128, seed 7,
one cave wall cell, 40 edits per row (carve, place, slab, ramp). Bench:
`plugins/voxel/tests/edit_latency.rs`, run with
`cargo test --release -p blockloom-voxel --test edit_latency -- --ignored --nocapture`.
Times include the JSON round trip through the native plugin boundary.

| mode | cell | median ms | p95 ms | tile meshes | answer |
|---|---|---|---|---|---|
| cubes | mid-tile | 7.9 | 8.8 | 16 | 292 KB |
| cubes | section edge | 40.7 | 44 | 64 | 1.5 MB |
| cubes | six edits, one frame | 61 | | | |
| cubes, lit | mid-tile | 350 | | 179 | 9.8 MB |
| cubes, lit | section edge | ~490 | | | |
| cubes, lit | six edits, one frame | 2700 | | | |
| smooth | mid-tile | 32 | | | 1.45 MB |
| smooth | section edge | 182 | | | 7.7 MB |
| smooth | six edits, one frame | 244 | | | |
| GPU meshing | mid-tile | ~9 | | | |
| GPU meshing | section edge | ~46 | | | |

Gate 0 asks for median within one 60 Hz interval, p95 within two, and no
hitch over 2 ms on the main thread. Every row hitches far past 3 ms, so the
gate fails and the study continues.

## Where the time goes

- One edit remeshes the whole 32-cube section: all 8 of its 16-cube tiles,
  even for a cell in the middle of one tile. A cell on a section edge
  remeshes both sections (16 tiles). Lighting widens this to every section
  the light change reaches.
- Split for one cubes edit (723 KB answer): `flush` 8.8 ms, encoding the
  answer 6.2 ms, the host parsing it 3.5 ms. Meshing and JSON cost about
  the same, and both grow with the number of tiles sent.

## After tile-granular redraws

An edit now redraws only the 16-cube tiles it can change (the cell plus
the halo smooth surfaces and ambient occlusion read), not the whole
section. Same bench:

| mode | cell | median ms | p95 ms | tile meshes | answer |
|---|---|---|---|---|---|
| cubes | mid-tile | 1.2 | 1.4 | 2 | 33 KB |
| cubes | section edge | 4.9 | 5.9 | 8 | 210 KB |
| cubes | six edits, one frame | 6.6 | | 12 | 186 KB |
| smooth | mid-tile | 3.9 | 4.6 | 2 | 189 KB |
| smooth | section edge | 23.5 | 27.8 | 8 | 1.2 MB |
| smooth | six edits, one frame | 28.9 | | 12 | 1.1 MB |

## Lit worlds

A lit edit redraws its tiles, each with its own light field. The first
version queued whole sections below the edit and around it, then
redrew one tile per frame. The measurements below cover that version.
After the queue drains the meshes match a full redraw exactly (unit test
`a_lit_edit_draws_its_tiles_now_and_relights_the_rest_to_match_a_full_redraw`).

| mode | cell | median ms | p95 ms | tile meshes | answer |
|---|---|---|---|---|---|
| cubes, lit | mid-tile | 4.7 | 6.6 | 2 | 114 KB |
| cubes, lit | section edge | 23.9 | 35.0 | 8 | 669 KB |
| cubes, lit | six edits, one frame | 42.5 | | 12 | 672 KB |

Mini-survival sample nightfall: 14 ms a frame before, 4 ms now.

### Relighting drawn tiles

The queue now contains only tiles with published faces. A later edit
can replace an older request, a geometry update satisfies it and
moving away retires it. The signed roof and lamp checks and the Linux
frame observations are in [VOXEL verification](voxel-roadmap.md#relighting).

With the column skylight queue and scoped redraw on a Core Ultra 9
275HX, the release cave test measured 2.62 ms median and 2.97 ms p95
for a lit carve mid-tile. At the section edge it took 11.11 and
11.63 ms. Six edits cost 16.28 ms median and 16.40 ms p95. The
measurements cover the immediate answers through the plugin boundary.
Follow-up color work runs on streaming hooks.


## Packed mesh answers

VOXEL now writes a mesh's vertex lists (positions, normals, colors,
indices, uvs, layers) as base64 of their little-endian bytes instead of
JSON numbers. `MeshData` reads either form (`blockloom_plugin_api::packed`),
so other plugins may keep sending arrays. Answers stay about the same size
(base64 of an f32 against a five-place decimal), but writing and parsing
them is a byte copy. Same bench, median ms:

| mode | cell | before | packed |
|---|---|---|---|
| cubes | mid-tile | 1.7 | 1.3 |
| cubes | section edge | 8.0 | 5.1 |
| cubes | six edits, one frame | 11.2 | 7.7 |
| cubes, lit | mid-tile | 5.3 | 3.9 |
| cubes, lit | section edge | 25.2 | 15.6 |
| smooth | mid-tile | 3.7 | 1.6 |
| smooth | section edge | 26.2 | 9.6 |
| cubes, GPU meshing | section edge, place | 46.3 | 24.4 |

Positions are no longer rounded to five places on the way out, so meshes
arrive exactly as meshed.

## GPU-meshed edits by tile

GPU buffers are now kept per mesh tile, so a GPU-meshed edit frees and
redraws only the tiles it reached, like any other edit. Unit test
`a_gpu_meshed_edit_redraws_its_tiles_and_keeps_the_other_buffers` checks,
for cubes and smooth, that every mesh still drawn keeps a live buffer and
that the result matches a full redraw. Same bench, median ms:

| GPU meshing, cubes | before | by tile |
|---|---|---|
| place mid-tile | 9.7 (16 tiles) | 1.4 (2 tiles) |
| place section edge | 46.3 (64 tiles) | 5.8 (8 tiles) |
| six edits, one frame | 68.8 | 8.2 |

The "before" column is before packed answers too.

## Saving edits to streamed sections

A streamed save writes overrides, including dug air. The other positions
in each 32-cell-wide section use `KEEP`, which restores generated land.
The section order, x-fastest offsets and runs are unchanged. Sparse
sections now sort the offsets and write the gaps directly. The grid's
override count also includes shape changes. It only selects the encoder.
Above 2,048 entries a section uses the dense scan. The finite path still
scans its stored cells, one section at a time.

### Reproduce the native measurement

Run the same test on both builds. Set `VOXEL_SAVE_ROOT` to a directory
on the drive to measure. The test creates its own temporary folder there.

```sh
VOXEL_SAVE_ROOT="$HOME" VOXEL_SAVE_ROUNDS=1 cargo test --release --locked \
  -p blockloom-voxel --test edit_latency -- streamed_checkpoint_cost --ignored --nocapture
```

The default is 60 samples after two warmups. Set `VOXEL_SAVE_CASE=512/1`
to run one case. The test prints the median, p95 and maximum in
nanoseconds. Counts -1, -2 and -3 denote a uniform full section, an
alternating sequence in wire order and one alternating section in a
128-section history with eight edits in each other section.

The table uses 60 fresh process pairs with one measured sample per
operation after two warmups. The first process alternated between the
old and new code. Linux on an Intel Core Ultra 9 275HX, CPU 5, release
builds, local Btrfs, warm file cache. The editor was used for separate
preview checks during part of this run. Each pair compared the length
and digest of the full JSON, and each store had to return the original
bytes. The same save slot was used for the timed edit and the reload.

| Sections | Edits per section | Grid p95 ms before | After | Edit with disk save p95 ms before | After |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1 | 1 | 0.047 | 0.0002 | 0.353 | 0.259 |
| 1 | 8 | 0.046 | 0.0003 | 0.353 | 0.251 |
| 1 | 32 | 0.047 | 0.0004 | 0.342 | 0.255 |
| 128 | 1 | 5.940 | 0.014 | 6.459 | 0.342 |
| 128 | 8 | 6.183 | 0.029 | 6.703 | 0.534 |
| 128 | 32 | 6.042 | 0.082 | 7.040 | 1.117 |
| 512 | 1 | 25.891 | 0.058 | 28.517 | 1.502 |
| 512 | 8 | 25.549 | 0.130 | 28.585 | 1.606 |
| 512 | 32 | 26.087 | 0.359 | 31.088 | 4.511 |
| 1 | Uniform | 0.126 | 0.121 | 0.434 | 0.380 |
| 1 | Alternating | 0.095 | 0.095 | 3.231 | 3.172 |
| 128 | Mixed | 6.186 | 0.137 | 10.029 | 4.060 |

For 512 single edits, the unchanged checkpoint occupied 26,167 bytes.
Median disk edit time went from 26.59 to 1.44 ms and the maximum from
31.86 to 2.28 ms. Resampling the 60 pairs 5,000 times gave a 95%
interval of 25.69 to 27.48 ms for the p95 reduction. The alternating
control's interval included zero. At p95 the explicit save took 26.27
then 0.40 ms, the memory-backed edit 27.18 then 1.48 ms and the edit
with persistence off 1.09 then 1.12 ms. Reload took 5.20 then 5.21 ms.
Reload ends when the plugin returns. It excludes later streamed meshes.
An accepted no-op `set` still issued one save when persistence was on.
The timer includes the store call. It does not establish power-loss
durability.

In a separate allocator probe with the same page encoder and 512
single edits, peak additional live allocations for the page runs were
33,595,472 bytes with slabs, 129,536 with one reused scratch page and
65,300 with the adaptive encoder. The single full section used 164,112
then 164,376 bytes. Whole-process peak RSS across the native matrix
had a median of 45.60 then 28.77 MiB. The results are specific to this
machine.

### Timing a visible edit

[Signed dock](../plugins/voxel/samples/signed-dock/README.md#check-autosave-with-512-sections)
has a second workload. The `--markers` project starts with 512 edited
sections and a pink block at (-1, 2, 3). Q changes it to blue and X
restores pink. The two installed Linux players had SHA-256 prefixes
`f8f0da0e7200` and `0e687ad5a30c`. Their VOXEL source trees differed
only in the page encoder. Both used editor `1765efad9447`.

For each path, run 60 pairs of fresh launches. Alternate which player
runs first. After four warm-up changes in each launch, time one Q and
one X, with a 230 ms key hold and 180 to 202 ms between keys. The timer
starts at dispatch to the private input helper and ends at the first
matching color in a KWin capture. A 1600 by 1000 virtual output was
sampled at (785, 585) with a 2 ms wait between attempts. This includes
compositor scheduling and capture time. It does not measure a physical
display. The VOXEL builds ran separately. The editor series resumed
after the virtual display restarted at pair ten.

Every change had to reach the expected saved material, with 512 pages
and a 40,555 byte save. The full SHA-256 digest of each color's file
matched across the two players, the editor and the standalone builds.
The runner checked the last file again after a normal exit. The table
uses the slower change in each launch, in milliseconds.

| Linux path | Median before | After | p95 before | After | Maximum before | After |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| GPUI Play | 66.75 | 49.53 | 87.03 | 76.69 | 177.36 | 117.56 |
| Standalone | 93.66 | 95.51 | 100.62 | 100.37 | 110.76 | 110.73 |

In Play the new encoder was faster in 55 of 60 pairs. The median
improved in both launch orders. Resampling whole pairs 5,000 times
gave a 95% interval of 14.27 to 22.34 ms for the median reduction.
The p95 difference was inconclusive (-41.86 to +21.50 ms for new
minus old). In the standalone game the new encoder was faster in 25
of 60 pairs. Both intervals included zero (-1.66 to +3.76 ms for the
median, -3.64 to +7.49 ms for p95). This test supports a faster
typical visible edit in this Play session. The standalone measurement
did not demonstrate a visible speedup.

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

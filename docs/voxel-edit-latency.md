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

Lit worlds and GPU-meshed sections still redraw whole sections: light
reaches past the tile, and GPU buffers are kept per section.

## Next

1. Lit worlds: send the edited tiles first and relight the rest over the
   following frames.
2. Cut the cost of sending mesh effects (smaller encoding, or fewer bytes).
3. Keep GPU buffers per tile so GPU-meshed sections redraw by tile too.

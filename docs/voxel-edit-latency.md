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

## Next

1. Remesh only the dirty tiles and the neighbours whose faces or ambient
   occlusion the edit can change.
2. Cut the cost of sending mesh effects (smaller encoding, or fewer bytes).
3. For lit worlds, send the edited tile first and relight the rest over the
   following frames.

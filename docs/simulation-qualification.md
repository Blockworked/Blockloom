# Simulation graph qualification

The editor offers one optional, project-wide decoration. Start in
[Tools > Simulation graph](../blockloom-gpui/README.md#simulation-graph)
or open one of the [three 2D puzzles](architecture/2d.md). Existing
projects have no graph. The standard particle system, world generator,
water, collisions and game clock keep their usual implementations.

## What the player checks

Graph version 1 accepts only generated buffer kernels. Creator input
contains no shader source, loop, pointer, host buffer name or operation
that can fire a game event. Node IDs identify whole, immutable versions.
Each dispatch writes one word per logical element and returns early on
padding. A separate pass orders each dependency. Delay publishes all its
retained inputs together. Its first snapshot comes from the author's seed.
The [data model](architecture/data-model.md#optional-simulation-graph)
describes how that recipe survives a save, undo and export.

The CPU and GPU use a closed unsigned 32-bit profile.

- A particle has a stable slot and two wrapping 16-bit coordinates.
  Drift uses signed integer division toward zero for the offset on each
  axis. Only the seed mixer deliberately multiplies modulo 2 to the power 32.
- A grid holds one value from 0 to 65,535 per cell in row order. Flow wraps
  whole rows and columns. Diffuse exchanges a fraction of each difference
  with the four adjacent cells inside the field. The CPU visits each shared
  face once. WGSL gathers the same exchanges independently from frozen
  inputs. A divisor of at least four bounds simultaneous outflow. Tests
  compare each cell, including initially empty ones and sealed borders.
- Terrain samples a seeded integer field at cell centers. Three interpolated
  layers and a distance falloff produce a height for the color palette.
  Blend takes an integer percentage of two equal grids. Terrace rounds to
  the nearest band. These pixels never enter the world's cell database.

Every displayed GPU result and every retained Delay input must match the
CPU evaluation word for word. A mismatch reports the producing node and
first differing index. The CPU owns the next checkpoint. Publication also
requires the active run, scene, plan, predecessor, private output names,
offset zero, exact lengths, unsigned words and one successful read per
output. Neither a good checksum nor a ready queue suffices.

The [renderer](architecture/rendering.md#simulation-graph-outlet) submits
one bounded batch to the existing compute engine on Bevy's device. There
is one in-flight slot and one replaceable request. No other graph can
consume its budget. At most 32 allocations, 32 initialization or dispatch
commands and four reads enter a batch. Requested compute buffers and
staging together fit in 6 MiB, including 16-byte storage rounding. This
excludes implementation overhead, pipelines and the independent output
image. Its largest CPU pixel copy is 921,600 bytes. A cancellation may
drop the answer immediately. It cannot free the slot until queue completion
and every map callback have landed. A changed device invalidates even a
mapped answer waiting for consumption.

The [fallback policy](architecture/runtime.md#visual-simulations) never
waits on the GPU in a fixed update. The visual can wait, fall back on the
same predecessor, or disappear. GPU results cannot affect the gameplay
light meter. The local operator can force CPU or disable the decoration.
A headless server has no simulation outlet. No hardware result qualifies
gameplay, networking or saves.

## How to repeat the checks

Run from the checkout after `just prepare-patched-deps`. Select the Vulkan
driver for the device under test. The hardware test rejects a software
adapter. The offscreen test requires a renderer and an unset
`BLOCKLOOM_SIMULATION`.

```sh
export WGPU_BACKEND=vulkan
export VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json
export CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0
cargo test --locked -p blockloom-plugin-gpu --features engine -- \
  --include-ignored --test-threads=1
cargo test --locked -p blockloom-plugin-api -p blockloom-plugin-host --lib -- \
  compute:: gpu_ a_changed_portable_plugin
cargo test --release --locked -p blockloom-runtime --lib --no-default-features --features plugins -- \
  plugin_compute::tests visual_simulation:: simulation_puzzles simulation_images \
  --include-ignored --nocapture --test-threads=1
cargo test --locked -p blockloom-core -p blockloom-app --lib --test simulation --test golden -- \
  simulation physics::sample:: pack::tests:: every_golden_project golden_documents_pass_their_derived_schemas \
  shell::tests::create_project_offers_every_template_in_the_gallery
cargo test --locked -p blockloom -p blockloom-hub -- simulation::tests commands::tests \
  dimension_changes_keep_only_compatible_templates hub::operations::tests
cargo test --locked -p blockloom-node-canvas --tests -- --test-threads=1
just prune-target
```

Use the same release flags to build the native player. In a project folder
containing a sample, select **Build** with the local runtime or use the
shell. Choose an empty export directory. The player logs the path taken
on its first publication. The editor puts the same message in **Run log**.

```sh
cargo build --release --locked -p blockloom-runtime --bin blockloom-runtime \
  --no-default-features --features plugins
just prune-target
```

To sample an exported Linux game, set `BLOCKLOOM_PROFILE_SECONDS=5`,
`BLOCKLOOM_PROFILE_WARMUP=2`, `BLOCKLOOM_PROFILE_PASSES=0` and
`BLOCKLOOM_PROFILE_OUT` to a fresh JSON path for each launch. Compare
the default run with `BLOCKLOOM_SIMULATION=cpu` and
`BLOCKLOOM_SIMULATION=off`. Check the revision against the output of
`check-simulation` and the game's `simulation_revision` in `game.pack`.
The [runtime notes](architecture/runtime.md#visual-simulations) define
the counts, latency and publication work.

## Interpreting the measurements

The hardware test runs the same graph on the CPU and the checked GPU
engine, with the same initial data and successor checkpoint. It compares
every word on all five warm-ups and 100 timed steps per case. Even the
static island recipe runs repeatedly here. In Play it runs once.

- Compile covers scheduling, initial data, code generation, Naga and the
  recipe digest. Pipeline covers device checks, the engine's second shader
  check and pipeline creation. These are one-shot wall times on a machine
  with driver caches.
- CPU is one reference evaluation. Submit covers creation of the ordered
  commands, staging, encoding and queue submission. GPU is a timestamp
  pair around the batch, including buffer copies. It excludes host work.
- Readback starts at the beginning of submit and ends after the test
  waits for completion, collects maps and decodes the reply. It already
  includes submit. Accept follows readback and includes the CPU reference
  and exact check. The normal renderer polls without waiting. Neither
  interval includes rendering the final image or the time until display.
- Memory comes from wgpu's allocator report before the batch, sampled
  just after warm-up submissions, and after dropping the batch and draining
  the queue. These are live allocation samples. Driver residency, process
  memory and a continuous peak require separate measurement.

## Native Vulkan results

Measured on Linux, 29 December 2026 with Rust 1.100, wgpu 30 and Bevy
0.20.1 in the optimized release profile with incremental builds disabled.
Other builds shared the machine. These are engineering checks, with no
frame-rate or acceleration guarantee.

- NVIDIA GeForce RTX 5080 Laptop GPU, driver 620.85.02.
- Intel Graphics (ARL), Mesa 27.0.0-devel (git-3330365c23).
- Both Vulkan devices enabled eight storage bindings per shader stage,
  134,217,728 bytes per storage binding, 256 invocations per workgroup
  and 65,535 workgroups per axis. The hardware probe requested timestamp
  queries inside encoders. Play requires no timestamp features.

Fireflies uses 256 particles. Tail uses 65,535. Islands is a 160 x 90
terrain, diffusion and terrace chain. Ink flows and diffuses a 96 x 54
grid. Mix blends in 25% terrain and reads both the result and the separate
input to the delay. Full uses 16 buffers at 256 x 256, three delays,
one seed, 12 dispatches and four outputs. This fills the 4 MiB storage,
1 MiB upload and 1 MiB readback allowances together.

Each timing cell gives p50 / p95 / p99 in microseconds. Refer to the
intervals above before comparing columns.

| Device | Case | CPU | GPU batch | Submit | Readback | Accept |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| NVIDIA | Fireflies | 0.7 / 0.7 / 0.7 | 13.1 / 13.9 / 14.4 | 22.1 / 23.6 / 25.9 | 72.7 / 77.0 / 83.5 | 0.8 / 0.9 / 1.2 |
| NVIDIA | Islands | 386.3 / 408.9 / 412.2 | 25.7 / 27.1 / 29.2 | 44.5 / 78.5 / 92.2 | 121.6 / 857.3 / 961.1 | 391.4 / 410.6 / 414.1 |
| NVIDIA | Ink | 28.8 / 32.5 / 34.3 | 19.3 / 21.2 / 24.2 | 32.4 / 76.2 / 103.5 | 96.5 / 868.6 / 971.3 | 30.4 / 33.1 / 34.8 |
| NVIDIA | Tail | 125.9 / 129.9 / 131.5 | 25.7 / 26.5 / 28.5 | 52.4 / 58.7 / 61.9 | 143.7 / 185.4 / 508.6 | 138.2 / 145.5 / 149.5 |
| NVIDIA | Mix | 132.0 / 159.5 / 354.3 | 34.8 / 36.4 / 41.7 | 61.5 / 139.9 / 157.1 | 157.5 / 368.0 / 665.2 | 134.9 / 301.1 / 366.6 |
| NVIDIA | Full | 687.3 / 937.4 / 1213.2 | 114.6 / 124.9 / 147.7 | 273.0 / 396.6 / 434.0 | 617.9 / 885.8 / 1096.9 | 732.9 / 874.9 / 1039.5 |
| Intel | Fireflies | 0.7 / 0.7 / 1.9 | 51.8 / 52.0 / 52.3 | 30.6 / 40.4 / 91.7 | 304.6 / 320.4 / 327.2 | 0.8 / 0.8 / 1.2 |
| Intel | Islands | 372.2 / 376.3 / 377.8 | 109.6 / 109.9 / 110.0 | 47.6 / 73.4 / 90.4 | 739.5 / 857.3 / 907.7 | 373.6 / 378.2 / 379.1 |
| Intel | Ink | 29.2 / 29.6 / 30.8 | 78.0 / 78.4 / 78.5 | 42.8 / 63.2 / 78.6 | 449.4 / 474.9 / 505.5 | 30.0 / 30.6 / 32.5 |
| Intel | Tail | 119.1 / 122.2 / 124.5 | 305.2 / 305.7 / 305.9 | 66.9 / 94.0 / 98.4 | 2413.8 / 2563.6 / 2589.4 | 131.8 / 139.3 / 142.6 |
| Intel | Mix | 130.6 / 135.3 / 138.1 | 124.7 / 125.1 / 129.0 | 71.2 / 92.5 / 109.2 | 699.5 / 832.7 / 864.3 | 130.3 / 135.8 / 138.5 |
| Intel | Full | 672.2 / 785.5 / 848.0 | 863.9 / 867.0 / 1052.5 | 518.0 / 671.3 / 796.6 | 9585.3 / 10567.5 / 11125.5 | 782.5 / 896.4 / 983.9 |

One-time compile and pipeline times are milliseconds. Allocator figures
are bytes across the whole probe device. The last sample followed a
queue drain. Live allocations returned to or below the starting value
in all twelve runs.

| Device | Case | Compile | Pipeline | Before | Warm sample max | After |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| NVIDIA | Fireflies | 0.265 | 10.647 | 524,784 | 529,936 | 524,576 |
| NVIDIA | Islands | 0.378 | 30.693 | 524,576 | 755,008 | 524,576 |
| NVIDIA | Ink | 0.266 | 16.439 | 524,576 | 649,024 | 524,576 |
| NVIDIA | Tail | 0.379 | 8.386 | 524,576 | 1,835,328 | 524,576 |
| NVIDIA | Mix | 0.275 | 24.293 | 524,576 | 711,232 | 524,576 |
| NVIDIA | Full | 1.698 | 32.244 | 524,576 | 7,864,640 | 524,576 |
| Intel | Fireflies | 0.227 | 1.934 | 524,816 | 529,984 | 524,568 |
| Intel | Islands | 0.353 | 41.718 | 524,568 | 755,008 | 524,568 |
| Intel | Ink | 0.240 | 8.553 | 524,568 | 649,024 | 524,568 |
| Intel | Tail | 0.351 | 34.249 | 524,568 | 1,835,324 | 524,568 |
| Intel | Mix | 0.264 | 7.226 | 524,568 | 711,232 | 524,568 |
| Intel | Full | 1.295 | 6.686 | 524,568 | 7,864,640 | 524,568 |

The complete GPU path includes submission, readback and the CPU check.
Keep CPU only selected when it meets the visual goal. No stock emitter,
terrain generator or gameplay system switches to compute.

## Correctness, reload and lifetime

Each device matched all six cases for 105 steps each. A second set ran
four steps on each of thirteen boundary graphs. It included 1, 63, 64, 65 and
65,536 particles with extreme signed drift, plus 1 x 1, 1 x 127, 129 x 1,
17 x 5 and 256 x 256 grids. Additional graphs exercised 32 nodes,
a shuffled mixed field with a known 4 x 4 answer, and a recipe that
hits 4 MiB storage, 1,048,576 invocations and 33,554,432 weighted
work units together.

At the old engine API, queueing a marker of 11, replacing a same-name
kernel with a marker of 22, then running the old queue returned 22 under
the old tag on NVIDIA. That reproduction used the engine from
`6e3b5828`. The regression now cancels the changed owner's queue and
retains other owners' work. The portable-plugin test covers both render
schedules. A separate graph reload test submits an old revision, replaces
it, rejects its result and verifies the new result and single consumption.

A missing final kernel and a valid kernel with the wrong shift both
fell back to the CPU from the last committed step. Substituting a second
logical device invalidated old requests before and after mapping. The
latest of 63 replacement requests completed. Neither test induced a
driver crash or physical loss of the display device.

Both adapters drew identical CPU and GPU island pixels into a 640 x 360
target in pipelined 2D and non-pipelined 3D. Changing the seed changed
the image. On replacement, the old entity was gone while one image was
still retiring. The checks follow the active sprite or material and
separately verify release from both the main and render asset stores.
They also compare 24 successive Fireflies and 24 Ink publications with
the CPU images, pause and resume, and verify a clear target on Stop.
Manual 34 ms simulation deltas in this test are independent of wall time.

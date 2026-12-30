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

The desktop checker launches the executables you select. Run it on
trusted local exports with a display and a new output directory. On a
Mac, pass the binary under `Contents/MacOS`. For a control, use a copy of
Ink drift with the graph removed. The checker alternates the first path
between trials, tries **off** once per graph and saves the individual
reports and logs. A graph with GPU enabled must have actual checked steps
on a discrete or integrated adapter. Use `--no-compute` to test a build
without that backend. A CPU-only graph never requests GPU work.

```sh
python3 scripts/check-simulation.py --trials 3 --out target/trail-results \
  "build/Firefly trail (Linux x64)/Firefly trail" \
  "build/Ink drift (Linux x64)/Ink drift" \
  "build/Island hopper (Linux x64)/Island hopper"
```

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
| NVIDIA | Fireflies | 0.6 / 0.9 / 1.9 | 12.8 / 14.0 / 14.8 | 21.8 / 37.9 / 65.5 | 68.4 / 107.8 / 240.1 | 0.7 / 1.3 / 1.6 |
| NVIDIA | Islands | 383.0 / 398.1 / 500.7 | 25.5 / 29.1 / 43.1 | 41.0 / 85.0 / 102.6 | 122.7 / 557.9 / 899.9 | 384.2 / 403.3 / 407.9 |
| NVIDIA | Ink | 32.9 / 34.0 / 36.1 | 20.6 / 21.5 / 24.7 | 31.9 / 61.6 / 99.9 | 90.9 / 132.0 / 623.4 | 33.8 / 35.9 / 38.1 |
| NVIDIA | Tail | 119.4 / 124.8 / 136.8 | 25.2 / 26.5 / 48.9 | 50.5 / 76.4 / 90.7 | 135.4 / 176.1 / 188.2 | 131.4 / 138.2 / 145.5 |
| NVIDIA | Mix | 137.0 / 144.8 / 147.5 | 34.7 / 36.0 / 44.1 | 42.1 / 78.5 / 99.7 | 122.8 / 179.2 / 543.8 | 138.2 / 146.4 / 148.2 |
| NVIDIA | Full | 786.5 / 874.9 / 967.0 | 117.1 / 138.1 / 143.2 | 330.5 / 451.5 / 486.5 | 654.4 / 1009.8 / 1254.9 | 906.0 / 1008.5 / 1202.4 |
| Intel | Fireflies | 0.9 / 1.8 / 3.2 | 66.2 / 73.9 / 74.0 | 45.1 / 85.9 / 299.1 | 436.4 / 1028.8 / 1195.4 | 1.1 / 2.3 / 4.8 |
| Intel | Islands | 388.8 / 417.8 / 428.3 | 121.6 / 134.5 / 135.4 | 59.6 / 111.2 / 128.6 | 826.1 / 1293.2 / 1404.0 | 391.3 / 420.4 / 427.4 |
| Intel | Ink | 34.0 / 37.5 / 38.9 | 84.2 / 101.2 / 103.3 | 50.5 / 91.8 / 100.1 | 492.7 / 1060.3 / 1152.5 | 34.5 / 39.0 / 40.5 |
| Intel | Tail | 120.6 / 145.7 / 162.4 | 309.8 / 340.2 / 340.5 | 65.4 / 129.3 / 158.1 | 2389.4 / 2934.8 / 3091.8 | 137.1 / 185.6 / 212.0 |
| Intel | Mix | 136.9 / 146.0 / 149.9 | 130.3 / 142.5 / 142.8 | 57.8 / 103.1 / 138.3 | 681.8 / 788.9 / 831.6 | 138.8 / 148.8 / 150.2 |
| Intel | Full | 851.3 / 981.3 / 1119.7 | 870.9 / 938.3 / 1012.1 | 661.1 / 1028.0 / 1320.5 | 9920.6 / 11242.5 / 11592.3 | 967.2 / 1085.0 / 1160.6 |

One-time compile and pipeline times are milliseconds. Allocator figures
are bytes across the whole probe device. The last sample followed a
queue drain. Live allocations returned to or below the starting value
in all twelve runs.

| Device | Case | Compile | Pipeline | Before | Warm sample max | After |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| NVIDIA | Fireflies | 0.179 | 0.457 | 524,784 | 528,912 | 524,576 |
| NVIDIA | Islands | 0.368 | 1.078 | 524,576 | 755,008 | 524,576 |
| NVIDIA | Ink | 0.247 | 0.498 | 524,576 | 628,288 | 524,576 |
| NVIDIA | Tail | 0.360 | 0.389 | 524,576 | 1,573,184 | 524,576 |
| NVIDIA | Mix | 0.260 | 1.100 | 524,576 | 690,496 | 524,576 |
| NVIDIA | Full | 1.343 | 1.541 | 524,576 | 6,816,064 | 524,576 |
| Intel | Fireflies | 0.213 | 0.764 | 524,816 | 528,960 | 524,568 |
| Intel | Islands | 0.387 | 4.387 | 524,568 | 755,008 | 524,568 |
| Intel | Ink | 0.243 | 0.931 | 524,568 | 628,288 | 524,568 |
| Intel | Tail | 0.369 | 0.720 | 524,568 | 1,573,180 | 524,568 |
| Intel | Mix | 0.263 | 1.958 | 524,568 | 690,496 | 524,568 |
| Intel | Full | 1.270 | 34.891 | 524,568 | 6,816,064 | 524,568 |

The complete GPU path includes submission, readback and the CPU check.
Keep CPU only selected when it meets the visual goal. No stock emitter,
terrain generator or gameplay system switches to compute.

## Upload and retirement

The first Full run used a buffer mapped on creation with only COPY_SRC.
On both devices, wgpu allocated a second copy of the whole upload. Adding
MAP_WRITE lets the host fill the staging buffer directly. The render
request also shares the immutable CPU checkpoint instead of cloning its
payload when it enters the mailbox.

The first three numeric columns compare live bytes above idle for Full.
The last three show the size in MiB of wgpu's allocation pools across
the entire six-case run after the change. The pools include free space
for reuse and other device allocations.

| Device | Old live | New live | Saved | Pool before | Largest pool | Pool after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| NVIDIA | 7,340,064 | 6,291,488 | 1,048,576 | 192 | 256 | 256 |
| Intel | 7,340,072 | 6,291,496 | 1,048,576 | 64 | 64 | 64 |

The test checks that all live allocations retire and that the largest
graph no longer incurs another full upload. It makes no promise that
wgpu will give memory back to the OS at the same time.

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

## Save and export checks

Use temporary copies for compatibility testing. Create each trail
puzzle, save the folder and export a single file. Record hashes of
`project.blockloom`, all `.blockscene` files and the exported file.
Open an ordinary project in a pre-graph shell. Try `open-project` on
the new folder, then Stop, Save and Export. Repeat with
`import-project` on the single file. Check which document the shell
still has open and compare the original hashes. In a separate copy,
remove the simulation in the current editor, save, then try both paths
in the older shell again.

The pre-graph Linux shell with SHA-256
`843c0253e446c985c116ac2101d294c680e1965d594f7c3b498f2b859ce6d005`
refused all six reads. It retained the ordinary document through Stop,
Save and Export. The graph files were unchanged. The copies with the
graph removed opened with 22, 24 and 28 actors. This checks a particular
older reader. Back up a project before trying another one.

## Desktop exports

On the same Linux machine we exported all three samples with the
optimized player matching the Rust sources in `a303cc82`, without HDR
or compiled blocks.
We also exported a copy of Island hopper set to hide without GPU
compute. The four version 9 game packs matched the graph and revision
from `check-simulation`. The archives passed their CRC checks and the
Linux player in each folder matched the build byte for byte (SHA-256
`948c3431815be3aeacfae720dee92aa6fabb1bf0ae9ff1707e5414e3b95a346f`).
The player used the plugins feature. The tests did not use a system
installation or the full distribution profile.

The hardware runs and these desktop exports predate the extra check of
the queued reply's ticket at consumption in `a00e7fdc`. The native CI
run for that commit passed the regression that puts an old reply in a
current slot. The browser and Android runs below used that commit.

The headless **Complete the trail** tests finished in 74, 83 and 110
fixed ticks respectively. Players that reported pack versions 5 and 6
refused all four version 9 packs without modifying them. Both older
players and the new one finished the ordinary version 1 Ink control in
83 ticks. The new player accepted a move of a node on the canvas. It
refused twelve invalid copies, including changed policy or divisor,
a stripped graph, stale headers, a same-step cycle, 33 nodes and a
source field on an operator.

On a private X display, the RTX 5080 rendered the exports at 960 x 720.
All three puzzles reached the completion message with WASD, then reset
with R. Each run reported a checked answer in two updates. The complete
island screenshot matched the forced CPU run exactly. A GPU-only copy
matched it too. With GPU disabled, that copy matched the globally
disabled image. Disabling the island effect changed 164,930 pixels.

We also mixed 25% Terrain into Ink in the editor. The resulting graph
displays node 4 and retains node 3, reading 41,472 bytes per step. After
reopening it, we finished the puzzle in Play. The Run log reported
`56e279ba25b0` on GPU. Changing the weight to 70% and pressing Play
again produced `1d33b2b51bc7`. Disabling GPU produced `4efb3fcb5756`
on CPU. Undoing both edits, saving and playing restored `56e279ba25b0`
and the GPU path.

The desktop checker also ran this blend in the Linux export. One trial
produced 89 checked GPU steps with a median request latency of 55.432 ms,
130 steps with CPU forced and no publication with the effect disabled.

### Player timing

Each timing entry is the median of three trials' p50 / p95 / p99 in
milliseconds. Frame time covers five seconds after two seconds of
warm-up. Publication work and request latency include warm-up. Steps
are the individual trial counts. Island hopper has one publication per
run, so all its publication percentiles refer to the same step.

| Game | Mode | Frame | Publish work | Request to publish | Steps |
| --- | --- | ---: | ---: | ---: | ---: |
| Firefly trail | GPU | 26.086 / 29.441 / 30.931 | 0.082 / 0.097 / 0.127 | 51.989 / 58.576 / 82.545 | 90, 85, 90 |
| Firefly trail | CPU | 27.006 / 29.855 / 31.904 | 0.084 / 0.109 / 0.147 | - | 132, 132, 126 |
| Ink drift | GPU | 26.196 / 29.923 / 31.713 | 0.058 / 0.067 / 0.284 | 53.487 / 77.825 / 81.480 | 87, 89, 89 |
| Ink drift | CPU | 26.302 / 30.484 / 32.804 | 0.055 / 0.062 / 0.067 | - | 134, 134, 132 |
| Island hopper | GPU | 25.487 / 28.108 / 30.013 | 0.480 / 0.480 / 0.480 | 65.349 / 65.349 / 65.349 | 1, 1, 1 |
| Island hopper | CPU | 26.083 / 28.659 / 29.423 | 0.414 / 0.414 / 0.414 | - | 1, 1, 1 |
| Control | None | 26.036 / 29.138 / 31.546 | - | - | - |

These runs used an integrated server, uncapped presentation, no per-pass
timers and an idle puzzle. The control was Ink drift with the graph
removed. A separate direct-server Ink run also produced checked GPU
steps. The screen transport, concurrent builds and short trials limit
comparisons. In particular, small kernel times do not predict the
latency of a round trip through the renderer. Use the CPU when visual
cadence matters more than trying the GPU path.

## Browser exports

Stage the player with `just web-player release`. In `blockloom-shell`,
open a sample and run `check-simulation`. Use the first twelve hex
digits of the revision for the graph under test. Export to an empty
directory with `build-game path="build" target=wasm32-unknown-unknown fast=false hdr=false`.
For a streamed copy use another directory and add `streamScenes=true`.
This example uses the unedited Ink drift.

```sh
page="build/Ink drift (Web)/Ink drift.html"
just web-smoke "$page" --scripts 0 --simulation cpu --revision cde868147ae8 --trail ddsaaasdd
just web-smoke "$page" --scripts 0 --simulation cpu --revision cde868147ae8 --trail ddsaaasdd --no-worker
```

The smoke test checks which world runs the game, reads the drawing
world's policy from the console and follows the player through the
positions reported by `game_actors()`. Each pad must be visited once,
then R must return to the starting position. Use `wdssaaww` for Firefly
trail and `waassddddwwa` for Island hopper. Disable CPU fallback in a
copy with GPU enabled and use `--simulation hide` without a revision.
A hidden effect publishes no frame.

Use `--hosted` with the streamed export. Playwright fulfills requests
for the local page, manifest and packs under a localhost origin without
uploading them or opening a server. `--no-worker` removes worker support
before the page starts, exercising the player's direct mode.

The release Web player from `a00e7fdc` ran in headless Chrome for
Testing 158.0.8127.18 with software Vulkan. We unpacked each export and
checked its version 9 recipe and revision against the editor. The Wasm
matched the staged player byte for byte (SHA-256
`34d807362b109c88cb5f3a5c5d5a94035f8dd223bee46186260cc398abba2af3`).
The streamed manifest's player and opening packs matched their sizes
and SHA-256 names.

| Export | Revision | Drawing world | Steps before reset |
| --- | --- | --- | ---: |
| Firefly trail | `e0feebc521bf` | CPU | 8 |
| Ink drift | `cde868147ae8` | CPU | 9 |
| Island hopper | `867b2f10e82a` | CPU | 12 |
| Ink with 25% terrain | `56e279ba25b0` | CPU | 9 |
| Island hopper without CPU fallback | `43012be347b4` | Hidden | 12 |
| Ink drift, streamed | `cde868147ae8` | CPU | 9 |

All six exports passed in both modes, including 118 moves and twelve
resets. This checks fallback while WebGPU draws the game. No graph
dispatch ran on a browser GPU. The browser test verifies movement
through actor positions. Pixel comparisons ran on native Vulkan.

## Android fallback

Use `just android-runtime-check /path/to/ndk` to check the offline and
multiplayer libraries for ARM64 and x86_64 and the ARM64 Meta Room
plugin. All five checks passed locally with NDK 27.3.13750724 and Rust
warnings treated as errors. This step does not launch the game.

With the standard Android tools set up, build an x86_64 APK of a sample
using `just android-build "path/to/Ink drift" android-dist x86_64-linux-android`.
Use a disposable emulator with a keyboard. Check logcat for
`Simulation cde868147ae8 on CPU fallback` after the world loads. Follow
the route above and press R. For a GPU-only copy check that the
decoration is hidden and the puzzle still works.

For the local run we built the offline x86_64 release library from
`a00e7fdc` with the plugins and XR features. Its SHA-256 was
`61cfe65cb39e5ea7adc693d7d294414f52158c263b64bb6504cde0ca9a33265b`.
The installed SDK had platform 35. We used the core APK assembler with
build tools 35.0.0 and expanded `configChanges="allKnown"` into the
18 flags recognized by that platform in the test manifests. They kept
target SDK 36. We verified each debug signature and compared the library
and version 9 game pack in each APK byte for byte with the inputs.

An isolated Android 15 emulator used software Vulkan (llvmpipe) at
960 x 540. The three samples and the Ink blend logged their CPU
revisions. The GPU-only island copy logged that it hid the effect.
All five reached the completion message with WASD and reset with R.
All five also finished with the on-screen stick and reset button.
We checked the player and every pad at the start, finish and reset.
For Ink drift we also checked them after each of the nine stick moves.
The island start screens with and without the decoration differed at
385,946 pixels. This run covers the emulator fallback. Physical devices,
headsets and distribution packages built with SDK 36 remain untested.

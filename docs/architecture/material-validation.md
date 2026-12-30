# Finite material qualification

This page covers the [finite field](materials.md), the
[Sluice yard](../sluice-yard.md) project and the sealed
[Material Lock](../../plugins/voxel/samples/material-lock/README.md)
adapter. The quantities are for gameplay. A field only predicts the
state at its declared observation times. The
[desktop results](material-measurements.md) include the first-load
comparison across two Linux exports.

## Measurement plan

Use the desktop Linux player and CPU solver on the shared RTX 5080 laptop.
The first tier is eight 16 by 16 by 16 bricks. Reserve 1 ms at p95 and 2 ms
at p99 for incremental field computation, 32 MiB each for transient host
and device data, and 16 MiB of additional checkpoint storage. Use the
general solver on the very same graph as the control. Compare the entire
cut including flags, revisions, first crossing and every transition each
step, outside timing. Exact mismatches, negative amounts and lost inventory
are failures. The numerical controls in matter_oracle use spectral, spatial
and time refinement and RK4, with 2% normalized L1 and one observed step
as the comparison targets. Record the coarse failures too.

For fixed-step tails run ten independently initialized sequences of 2,000
steps each following 100 warmup steps. Use separate seeds, alternate
execution order and keep individual runs. Summarize nearest-rank quantiles
with ranges across runs. Count actual changed cells. A 32 cubed graph has
three undirected positive-axis faces per interior cell. Test dry,
1%, 10%, half and full initial activity, with a layer and scattered
front. Use a large gradient and a rate cap so the test stays active.
Include a cold reload, time the actual checked field and living checkpoint
separately. Count the compiled plan separately from staging. An idle
frame has no GPU field pass.

The second tier targets 2 and 4 ms added compute at p95 and p99,
12 ms p99 combined foreground CPU and simulation and 64 MiB total
staging. Time multiple independent domains for larger stress cases.
Never treat them as joined domains or extrapolate a qualified admission
from short stress runs. Report sampling limits and denied sizes. Treat
short display runs as descriptive, including GPU timestamps and frame
time. Compare the same scene at the same settings. The proposed
interaction limit is one extra frame at p99, measured separately from
throughput.

## Workload and sampling

Use the release player with default desktop features and the Vulkan
adapter named in the report. Pin the single-threaded kernel comparison
to one performance core. Let the OS schedule the player and compositor.
Finish the local builds before taking samples. Keep the laptop on its
ordinary power settings. A shared workstation can still have outliers.

* Run 10 seeds starting at 468. For each kernel, alternate which solver
  goes first on each of 100 warmup and 2,000 timed intervals. Validate
  contents after both clocks stop. Use the same 4,096-cell graph for the
  actor wicking comparison. Require L1 below 2%, matching existence of
  wetting and an onset difference of at most one observed tick.
* For edits, use 10 runs of 20 batches after one warmup batch. Each
  admits 100 of 1,000 requested intervals, tests a zero-work budget,
  issues one batch of control edits per interval and checks against
  the general solver. Reopen after 38 intervals within each batch.
  Measure cumulative service time from admission to each commit,
  excluding validation, reference solves and checkpoint I/O. Measure
  reopens separately. A physical backlog of 100 fixed steps is still
  100 steps even if its CPU cost is small.
* Compare a visible three-cell yard to a yard with 4,096 extra coupled
  stores at 1% or 100% initial activity, and to 32,768 total stores.
  For each larger case force the general solver by adding a condition
  that is always true on one face of the closed background component.
  The pack builder compares both recipes over 2,200 intervals of
  changing foreground inputs. No bindings read the background cells.
* Rotate these seven cases through ten runs on a private display.
  Use 5 seconds warmup and 105 seconds sampled per run at 60 Hz, with a
  50 ms material clock. Require at least 2,000 accepted material steps
  per run. Report the main CPU span including fixed work, fixed-step
  sum per frame, Living call, GPU frame timestamps and frame intervals
  separately. Also record the Linux process CPU clock at each frame.
  Its deltas sum work across the player's threads and can exceed elapsed
  time. Never add the fixed sum to the main span. Check allocator
  peaks in a separate run.
* Alternate V to fill and R to return. The measured packs use a return
  rate of 10,000 to empty the receiving vessel in one material interval.
  The public sample returns 120 per tick. Time the first changed button
  pixel and the first change to the water meter separately with XTest and
  X11 pixel reads. Only a positive amount in the right vessel can tint
  the meter. Apply the gate to this second response. Discard 10 warmup presses and
  issue 2,000 more in each of ten runs per case. Pause 40 to 65 ms after
  each release. Check both directions and require the previous state
  before every press. A lost response fails the run. This measures an
  application response on a virtual display, excluding physical scanout.
* Take nearest ranks within each run. Report the median across runs and
  the full run range. Compare p99 differences within matched runs.
  Use the largest observed per-run value for a conservative gate. Keep
  the 64 and 128 cubed stress results separate. Measure the same seven
  water workloads at each scale with 100 warmup and 2,000 timed
  intervals for each seed. Rotate workload order and alternate sizes.
  The 8 or 64 copies of a 32 cubed field have the same initial
  condition and share one compiled plan and scratch. They share no
  inventory. Compare every cut of each copy with one general reference
  outside timing. Separately, time equally large groups of fast and
  general solves in alternating order. Use 10 seeds with 100 warmup
  and 128 measured intervals each for this paired comparison. Check
  each corresponding pair outside the timers. Report medians only.
  Include the seven water cases on a single 16 cubed brick as well.

An initial Linux export took 40.33 ms to stage its one load, after
earlier runs of 0.49 and 0.45 ms. The longest frame interval in that
run was 59.37 ms. Keep this observation. For diagnosis, repeat the first load
ten times per condition, always starting a new player from the same
actual cold, wet save. Alternate which goes first. Read the entire
private executable before launch in one condition and request
`POSIX_FADV_DONTNEED` on that same file in the other. Neither hint
controls the system's page cache or guarantees residency at transfer
time. Compare stage and readback wall time with Linux thread CPU time,
page faults and context switches. Require the same rational replay
checks up to the moving save. These few first loads cannot estimate a
p99. Use the [export commands](../../plugins/voxel/samples/material-lock/README.md#check-a-linux-build)
with `--stage-pairs 10` and a fresh folder on the same disk as the game.

## Numerical checks

The local comparisons below use the Rust player library. Every interval
is an observation. The closed four-cell tests use the cosine modes of
the discrete no-flux operator at each observation time. The slab test
uses the analytic average over each cell at each mesh size. Relative L1
is the sum of the absolute inventory errors divided by the initial total.
The limit is 0.02 for this set of tests. Wetting at equality counts.

| Test | Worst relative L1 | First crossing |
| --- | ---: | --- |
| 54 paths, rejected stencil at 0.5 | 0.9142621 | Five occurrence errors despite nonnegative amounts and exact totals |
| One pass at 0.04 | 0.0274313 | Two paths miss by two observations |
| One pass at 0.02 | 0.0132946 | Two paths miss by two observations |
| One pass at 0.01 | 0.0065515 | One path misses by two observations |
| One pass at 0.005 | 0.0032518 | Input [2, 8, 4, 0] wets at 189 instead of 191 |
| Two passes at 0.005 | 0.00161963 | All 16 events within one observation |
| Four passes at 0.005 | 0.00080752 | All 16 events within one observation |
| Eight passes at 0.005 | 0.00040171 | All 16 events within one observation |

The one-pass update is usable as a discrete rule. It fails the event
tolerance as an approximation of those diffusion trajectories. The
refined rows keep the outer step fixed. No intermediate stage fires.
These bounds do not follow from conservation or extend to other inputs.

Slab errors were 0.00041637, 0.00010273 and 0.00002580 at 8, 16 and
32 cells. For the unequal-volume thermal pair, a separate 32-substep
Runge-Kutta integration gives the following comparison. Each interval
includes water transport, heat carried by the water, conduction and a
latent plateau. The reference observes the same outer clock.

| Coefficient per thousand | Water error | Heat error | First wet tick, actual / reference | First hot tick, actual / reference |
| ---: | ---: | ---: | ---: | ---: |
| 40 | 0.0060263 | 0.0141022 | 21 / 22 | 7 / 7 |
| 20 | 0.0029773 | 0.0068964 | 43 / 43 | 13 / 13 |
| 10 | 0.0014793 | 0.0033510 | 86 / 86 | 25 / 25 |
| 5 | 0.0007361 | 0.0015547 | 172 / 172 | 50 / 50 |

The small field tape reloads a file before ticks 36, 65, 84, 88 and
141. With the specified inputs the bank first gets wet and fails on 36,
heats on 65, dries and recovers on 84 and cools on 88. The test checks
the four lists of per-store heat and water, sender budgets and the flags.
The total at tick 141 is 10,000 drops in the left vessel with 589 heat
tokens remaining after 2,000 supplied and 1,411 removed. The game
examples have separate input timing.

A second check uses 512 five-store networks, 80 intervals each, and
reconstructs the retained inventories and incoming parcels with signed
128-bit arithmetic. It observed 17,785 flag changes, 33,103 proposals
limited by free space or available stock and 3,584 serialized reopens.
It checks each store, both bearing stacks, first wetting, enabled inlets,
last changes, ordered events, source, sink and topology at every step.
These in-memory reopens test serialized state. The editor and game
checks below exercise the separate file and writer paths.

The existing actor reservoir can end at 160 from 100 with 60 supplied.
The corresponding closed pair ends at 75 and 25. In a native VOXEL
world with infinite source creation off, the original source remains
at ID 20 and two neighbors acquire levels 21 and 22. A closed carved
pocket transfers from [28, 0] to [14, 14]. None of these cases uses a
level as a finite inventory.

## Reproduce the native checks

Use a fresh project library. Keep the patched dependencies, editor,
runtime and shell at the same revision. The display tests here use a
private X server or KWin virtual display. The editor test needs Xvfb,
xdotool, AT-SPI and Python's accessibility bindings.

```sh
just prepare-patched-deps
export BLOCKLOOM_DATA_DIR="$(mktemp -d)"
out="$(mktemp -d)"
cargo build --locked -p blockloom -p blockloom-runtime -p blockloom-app
cargo test --locked -p blockloom-core --test matter_boundaries --test matter_oracle \
  --test living_materials --test material_multiplayer --test sluice_yard \
  --test living --test cohort --test multiplayer --no-fail-fast -- --nocapture
cargo test --locked -p blockloom-voxel --lib
cargo test --locked -p blockloom-voxel --test voxel -- \
  the_package_schema_is_valid_and_its_blocks_resolve material_tank_block_requires_native_mass_support
cargo test --locked -p blockloom-runtime --lib -- plugins::voxel_tests::lan:: living:: cohort:: moisture \
  material voxel_integration_tests:: portal:: simulation::tests::ordinary_curtain \
  simulation::tests::doorways3::view profile:: --nocapture
cargo test --locked -p blockloom-runtime --lib \
  minified_tiles_and_inserts_average_the_checker_on_both_materials -- --ignored
cargo test --locked -p blockloom-runtime --lib \
  the_3d_template_keeps_the_crate_and_both_paddles_in_a_four_by_three_view -- --ignored
cargo test --locked -p blockloom-app --lib -- layout::
cargo test --locked -p blockloom-app --test layout
cargo test --locked -p blockloom-app --test matter_editor
cargo test --locked -p blockloom-core --lib -- pack:: living:: matter:: material_flow:: layout::
cargo test --locked -p blockloom-core --test history_cost
cargo test --locked -p blockloom-plugin-api -p blockloom-plugin-host --lib -- mesh
cargo test --locked -p blockloom -p blockloom-hub --no-fail-fast
BLOCKLOOM_TEST_PLAY=1 python3 -B blockloom-gpui/tests/finite_materials.py \
  target/debug/blockloom --out "$out/editor"
python3 -B scripts/check-sluice-yard.py
python3 -B scripts/corpus.py --shell "$PWD/target/debug/blockloom-shell"
python3 -B scripts/smoke.py --shell "$PWD/target/debug/blockloom-shell" \
  playground-3d blocks living ways lan
```

The eight original game exports ran to tick 240 with unchanged baselines.
The largest drift was 0.00783 world units in the 2D playground against
the existing 0.01 tolerance. The seven other games reported 0.00000.
All five shell workflows above passed. The last one used a private
loopback client. Other workspace tests fall outside this regression pass.

Follow the two sample links above for headless Play, negative copies,
ordinary Play, standalone export and recovery. Keep the exported
runtime together with its game directory.

## Editor and sample results

In the ordinary editor a new three-cell recipe survived undo, redo,
project save and a second process. Preview created no world. The live
field first wetted the bank at tick 28. At tick 31 the saved water was
6,280 / 3,130 / 590 with 1,550 heat in the bank. The second Play first
reported tick 33 and saved at 37 with 5,560 / 3,706 / 734 and 1,850 heat.
Changing bank capacity from 2,500 to 2,400 refused the old world and
preserved its file bytes.

The separate Sluice yard route completed in 554 physics ticks. All
twelve changes in the negative test stopped the challenge at the named
milestone. Raising the plot under the weight changed its height.
Cutting a hole or turning off the support let the weight fall. Removing
either grid stopped Play before tick one.

Material Lock used the sealed VOXEL package 0.10.1 with manifest hash
`f596d2155530afd154c0fdb42a726202ab6d2d5d7de50be72cbec73b6a23eb54`.
Its headless route completed at physics tick 499 and all 17 altered
projects failed at the intended checks, including the light ballast
and extra support controls. A clean profile opened a copy of the
linked project in the editor, used F5 to play, saved with K and
reopened in a second editor process. Field ticks below count accepted
50 ms intervals. Heat is the sum over every store.

| Editor observation | Tick | Left | Right | Bank | Apron | Cistern | Heat |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Cold, wet and open | 141 | 4,259 | 4,253 | 858 | 630 | 0 | 0 |
| Reopened, early load denied | 208 | 4,259 | 4,253 | 858 | 630 | 0 | 0 |
| Loaded | 298 | 2,933 | 2,862 | 542 | 463 | 3,200 | 2,500 |
| Landed | 394 | 2,897 | 2,891 | 571 | 441 | 3,200 | 322 |

The lintel bore no water. An independent rational replay from tick 141
recorded the hot edge at 249, the only load at 282 and cooling below
the phase threshold at 336. The last 322 heat tokens were in the right
vessel after 2,900 supplied and 2,578 removed. Mutating the water split,
heat split, transition stamp or accepted command order failed replay.
Input and save times can vary across interactive runs.

## Measure the desktop player

The reference machine runs CachyOS Linux 7.4.0-3 on an Intel Core Ultra
9 275HX. The Vulkan adapter is an NVIDIA GeForce RTX 5080 Laptop GPU,
driver 620.85.02, 16,303 MiB reported by nvidia-smi. The compiler is
rustc 1.100.0 (0ef1bc386), LLVM 23.1.5 for x86_64-unknown-linux-gnu.
Use the ordinary release profile and default desktop features. There is
no GPU solver or material readback buffer in this profile. GPU times
cover actual rendering of the game. The headless provider and actor
tests do not provide pixel or scanout timings.

From the same checkout and shell, use a fresh output folder. Finish
the builds before measuring. Change CPU 5 to a suitable performance
core on other machines. The reference used the existing intel_pstate
powersave governor. The display scripts need KWin, Xwayland, a DBus
session launcher, python-xlib and GPU timestamp support. Keep other
local compiles and benchmarks off the same machine during these runs.

```sh
export CARGO_PROFILE_RELEASE_INCREMENTAL=false
cargo build --release --locked -p blockloom-core --example material_bench \
  --example material_memory --example cohort_trace
cargo build --release --locked -p blockloom-runtime --bin blockloom-runtime
cargo test --release --locked -p blockloom-runtime --lib --no-run
bin="${CARGO_TARGET_DIR:-target}/release"
out="$(mktemp -d)"
taskset -c 5 "$bin/examples/material_memory" > "$out/heap.jsonl"
taskset -c 5 "$bin/examples/material_bench" 10 2000 > "$out/kernel.jsonl"
taskset -c 5 "$bin/examples/material_bench" edits 10 20 > "$out/edits.jsonl"
taskset -c 5 "$bin/examples/material_bench" stress 10 2000 > "$out/stress.jsonl"
taskset -c 5 "$bin/examples/material_bench" paired 10 128 > "$out/paired.jsonl"
python3 -B scripts/summarize-materials.py solver "$out/kernel.jsonl" \
  "$out/edits.jsonl" "$out/stress.jsonl" "$out/heap.jsonl" "$out/paired.jsonl" > "$out/solver.json"
cargo test --release --locked -p blockloom-runtime --lib -- \
  native_voxel_publication_age --ignored --nocapture --test-threads=1
cargo test --release --locked -p blockloom-runtime --lib -- \
  native_carried_cycles --ignored --nocapture --test-threads=1
export WGPU_BACKEND=vulkan WGPU_ADAPTER_NAME=NVIDIA
python3 -B scripts/profile-materials.py "$bin" "$out/memory" \
  --runs 1 --warmup 3 --seconds 12 --memory --adapter 'RTX 5080'
python3 -B scripts/profile-materials.py "$bin" "$out/player" \
  --runs 10 --warmup 5 --seconds 105 --adapter 'RTX 5080' --reuse-packs "$out/memory"
python3 -B scripts/material-input.py "$bin/blockloom-runtime" \
  "$out/player/packs" "$out/presses" --runs 10 --count 2000 --adapter 'RTX 5080'
python3 -B scripts/summarize-materials.py display "$out/player" \
  "$out/presses" "$out/memory" > "$out/display.json"
just prune-target
```

Use the same pack files for allocation, timing and interaction. Building
the yard again assigns new project IDs. The summary requires matching
digests. The display scripts accept `--resume` with the same command, output
directory, binaries, game packs and measurement scripts. Only a
complete ordered prefix of runs can be continued. Each repetition
starts a new player. The profiler reads the Linux process high water
mark and samples device residency about once a second. A separate
short run samples graphics allocator counters. Resident memory includes
the rest of the process. A sampled maximum can miss a transient peak.
The independent Rust heap measurement tracks allocations by phase
without adding counters to the timed kernels.

The motion check uses a headless native host at 50 Hz. Start ten
separate worlds and delay assembly by 7 to 16 updates. Admit the
waiting parcel, then alternate intake and discharge every one, two
or five accepted intervals. Discard 100 warmup steps and time the
next 2,000 calls to `App::update` per world. These spans include
physics and plugin work. Outside timing, check each field cut with
the general solver, read installed mass and verify the stored amount,
sequence and direction totals. End each trial with a disk save and
reopen. There is no display or input measurement in this test.

## Moving load and terrain results

At 50 Hz all ten trials matched at every interval. Each world admitted
525,000 drops and gave back 525,000, including warmup. Each drop in this
test weighs 1 kg. The longest wait held 18 intervals, including two
updates to install the lift. The largest absolute installed mass error
was 0.000977 kg. All ten reopens retained the last receipt without
discharging twice.

| Headless update | Median across runs | Run range |
| --- | ---: | ---: |
| p50 | 0.632 ms | 0.610 to 0.660 |
| p95 | 0.691 ms | 0.668 to 0.716 |
| p99 | 0.813 ms | 0.778 to 0.844 |

The rotating-body tests reconstruct linear momentum, angular momentum
about two origins and kinetic energy from mass samples. A 4,800 kg
intake on a 16,000 kg beam delivered 91,200 J and dissipated 53,161.832 J.
The remaining energy discrepancy was 0.012 J. At the split, discrepancies
were 0.149 kg m/s, 2.434 and 0.163 kg m²/s or less, and 0.407 J or
less. A tilted observer with a velocity offset of (2.25, -3, 1.75) m/s
changed the boundary work. Its shift agreed with the change computed
from transferred momentum and mass to within 0.1 J. The largest port
position error was 0.00000876 m. In the floor case the later support
impulse was 24,770.197 N s against a momentum change of 24,770.195 N s.
It belongs to contact solving, outside the intake receipt.

In a separate fulcrum test the dry tip stayed level over 65 steps.
An extra 32,000 kg shifted the local center 2.333 m. The four contact
witnesses stayed on the support and the loaded tip dropped 3.122 m.
These are single-precision rigid body checks. Only the field inventory
and receipt counts use exact integer comparisons.

The headless terrain comparison moves the same cube across a seam 128
times after eight warmup moves, in each arm. Both arms must install
the final mesh and collider. Times below are median wall time to
installation, then median wall and process CPU over equal four-update
windows. These short runs describe publication age and cost only.

| World and operation | Fixed ticks to install | To install, ms | Four updates, ms | CPU, ms |
| --- | ---: | ---: | ---: | ---: |
| Resident edit batch | 2 | 0.806 | 1.249 | 1.711 |
| Resident transition | 1 | 0.632 | 1.289 | 1.719 |
| Streamed edit batch | 3 | 1.008 | 1.222 | 1.712 |
| Streamed transition | 1 | 0.591 | 1.263 | 1.705 |

Both arms queued at most 3,128 bytes of vertex and index data. The edit
batch peaked at two pending colliders. The transition installed in the
next solve with no collider left pending. The tests retried 256
duplicates, rejected 256 stale publications and separately refused
128 occupied and 128 stale moves. The streamed case uses resident
neighbors. It does not qualify streamed shared saves or unloaded writes.

## Multiplayer scope and checks

Ordinary multiplayer uses the server. In the native LAN test a
retried input at 135 leaves six receipts, 4,650 / 4,644 / 706 drops
and a raised parcel. Rejoining and returning the water leaves ten
receipts, all 10,000 drops in the left tank and a lowered parcel. A
guest runs no second field. There is no rollback for this project.

The linked VOXEL loopback test has an early and a late guest. Each
player runs on its own simulation thread because the engine publishes
its installed collider receipts there. The guests follow the bank
from palette IDs [2, 0] to [0, 3]. Each has a kinematic copy of the
settled dynamic body within 2 cm of the host. Neither has a local tank
or Living world. The probe checks the error and the host-only reason
for ten denied changes across two sessions.

The host saved with 7,500 drops on the ground and 2,500 on the body,
10,805 and 1,540 heat tokens, and an installed mass of 18,500 kg.
A fresh host opened the disk copy. Both guests rejoined and saw the
bank return to [2, 0]. The host kept the same fifth intake receipt
and mass. This test uses the ordinary LAN transport in one process.
It checks the settled pose, without a bound on network transit time.
Running multiple players on one simulation thread is unsupported.

The separate [arena](../multiplayer-arenas.md#pump-the-sluice) profile
uses a closed two-store pump with one drop per interval. The core
test compares 2,500 accepted ticks at each of four thresholds in
Confirmed and Rollback, 20,000 total. It checks first wetting, mask
changes, both stores, ordered effects, duplicate commands, refused
writes, corrections and restoration. A later baseline that erases a
known wetting must fail even when its sequence and effect totals agree.

A separate return test uses two hosts that each accept the same two
rightward moves. The second move occurs on tick 8 or 9. The positions
then agree but the deposits differ. After both tanks reach their limits
the first wetting still differs. Before the rejoin check, a client at
tick 8 accepted the other history at tick 9. In both profiles it now
rejects that change and four more delayed histories through tick 500.
All ten matching continuations pass. This last change was retested
in the release core suite, including the separate timing case. The
transport and windowed runs below predate the stricter rejoin check.

Three loopback passes with impairment set to 50 ms and 5% loss
produced different accepted histories. Each client received each
effect once, matched its host at each accepted cut and ended with
36 drops in the supply. All six final checkpoints reopened identically.

| Mode | First wet ticks | First dry ticks | Reopen ticks | Largest input depth | Peak stream bytes |
| --- | --- | --- | --- | ---: | ---: |
| Confirmed | 36, 30, 31 | 110, 111, 112 | 182, 177, 178 | 23 | 1,446 |
| Rollback | 31, 30, 31 | 108, 107, 113 | 182, 177, 179 | 29 | 2,574 |

The wet restart matrix uses both profiles, round-trip settings of
0, 50, 100 and 200 ms and loss settings of 0, 2, 5 and 10 percent.
Both directions use the transport's impairment function with duplication
at half the loss rate and up to 20 ms of jitter for nonzero delay.
After both guests see the first wet effect, the test closes both
connections and the writing host. It reopens the wet checkpoint,
reconnects both players and walks off the pad. The expected water,
direction changes, threshold ticks and effects are derived directly
from the previous accepted position on every tick.

All 32 matches restored the exact wet cut, delivered one wet and one
dry effect per client across both sessions and reopened again with
36 drops in the supply. Each row spans 16 runs.

| Mode | Wet tick | Restart tick | Dry tick | Last tick | Largest input depth | Peak stream bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Confirmed | 27 to 56 | 27 to 73 | 34 to 107 | 175 to 201 | 72 | 510 |
| Rollback | 27 to 44 | 27 to 71 | 34 to 105 | 175 to 196 | 97 | 280 |

Separately the original arena passed its 32-match impairment matrix.
The two independent-process matches reached ticks 340 and 318 with
six ordered effects each. The wet restart matrix uses real loopback
connections in one process and a clean host shutdown. The exported
game check covers interruption on the server-authoritative path.

| Separate windowed runs | Confirmed | Rollback |
| --- | ---: | ---: |
| Closed and reopened at tick | 364 | 358 |
| Team win at tick | 556 | 549 |
| Short suspension, ticks | 75 | 76 |
| Long suspension, ticks | 122 | 123 |
| Wet after reconnection at tick | 430 | 433 |
| All 36 drops returned at tick | 493 | 496 |

The suspension runs use fresh hosts after the win. The first suspension
kept the lease. The second renewed it without a second wet effect. The
independent checker examined 147 and 150 receipts respectively after
the final persisted baseline. In a separate release pass over 1,000
corrections of depth 120, median local prediction time was 28.56 us
with instant pads and 44.18 us with the 18-tick pump. This only times
correction and prediction in memory.

On this Linux machine the debug and release builds agreed on inputs,
state bodies and ordered effects over 20 runs of 600 ticks for each
profile and arena. The sluice traces included four wet or dry effects.
The artifact hashes in their receipts differ, as intended. This is
neither cross-platform evidence nor a rollback claim for Rapier,
Living worlds, editable terrain or open plugin inventories.

```sh
cargo build --locked -p blockloom-core --example cohort_trace
python3 -B scripts/compare-cohorts.py target/debug/examples/cohort_trace \
  --also "$bin/examples/cohort_trace" --output "$out/traces"
cargo test --locked --release -p blockloom-core --test cohort \
  qualification::cost_of_one_receipt_and_full_reprediction -- --ignored --nocapture
cargo test --locked -p blockloom-runtime --lib -- cohort::tests::sluice:: \
  --include-ignored --test-threads=1 --nocapture
cargo test --locked --release -p blockloom-runtime --lib -- \
  cohort::tests::gameplay_matrix cohort::tests::processes::independent_players \
  --ignored --test-threads=1 --nocapture
python3 -B scripts/check-arena-admission.py --runtime target/debug/blockloom-runtime \
  --other-runtime "$bin/blockloom-runtime"
python3 -B scripts/smoke-star-ferry.py --sluice --reconnect \
  --screenshots "$out/rollback"
python3 -B scripts/smoke-star-ferry.py --sluice --confirmed --reconnect \
  --screenshots "$out/confirmed"
```

Use separate displays for the local two-player tests. The smoke script
starts its own Xvfb. It holds an inner pad across a save, resumes the
wet state, drains it and checks the win. With `--reconnect` it also
starts a fresh host with two standalone clients, replaces one and
suspends the other across short and long gaps. This exercises local
processes over loopback. It does not measure internet transport.

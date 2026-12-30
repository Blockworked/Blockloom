# Desktop material measurements

Use the [measurement plan and commands](material-validation.md) to repeat
these tests. They cover fictional inventories in desktop play. See the
[numerical controls](material-validation.md#numerical-checks) for the
separate convergence and first-wetting checks.

## Machine

Tests ran on 30 December 2026 on a shared Intel Core Ultra 9 275HX
laptop with 30 GiB of usable RAM. CPU 5 is one of its eight performance
cores. The system used Linux 7.4.0-3-cachyos, rustc 1.100.0
(0ef1bc386), LLVM 23.1.5 and the regular desktop release profile with
incremental compilation off. The Vulkan device was the NVIDIA GeForce
RTX 5080 Laptop GPU with 16,303 MiB and driver 620.85.02. The material
solver runs on the CPU. GPU timing refers to rendering the game.

The measured sources were at `fdb9f3fc`, based on `0d6335c3` including
the continuous physics and arena changes in `c9f36f78`. CPU tests
used performance core 5. The machine reported the performance
platform profile and powersave scaling governor. No frequencies were
locked. The editor and the standalone player use separate executables.

| Binary | SHA-256 |
| --- | --- |
| Desktop player | `df7ad18c21c6cb78a817454e07afc5d586fd4d555c3d0c353ef71f44b6ec858e` |
| Field benchmark and pack builder | `1a0a1cdf5678b176e5fe748db0d19c9ee500769a20bf78f6c1694911d2abc292` |
| Heap measurement | `79a455d172bf6c42af647898cd6ff5b8510673a5d056f1f61e365b624732bbe4` |

## CPU field and numerical controls

Unless noted, times are milliseconds. For each row we took the
nearest-rank percentiles separately in ten runs, then the median.
Brackets give the minimum and maximum across runs. Use the high end
of each bracket for a conservative decision. This keeps samples from
the same run together. These ranges describe the observed variation.
They give no guarantee on other runs.

### Same water, different algorithms

In 20 runs of 2,000 measured steps plus 100 warmup steps, no store
gained or lost a first-wet event compared with ordinary actor wicking.
Relative L1 stayed below 0.02. This comparison uses equal volumes, no
heater, no reservoir, no rate cap in practice and no moving geometry.
The existing floating point flow remains the reference for the actor
feature. Both timings cover the kernel only.

| Initially filled | Worst relative L1 | Largest onset difference | Field p95 | Field p99 | Wicking p95 | Wicking p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1% | 0.000006091 | 1 tick | 0.0323 | 0.0333 [0.0328, 0.0387] | 0.0501 | 0.0525 [0.0511, 0.0536] |
| 100% | 0.0000000581 | 0 ticks | 0.0318 | 0.0329 [0.0328, 0.0342] | 0.0512 | 0.0533 [0.0523, 0.0549] |

### One connected field

The selected and general solvers agreed at every cut in 220 runs of
2,000 measured steps, plus 100 warmups each. The checker compared
the full field, including per-cell water, heat, flags, topology,
onset and current events. It checked totals and capacity separately,
then validated and reopened the last cut. The selected solver had
lower median step cost in every run. The slowest 32³ case at p99 was
the 10% scattered water workload. Every 16³ and 32³ row met the
1 ms p95 and 2 ms p99 **kernel** targets.

The percentage is the initial fraction selected for filling. Changing
is the median cell count with different water or heat in one extra
step at the end. The scattered, layer and column cases have water
alone. Heat adds conduction. Advection raises the initial energy
and the rate cap so water transports appreciable heat. Both thermal
cases include the stationary matrix. All cells are resident.

| Size and initial fill | Changing | p50 | p95 | p99 | General p95 | General p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 16³ scatter 0% | 0 | 0.014 | 0.015 | 0.016 | 0.098 | 0.100 |
| 16³ scatter 1% | 1,294 | 0.047 | 0.050 [0.048, 0.051] | 0.051 [0.049, 0.054] | 0.107 | 0.110 |
| 16³ scatter 10% | 2,888 | 0.081 | 0.083 [0.081, 0.083] | 0.084 [0.082, 0.085] | 0.138 | 0.140 |
| 16³ scatter 50% | 3,863 | 0.044 | 0.045 [0.045, 0.046] | 0.046 [0.045, 0.048] | 0.121 | 0.123 |
| 16³ scatter 100% | 3,674 | 0.031 | 0.032 [0.032, 0.034] | 0.034 [0.034, 0.035] | 0.112 | 0.114 |
| 16³ layer 10% | 2,944 | 0.024 | 0.026 | 0.027 [0.026, 0.028] | 0.105 | 0.108 |
| 16³ columns 10% | 2,944 | 0.028 | 0.031 [0.030, 0.031] | 0.032 [0.031, 0.032] | 0.104 | 0.105 |
| 16³ heat 1% | 1,294 | 0.062 | 0.067 [0.067, 0.069] | 0.068 [0.068, 0.071] | 0.145 | 0.148 |
| 16³ advection 1% | 3,802 | 0.063 | 0.067 [0.066, 0.069] | 0.069 [0.068, 0.110] | 0.160 | 0.163 |
| 16³ heat 100% | 3,674 | 0.044 | 0.045 [0.045, 0.047] | 0.047 [0.046, 0.077] | 0.149 | 0.151 |
| 16³ advection 100% | 3,948 | 0.072 | 0.076 [0.074, 0.084] | 0.077 [0.075, 0.085] | 0.160 | 0.163 |
| 32³ scatter 0% | 0 | 0.132 | 0.137 [0.136, 0.144] | 0.146 [0.139, 0.165] | 0.974 | 1.011 |
| 32³ scatter 1% | 9,465 | 0.385 | 0.433 [0.427, 0.443] | 0.448 [0.438, 0.458] | 1.050 | 1.109 |
| 32³ scatter 10% | 22,876 | 0.674 | 0.688 [0.678, 0.695] | 0.703 [0.689, 0.726] | 1.298 | 1.397 |
| 32³ scatter 50% | 30,702 | 0.379 | 0.398 [0.390, 0.412] | 0.415 [0.403, 0.430] | 1.181 | 1.257 |
| 32³ scatter 100% | 28,851 | 0.289 | 0.299 [0.296, 0.309] | 0.313 [0.305, 0.342] | 1.094 | 1.152 |
| 32³ layer 10% | 15,060 | 0.172 | 0.193 [0.191, 0.206] | 0.202 [0.195, 0.239] | 1.001 | 1.057 |
| 32³ columns 10% | 15,060 | 0.198 | 0.222 [0.219, 0.231] | 0.235 [0.229, 0.252] | 1.014 | 1.073 |
| 32³ heat 1% | 16,112 | 0.531 | 0.574 [0.567, 0.581] | 0.584 [0.577, 0.598] | 1.326 | 1.399 |
| 32³ advection 1% | 31,738 | 0.556 | 0.585 [0.568, 0.596] | 0.598 [0.583, 0.630] | 1.479 | 1.539 |
| 32³ heat 100% | 30,604 | 0.389 | 0.404 [0.392, 0.410] | 0.434 [0.412, 0.457] | 1.383 | 1.454 |
| 32³ advection 100% | 30,036 | 0.616 | 0.676 [0.653, 0.693] | 0.684 [0.661, 0.710] | 1.474 | 1.550 |

A field JSON reload with validation took 1.893 [1.827, 2.195] ms for
16³ and 16.667 [16.185, 19.644] ms for 32³ over the 110 final cuts of
each size. The largest 32³ recipe and state used 13,417,011 and
3,292,870 JSON bytes respectively. The largest compiled plan estimate
was 11,072,901 bytes excluding allocator, map node and reference
count overhead.

### Bounded debt and edits

For a separate dense thermal world, 100 of 120 requested intervals
were accepted. The clock held the other 20. The host settled one
interval per call, finished with zero debt, and restored the same
digest. The compressed copy grew by 1,796,120 bytes over the empty
world, under 16 MiB. Making that copy took 19.272 ms. Opening and
rebuilding took 71.287 ms. These are single observations in memory.
They exclude disk access. Scheduling either whole operation in a
foreground frame could miss the frame.

The edit runs used five 16³ bricks, with zero, one or four neighbors
sharing faces with the middle one. They switched 1, 10 or 100 link
valves per accepted interval. A change to many valves at once still
made a single topology revision. These are live changes to the graph,
separate from the [native terrain moves](material-validation.md#moving-load-and-terrain-results).

All 180,000 timed cuts matched the general solver through 6,660,000
valve assignments. All 1,800 timed reopens agreed with the original
world digest. Every run met the first CPU target for a single batch of
commands and one interval. The longest per-run p99 for the whole
command plus interval was 0.596 ms.

| Open neighbors / edits | Commands p99 | Combined p95 | Combined p99 | Batch drain | Reopen | Log KiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 / 1 | 0.014 | 0.432 [0.430, 0.433] | 0.446 [0.444, 0.450] | 42.40 [40.31, 43.13] | 42.30 [41.17, 44.28] | 23.1 |
| 0 / 10 | 0.026 | 0.443 [0.439, 0.445] | 0.458 [0.455, 0.462] | 43.42 [41.43, 51.12] | 42.41 [41.22, 50.06] | 69.7 |
| 0 / 100 | 0.107 | 0.552 [0.549, 0.554] | 0.571 [0.564, 0.575] | 54.19 [50.63, 55.82] | 43.10 [41.61, 45.81] | 544.3 |
| 1 / 1 | 0.012 | 0.460 [0.458, 0.463] | 0.474 [0.469, 0.477] | 45.20 [41.58, 45.93] | 42.58 [41.34, 45.99] | 23.1 |
| 1 / 10 | 0.025 | 0.470 [0.468, 0.479] | 0.485 [0.481, 0.516] | 46.24 [42.69, 49.91] | 42.63 [41.26, 44.71] | 69.7 |
| 1 / 100 | 0.107 | 0.566 [0.564, 0.570] | 0.584 [0.582, 0.588] | 55.73 [52.03, 56.75] | 43.13 [42.17, 51.60] | 544.3 |
| 4 / 1 | 0.015 | 0.468 [0.466, 0.474] | 0.484 [0.480, 0.522] | 46.03 [44.04, 49.50] | 42.80 [41.88, 47.66] | 23.1 |
| 4 / 10 | 0.026 | 0.478 [0.476, 0.481] | 0.493 [0.492, 0.498] | 47.05 [45.19, 47.96] | 42.93 [41.72, 46.22] | 69.7 |
| 4 / 100 | 0.107 | 0.572 [0.570, 0.574] | 0.593 [0.589, 0.596] | 56.35 [54.32, 57.35] | 43.53 [42.52, 51.00] | 544.3 |

Each request for 1,000 intervals admitted 100 and held the remaining
900 outside the clock. Zero budget made no progress. After the budget
returned, the p99 cumulative service time to commit a ready interval
was 46.003 [42.009, 56.171] ms across the 90 runs. Draining all 100
took a median 46.347 ms, up to 57.351 ms. All runs finished with zero
debt. Treat catch-up as work over multiple frames. The first timing
is for the command alone. Drain and reopen show medians and ranges
over 200 measured batches per row. The log column shows the largest
serialized batch at a reopen. The service times sum wall-clock slices
of actual work. They exclude waiting on unavailable dependencies and
the verification and save overhead.

### Independent fields under load

The equivalent count is a convenient size label. The two sets contain
8 or 64 independent 32³ fields. These are respectively 64 and 512
bricks of 16³ cells. Each group reuses one compiled plan and 0.25 MiB
of scratch sequentially. The resident column counts the field states
separately. All 140 runs of 2,000 timed intervals agreed with the
general solver at every cut, with matching final activity counts.
The reference solved one identical field outside the timed group.

The last two columns show a separate alternating comparison with
the same number of fields on both sides. These descriptive medians
cover the first five complete seeds of 128 intervals after 100 warmup
intervals each. They are separate from the ten-seed tail estimates.
A partial sixth seed is excluded. Use all ten seeds for the final
comparison following the [measurement plan](material-validation.md).

| Equivalent count | Changing | p50 | p95 | p99 | Resident MiB | Paired p50 | General p50 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 64³ columns 10% | 120,480 | 1.681 | 1.857 [1.844, 1.924] | 1.978 [1.959, 2.061] | 12.73 | 1.695 [1.667, 1.797] | 8.468 [8.431, 9.385] |
| 64³ layer 10% | 120,480 | 1.524 | 1.701 [1.662, 1.733] | 1.853 [1.788, 1.888] | 12.73 | 1.526 [1.476, 1.666] | 8.328 [8.310, 9.203] |
| 64³ scatter 0% | 0 | 1.161 | 1.281 [1.256, 1.359] | 1.411 [1.360, 1.508] | 12.73 | 1.363 [1.343, 1.384] | 8.210 [8.197, 8.584] |
| 64³ scatter 1% | 75,720 | 3.200 | 3.602 [3.527, 3.627] | 3.708 [3.610, 3.835] | 12.73 | 3.771 [3.671, 4.333] | 8.571 [8.475, 10.242] |
| 64³ scatter 10% | 183,012 | 5.467 | 5.622 [5.573, 5.678] | 5.773 [5.712, 5.968] | 12.73 | 5.468 [5.367, 5.778] | 10.392 [10.335, 11.200] |
| 64³ scatter 50% | 245,612 | 3.168 | 3.346 [3.318, 3.449] | 3.524 [3.459, 3.587] | 12.74 | 3.390 [3.379, 3.453] | 9.836 [9.824, 10.122] |
| 64³ scatter 100% | 230,808 | 2.445 | 2.629 [2.599, 2.674] | 2.787 [2.729, 2.860] | 12.73 | 2.566 [2.548, 2.580] | 9.206 [9.184, 9.235] |
| 128³ columns 10% | 963,840 | 15.055 | 16.176 [16.014, 16.371] | 16.702 [16.505, 17.024] | 101.81 | 14.053 [13.991, 15.252] | 68.943 [68.729, 73.322] |
| 128³ layer 10% | 963,840 | 13.815 | 14.873 [14.793, 15.180] | 15.269 [15.096, 15.527] | 101.81 | 12.683 [12.541, 12.797] | 66.236 [66.076, 67.072] |
| 128³ scatter 0% | 0 | 10.742 | 11.281 [11.203, 11.540] | 11.733 [11.626, 11.906] | 101.81 | 11.204 [11.044, 11.546] | 65.463 [65.175, 67.836] |
| 128³ scatter 1% | 605,760 | 27.082 | 29.988 [29.291, 30.367] | 30.773 [29.710, 30.961] | 101.81 | 30.591 [29.711, 31.938] | 69.732 [67.552, 73.287] |
| 128³ scatter 10% | 1,464,096 | 44.979 | 45.472 [45.250, 45.957] | 46.066 [45.712, 46.820] | 101.82 | 44.114 [43.638, 45.317] | 83.049 [82.917, 86.252] |
| 128³ scatter 50% | 1,964,896 | 27.102 | 27.925 [27.703, 28.198] | 28.414 [28.031, 29.042] | 101.94 | 27.795 [27.743, 29.016] | 78.560 [78.192, 82.979] |
| 128³ scatter 100% | 1,846,464 | 21.562 | 22.155 [21.577, 22.432] | 22.641 [22.070, 23.056] | 101.81 | 21.395 [21.332, 21.458] | 74.771 [74.615, 75.123] |

Only dry, layer and column cases at 64³ met both second-tier CPU
targets across all ten runs. Even 1% scattered missed 2 ms at p95.
The 10% scattered case also missed 4 ms at p99. At 128³ even the dry
case missed both. These independent fields do not qualify a larger
connected grid, an aggregate foreground budget or a multiplayer rate.

## Allocations and recovery

A separate process measured requested live heap bytes relative to the
start of each operation. These are MiB. The world column is the
additional live allocation after constructing a world from an authored
recipe. Save is the compressed size. Parse and rebuild are peak
increments of the two respective phases. Decode includes the parsed
state still live during rebuild. Retained is the restored world.
The last column adds the reusable scratch, calendar and event queue,
a held snapshot and the peak increase over 100 catch-up intervals.
This sum can count shared storage twice.

| Thermal workload | World | Save | Parse | Rebuild | Decode | Retained | Scratch and catch-up |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 16/1 | 2.83 | 0.16 | 3.76 | 2.61 | 4.37 | 3.17 | 0.30 |
| 16/100 | 2.83 | 0.21 | 3.76 | 2.61 | 4.37 | 3.17 | 0.29 |
| 32/1 | 22.93 | 1.29 | 30.05 | 21.28 | 35.34 | 25.39 | 2.40 |
| 32/100 | 22.93 | 1.74 | 30.05 | 21.28 | 35.34 | 25.39 | 2.34 |
| edits | 14.31 | 0.82 | 25.89 | 13.28 | 25.89 | 16.98 | 3.32 |

The dense advection case used 1.625 MiB for the field at creation.
The compiled plan and scratch together retained 11.31 MiB, including
0.75 MiB of scratch. The standalone 100-step loop needed no new heap
storage for that case. The sparse loop peaked 64 KiB above its start.
The busiest edit case retained 1,232 bytes of scheduled work at its
peak. The accepted clock debt itself is a count, with no per-tick
buffer.

For 32³ dense, encoding peaked at an extra 3.50 MiB. The compressed
copy was 1,823,120 bytes, compared with 671 without a field. Loading
that same copy peaked at 31.79 MiB in the parse phase with the input
buffer included. Rebuild used up to 23.02 MiB above the parsed state
with that same input included. Both isolated phases fit the 32 MiB
temporary CPU allowance when the retained world is budgeted separately.
Keeping the parsed state and input in the count gives **37.08 MiB**
at peak during reload. A hard 32 MiB total reload limit would fail.

These samples exclude allocator metadata, stack, the GPU and the old
world kept for comparison. They do not prove a bound for arbitrary
recipes, geometry or simultaneous saves. No global reservation across
independent providers was tested. The paired VOXEL payload has its own
size limit.

## Desktop pilot

One 12-second allocation run after 3 seconds of warmup used a private
960 by 720 Xwayland window, Vulkan, one sample and the direct server.
Each view had 240 accepted intervals and 720 or 721 frames with GPU
timestamps. The table gives medians in ms. Living includes the material
step on the calls when it ran. Main is the whole foreground CPU span per
frame. Fixed work runs within that span, at a different cadence.

| View | Stores | Living | Main | Frame interval | GPU |
| --- | ---: | ---: | ---: | ---: | ---: |
| Yard | 3 | 0.003 | 1.362 | 16.670 | 0.515 |
| Sparse | 4,099 | 0.103 | 1.405 | 16.677 | 0.516 |
| Sparse general | 4,099 | 0.225 | 1.503 | 16.656 | 0.518 |
| Dense | 4,099 | 0.107 | 1.415 | 16.683 | 0.517 |
| Dense general | 4,099 | 0.220 | 1.440 | 16.656 | 0.516 |
| Large | 32,768 | 0.840 | 1.430 | 16.663 | 0.515 |
| Large general | 32,768 | 2.709 | 1.722 | 16.474 | 0.516 |

The player reported sampled graphics allocation peaks of 134.401 to
134.404 MiB across views. The visible geometry is the same in every
arm. No field buffer is sent to the GPU. A separate 25-press pilot
per view recorded a response at the button and at the water meter for
each press. The median meter response ranged from 139.7 to 142.5 ms.
These small samples give no frame or interaction tail qualification.
The full protocol times frames with allocator sampling off and
compares the two responses against matched controls.

## First load after reopening

The [Linux export](../../plugins/voxel/samples/material-lock/README.md#check-a-linux-build)
uses a private KWin virtual display, Vulkan and the RTX 5080. For the
upgrade test the shell rebuilt a copy of the same project. The two
extracted folders differed only in the executable. The game pack was
`8c897a387c16f76e097172278e0f4c57e55aa2b90dfc77e5833091a9c0e71cc0`
by SHA-256. The executable hashes were

* `45ea6ecc12ca912a4a0426f38b9efd0fee863988aecb6b8f83338f14f25ade92`
  for the typed struct serializer
* `ed491fe37d7f75df85598176219dde2567c87981ca7ad4f8e979d71afed6e36f`
  for the scalar writes

Each process started from the same real save and journal. At tick 98
the open bank held 863 drops, the apron 528 and the two vessels 4,332
and 4,277. The lintel and the moving cistern were empty. We preserved
the save, interrupted an unsaved heating session and rejected a load
before heating the bank again. Every timed load had to produce one
accepted 3,200-drop receipt and pass the independent replay through
the moving save.

Each row describes ten new processes. Each pair alternated the order
of two conditions. One read the private player file before launch.
The other requested eviction with Linux file advice. Neither condition
guarantees residency. Values are medians with the minimum and maximum
in brackets, in milliseconds. CPU refers to the simulation thread.
The fault count covers the stage only. The frame column uses the
largest frame interval in each run, which can occur elsewhere.

| Message | File hint | Stage wall | Stage CPU | Major faults | Readback wall | Longest frame |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Struct | Evict | 16.866 [0.644, 40.249] | 0.538 [0.491, 0.676] | 10 | 0.085 [0.076, 0.094] | 33.72 [18.38, 57.83] |
| Struct | Read | 0.438 [0.413, 0.451] | 0.438 [0.414, 0.448] | 0 | 0.081 [0.076, 0.094] | 21.73 [18.13, 24.03] |
| Scalar | Evict | 0.436 [0.432, 0.450] | 0.436 [0.433, 0.441] | 0 | 0.077 [0.075, 0.087] | 25.29 [18.18, 51.50] |
| Scalar | Read | 0.435 [0.398, 0.456] | 0.434 [0.398, 0.451] | 0 | 0.076 [0.067, 0.140] | 19.80 [18.19, 24.48] |

All 40 loads matched the rational replay. In the updated build the
main run restored a cold bank at tick 138, first got hot at 180 and
loaded 32,000 kg at 200. The tick 212 save held 3,013 / 2,770 / 530 /
487 / 0 / 3,200 drops, with 2,250 heat supplied and 300 removed. The
third process kept the same load receipt, cooled at tick 231 and saved
2,897 / 2,891 / 571 / 441 / 0 / 3,200 at tick 265. It reached the gold
marker. This checks recovery from the previous executable and a second
reopen in motion.

In a separate diagnostic, Linux user-mode major fault sampling
identified the first executable's JSON struct serializer for a 64-bit
field at image offset 0x6375700. Three evicted launches faulted there.
Requesting file page 0x6374000 before launch removed the stage fault
in three further trials. These offsets are specific to that binary.
The runtime builds the same message using scalar writes and has no
executable cache policy. The wire test compares both transfer directions
through serialization and deserialization, including a tick above 2⁵³.

Three more evicted launches of the new build each hit two cold code
pages while saving. These samples point at the drop routines for a
vector of JSON values and for a pending load. Both occurred 40 to
50 ms after the first K press, well before an accepted load. Across
these runs the p99 fixed work was 1.017 to 1.199 ms but the largest
fixed sums ranged from 9.11 to 23.95 ms. With just those pages
requested, two of three launches had maxima below 1.34 ms. The third
faulted elsewhere, including grid runs and serialization. This is
evidence of a separate cold-save risk. It cannot identify what held
up every long frame in the earlier test. Neither cold saving nor a
latency bound on first use is qualified.

A fresh three-process run of the updated export interrupted play
after saving at 99, restored the cold bank, crossed hot at 179,
loaded once at 199 and cooled at 230. At tick 263 it held the same
final water split as the upgrade test and 650 heat after 2,250 in
and 1,600 out. The water, heat, crossing and event-order mutations
all failed replay.

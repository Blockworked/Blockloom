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

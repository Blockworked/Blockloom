# Linux playback measurements

Run the [output checks](audio.md#verification) with a matching editor,
runtime and shell. The numbers below come from an Intel Core Ultra 9
275HX running Linux, Rust 1.100 in the release profile, Bevy 0.20.1
and the [pinned audio patches](../patches/README.md#native-audio).
The CPU tests use the engine's own Rapier worlds and generated input.
They exclude the hardware mixer and output latency.

## Positional sound through walls

The player probes every sixth frame. A probe sees one listener, one
occlusion rule and one physics snapshot. Sounds at exactly the same
projected position can share a path during that probe. In 2D the lookup
ignores height off the plane. A different position by even one bit,
a non-finite point or a later probe gets a fresh solve. Each voice
keeps its own gain, easing, timing and lifetime.

The table gives median p95 microseconds over five runs. Each run
alternates which version runs first over 10 warmup pairs and 90
measured pairs. Both versions return the same path goals. Tests also
compare ray hits and bends for tied, rotated and overlapping walls,
including a result truncated at 16 hits. Ray counts cover one probe.

| Positions | Voices | Clear, separate | Clear, reused | Bent, separate | Bent, reused | Bent rays before / after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| One | 1 | 0.121 | 0.122 | 2.085 | 2.134 | 11 / 11 |
| One | 8 | 0.761 | 0.151 | 16.683 | 2.167 | 88 / 11 |
| One | 32 | 2.797 | 0.221 | 66.117 | 2.318 | 352 / 11 |
| One | 128 | 11.678 | 0.543 | 267.496 | 2.687 | 1408 / 11 |
| Distinct | 8 | 0.755 | 0.832 | 16.290 | 16.370 | 88 / 88 |
| Distinct | 32 | 2.853 | 3.512 | 66.571 | 67.720 | 370 / 370 |
| Distinct | 128 | 12.151 | 14.269 | 244.379 | 246.697 | 1474 / 1474 |

A clear route uses one ray per solve. The single-position case needs
no heap allocation for the lookup. Distinct positions cost a little
more even when no voice can share a result. These arrangements measure
the extremes. Enable the `blockloom::occlusion` debug trace to see
positional voice, solve and ray counts in your own scene.

The [mix check](audio.md#follow-the-same-two-machines-across-players)
uses four looping sounds on each of two machines in an open scene.
The trace must show eight voices, two solves and two rays on at least
three probes. After a block stops one machine it must show four voices,
one solve and one ray. The check covers editor Play and the packaged
game in direct and integrated server modes.

## Hearing and admission

For a single [bell](audio-hearing.md), the direct hearing pass checks
the player and 100 listeners in 38 microseconds with an open path or
50 microseconds with a sealed wall at p95. With 500 listeners, the
256-ray budget leaves 244 listeners unevaluated. Those actors get no
message. The same two measurements rise to 168 and 201 microseconds.
Each number is the median of five runs of 100 measured passes after
10 warmups.

A separate simulation holds 128 active voices. It alternates between
zero and 16 pending loads for 30 measured pairs after two warmups.
Each observation is the mean time per step over 100 steps. Across
five runs the median p50 rose from 28.66 to 29.42 microseconds. The
median p95 was 87.85 and 83.19 microseconds respectively. The long
tail varied between runs. These times measure a simulation step,
including queue maintenance. Use the private output monitor to check
for gaps at capacity. Unoptimized builds missed buffers at this load.

## Reproduce the timings

Use the optimized runtime test binary printed by Cargo. Each probe
checks the results before printing the timings.

```sh
cargo test --locked --release -p blockloom-runtime --lib --no-run
for run in 1 2 3 4 5; do
  for probe in sound::paths::probe_cost hearing::tests::hearing_cost sound::tests::pressure::queue_cost; do
    "$release_tests" --ignored --exact "$probe" --nocapture
  done
done
```

[Loop phase](audio-phase.md) covers the continuous render comparison.
[Room echoes](audio-echo.md) covers the extra cost of retaining a tail.

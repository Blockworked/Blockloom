# Keep loops in phase

## Two room tones and a shared hum

Start both room recordings once with **play sound**, loop on and pitch 1.
Use distinct files so **set sound volume** can control them separately.
Play the shared hum once on a third loop. Keep all three running when the
listener turns back. A zero volume preserves the playhead while the voice
stays live. Playing the file again starts another voice.

For a one metre doorway along X, put the centre at X = 0 and set
`p = min(1, max(0, x + 0.5))` inside the opening. Check the width and
height too, so walking alongside the wall leaves the room unchanged.
Use the listener's X relative to the door. Blockloom's trigonometry
blocks take degrees.

| Recording | Volume | At the centre |
| --- | --- | --- |
| Room A | `60 * cos(90 * p)` | 42.43 |
| Room B | `60 * sin(90 * p)` | 42.43 |
| Shared hum | `15` | 15 |

These are starting levels. The two curves preserve average power for
equally loud, unrelated recordings. Two copies of the same hum in phase
add 3.01 dB at the centre. Listen with the other effects running and leave
headroom. A [sound zone](audio-settings.md) can change the room reverb
independently.

Each live loop still costs a voice. The Bevy player allows up to eight
copies per file and 128 voices overall. For a machine that needs direction,
start a positional loop at its actor and retune it there. Use one background
recording for machines that do not need individual direction. A stopped
or stolen ordinary loop starts from the beginning on its next play.

## What the native tests cover

`blockloom-runtime/src/sound/phase.rs` compares two test-only approaches
with resident controls. Neither changes voice limits in a game.

- The room test keeps two regional decoders and one shared hum. The other
  side can arrive 200 ms late. Without a sample, the first room holds for
  400 ms then fades to the hum over 50 ms. The test checks a nearby wall,
  three seconds of hover, fast reversals and a 120 ms update stall. In
  807 crossings over 30 minutes at 0.5, 1 and 3 m/s, the pair matched
  all 86,400,000 frames from the same mix with ten more silent decoders.
- The machine test shares one two-second mono PCM buffer. Up to 256
  logical emitters keep individual start offsets on one audio clock.
  The four selected voices can overlap one retiring voice for a buffer.
  A 0.06 gain margin prevented 119 selection changes in the boundary test.
  The indexed source matched uninterrupted playback at frame 84,000 after
  changing pitch while away, then at frame 36,000 after wrap. Fractional
  wrap and a paused audio clock have separate checks.
- Reducing 24 colocated machines to four lost 15.56 dB in the coherent
  source test. Correct phase cannot replace the missing layers. Keep the
  pool experimental.

### Reproduce the comparisons

Prepare dependencies and run from the Blockloom root.

```sh
just prepare-patched-deps
cargo test --locked -p blockloom-runtime --lib sound::phase::
cargo test --locked --release -p blockloom-runtime --lib sound::phase:: -- --ignored --skip isolated_phase_output --nocapture --test-threads=1
```

The timing comparison alternates the two renderers for 20 runs after
warmup. Each row covers 4,000 buffers of 256 frames at 48 kHz. Values
are p95 microseconds on one Intel Core Ultra 9 275HX running Linux with
optimized Rust 1.100, Bevy 0.20.1 and Rodio 0.22.2. Plan time covers
selection and positioning. Render time covers dry decoding and mixing
into memory. The machine paths are accelerated stress tests. Each travels
out and back in 200 buffers.

| Case | Plan | Bounded render | Resident render | Error power relative to resident |
| --- | ---: | ---: | ---: | ---: |
| Two rooms plus hum vs twelve plus hum | | 12.16 | 50.97 | Identical |
| 2 machines, 4 m | 0.15 | 3.96 | 3.95 | Identical |
| 24 machines, 92 m | 0.78 | 9.16 | 45.96 | -28.68 dB |
| 96 machines, 92 m | 1.04 | 8.93 | 172.46 | -28.23 dB |
| 96 machines, 380 m | 1.28 | 9.03 | 172.26 | -16.31 dB |

### Check native output on Linux

Build the test executable and pass its printed path to the script.

```sh
cargo test --locked -p blockloom-runtime --lib --no-run
python3 scripts/check-audio-output.py --phase /path/to/runtime-test-executable
```

The script uses Bubblewrap, D-Bus, PipeWire, WirePlumber, `pw-cli` and
`pw-record` to capture a private stereo null sink.

A WAV plays on the left. The indexed copy enters on the right at
frame 84,000. The [startup regression](audio-mono.md) shifted the first
stereo span by 256 frames before the Rodio fix. The offline mixer now
matches both channels sample for sample. At the PipeWire monitor the
check allows 64 frames for resampling around the handoff and compares
the next 100,000 stereo frames across a loop boundary. In 20 isolated
Linux captures the indexed loop entered at frame 84,000 every time.
All 20 passed the channel comparison.

This measures a scheduled, dry handoff. Hardware latency, packaged
player and editor behaviour, asynchronous room loading, wet effects,
occlusion and listening tests still need separate qualification.

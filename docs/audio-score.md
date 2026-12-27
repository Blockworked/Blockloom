# Adaptive score on desktop

A scene can start one looping score on Play. The base plays continuously. The
second stem stays at the same position, even while silent. Use this for a
percussion or tension layer that follows the action.

## Authoring

1. Export two aligned, equal-length mono or stereo WAVs from the same timeline.
   Use the same channel count and sample rate (8000 to 192000 Hz). Import both
   under `assets/`. Use uncompressed 8, 16, 24 or 32-bit PCM or normalized
   32-bit float.
2. Open [Project settings](audio-settings.md), then choose **Soundscape**,
   **Adaptive score** and **Add score**. Select the base and layer.
   Choose a constant tempo (20 to 400 BPM) and 1 to 32 quarter notes per bar.
   The loop must cover whole bars, within the nearest source frame. For four
   bars of 4/4 at 120 BPM and 48000 Hz, use 384000 frames.
   Use **Check timing** to verify both files and the loop before playing.
3. Use `set score intensity to` with 0 for the base alone or 100 for both
   stems. Changes begin on a beat and use the score's fade time. Use the
   Music bus to change overall volume.

The same settings can be sent as the `soundscape` argument of
`set-soundscape`. This command replaces the whole scene soundscape, so include
any existing rules you want to keep.

```json
{
  "score": {
    "base": "assets/sounds/base.wav",
    "layer": "assets/sounds/layer.wav",
    "bpm": 120,
    "beats_per_bar": 4,
    "loop_start": 0,
    "loop_end": 384000,
    "fade_ms": 40,
    "intensity": 0.0
  }
}
```

Loop positions count frames starting at zero. The end is exclusive, with
zero meaning the end of the file. The first sound comes from `loop_start`.
`intensity` in the document is a gain from 0 to 1. A fade lasts 0 to 10000 ms.
Each stem has fixed 6 dB of headroom. Both channels use the same envelope.
The score follows Master, Music, ducking and underwater gain. Its dry
stereo mix stays separate from positional effects and individual file controls.

## Timing and lifetime

The runtime checks and decodes both files on a worker before starting a
single Bevy player. Each stem is limited to 4194304 samples including all
channels. The two decoded buffers together use at most 32 MiB. The desktop
exporter runs the same checks before replacing a build. Web and Android
builds require a premixed alternative.

One decoder advances the two stems by exactly one frame together. It rounds
each beat from the start of the loop to avoid accumulating period errors.
The most recent request wins until 5 ms before the next beat. A later request
takes the following beat, preserving the change already due. The runtime
logs the number deferred at debug level. A new fade starts from the current
gain even if a long fade is still in progress.

Before first output the newest request supplies the starting gain. Pausing
freezes the score clock and outputs silence. Requests made while paused
collapse to the latest target. Stopping all sounds with an empty filename
silences the score. Setting intensity again restarts it at the loop start.
A scene rebuild drops the player and its buffers. Recreating the decoder
starts both stems over together, using the latest level. The score never
takes a gameplay voice slot and its two files do not appear as separate
`is playing?` voices.

## Verification

Run `cargo test --locked -p blockloom-core --lib score` for WAV rejection,
fractional beat timing, asset moves and desktop packing. Run
`cargo test --locked -p blockloom-runtime --lib score::` for playback.
The offline test checks 14400000 stereo frames at 48000 Hz against the
expected premix, with 100 intensity changes and 50 deferrals. A separate
Rodio queue test leaves 40 ms between control writes across a beat. The
scheduled layer begins on that beat while a volume write after the gap is
at least 960 frames late. The tests use numeric probes and simulated render
time. Physical device latency, driver recovery and browser suspension remain
unmeasured.

A separate Linux check ran the score source through Bevy AudioPlugin,
Rodio and CPAL into an isolated ALSA file sink. The fixture used 48000 Hz
stereo input, 44100 Hz stereo float output, 120 BPM, a 16-beat loop and
zero fade. The first four changes alternated off and on. Across 20 runs,
the two channels began on the same output frame and all 80 changes crossed
half level at the corresponding base marker. Each of 420 observed markers
was within one output frame of the 22050-frame grid, including after the
loop wrapped. The sink runs without a physical device clock.

The [packaged Linux game check](audio.md#verification) uses compiled
logic and a private PipeWire output. Across two captures of 36 and 38
beat markers, the layer entered on beat 3. Each run also checked a
positional cue and 19200 stereo frames of a baked effect.

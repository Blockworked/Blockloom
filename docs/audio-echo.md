# Finish a recorded room echo

A short switch click can finish before the first reflection reaches the
listener. In **Project settings > Soundscape > Room reverb**, choose a WAV
impulse response, raise the mix above 0.001 and enable **Finish room echo**.
The saved switch is `soundscape.finish_room_echo`. It defaults to false so
existing projects keep their cue timing.

The setting covers one-shot voices in the Bevy player. The sound must play
at normal pitch, with a fixed mono or stereo format at 8 to 192 kHz. At
the end of the file the recorded response must already be active and
the lowpass open. Loops restart as usual. Dry, filtered and simulated rooms
keep their ordinary ending.

The original voice stays live during its echo. It counts toward the file
and project limits and still appears in `is playing?`. The runtime can
steal that voice to start another cue. Stop and emitter removal still cut
playback. A pitch change, a different response, a closed filter or turning
the mix fully down ends the echo on a frame boundary. The wet mix stays at
the value it had when the file ended. A new room never receives the old
room's history.

## Loading the response

The native player reads and decodes the selected rooms on Bevy's I/O pool.
Until a recording arrives, a wet bus uses the simulated room. A dry bus
stays dry. A very short cue may therefore end before its first recording
is ready. Buses using the same path share one result. Leaving a room,
switching projects or restarting Play prevents a late result from taking
over another room.

At most three reads can run at once. A retired read holds its slot until
it finishes. The player caches six paths, including failed reads, and
preserves the currently selected rooms when making space. Restart Play
to retry a repaired file immediately.

Only the first two seconds of samples are needed. A 4 MiB read limit also
bounds metadata before the WAV data, with room for two seconds of stereo
32-bit samples at 192 kHz. If a file has extensive metadata before its
samples, export a plain WAV. The Web player decodes directly from mounted
bytes, while Android can stream a packaged asset.

## Bounds

The decoder feeds silence into the existing convolution for
`1024 + L - 1` frames, where L is the length of the resampled impulse.
The 1024 frames account for one block of processing delay. The player
keeps at most two seconds of the response, so even at 8 kHz the extra
rendered audio lasts under 2.128 seconds. The dry part stays unchanged.

Four slots per world bound concurrent work. A short cue at up to 48 kHz
uses one slot. Larger histories cost one slot per 64 potentially active
spectra, rounded up across channels. That count scales by one for each
48 kHz of source rate, rounded up. A voice that cannot fit ends at the
file boundary. Its playback never waits for another echo to finish.

Voices at the same rate can reuse an active room's transformed data.
Each voice keeps its own input history. A weak reference per response
channel releases the prepared data when the last user drops it. For a
known nonempty source, Bevy can prepare the current room while constructing
the decoder. A later room change can still require preparation on the
audio thread.

## Verification

Run from the Blockloom root after preparing patched dependencies.

```sh
cargo test --locked -p blockloom-runtime --lib sound_fx::
cargo test --locked -p blockloom-runtime --lib sound::impulse::
cargo test --locked --release -p blockloom-runtime --lib recorded_room_cost -- --ignored --nocapture --test-threads=1
```

The first group compares 72 mono and stereo cases to direct convolution,
including impulses and cues on both sides of the FFT boundary. It also
checks an empty loop, format and room changes, resampling, Rodio buffering,
player completion, Stop and slot release. A stream declaring 64 MiB of
8 kHz mono floats consumed less than 80 KiB. A 64 MiB metadata chunk
stopped the decoder at the 4 MiB limit. The loader tests cover shared
reads, switching and resetting during a read, failed files and 100 rapid
changes with all three slots occupied.

A separate Linux Bevy AudioPlugin check sent a 20 ms mono click through
`FxSource`, `AudioSink`, Rodio and CPAL to an isolated ALSA file sink.
The pulse was at frame 881 of 882. Both channels matched the control
padded with 1423 silent frames, within 0.001.

| Setting | Dry pulse | 1024 frames later | 1423 frames later |
| --- | ---: | ---: | ---: |
| Default | 0.75 | 0 | 0 |
| Padded file | 0.75 | 0.749996 | 0.374998 |
| Finish room echo | 0.75 | 0.749996 | 0.374998 |
| Stop during echo, before first tap | 0.75 | 0 | 0 |

The timing fixture runs 30 repetitions per case in an offline Rodio mixer.
It checks every output sample against an independent reference, with all
cues starting together or one every 256 frames. Each run starts with a fresh
400-frame response. The mixer gets independent decoders directly, bypassing
game voice admission. All cases preserved the reference and stayed within
the slot limit.

Here are p99 microseconds per 256-frame batch **after the initial burst**
on an Intel Core Ultra 9 275HX, Linux, Rust 1.100 optimized, Bevy 0.20.1 and
Rodio 0.22.2. A 256-frame period at 44.1 kHz is about 5805 microseconds.

| Simultaneous starts | Dry | File end | Padded file | Finish room echo |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 6 | 7 | 55 | 54 |
| 8 | 31 | 37 | 404 | 206 |
| 32 | 114 | 177 | 1796 | 307 |
| 128 | 545 | 1255 | 7763 | 1442 |

With 128 simultaneous starts, the enabled case took 578 microseconds p99
for decoder setup and 1123 for the first output batch. With staggered
starts the output batches starting a new cue took 120 microseconds p99.
Padding all files extends every voice, while the setting admits up to four
echoes. These timings describe one short response on one machine. The
file sink runs without a device clock. Physical output latency, dropouts,
other platforms and browser preview require separate checks.

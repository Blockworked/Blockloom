# Audio input experiments

## Windmill gate

Study 135 lives in `blockloom-runtime/examples/mic_meter`. Only this example
can start its input worker. The editor, exported players, projects, blocks,
plugins and LAN protocol gain no microphone capability.

```sh
cargo run --locked -p blockloom-runtime --example mic_meter
cargo test --locked -p blockloom-runtime --example mic_meter
```

The default example uses a synthetic signal and disables Bevy audio output.
Hold Space or the bottom gamepad button, or press T to toggle. Each active
tick opens the gate by 1% at 50 ticks per second. Overlapping inputs count
once. Press M and then Enter to try the simulated input. Hold F to simulate
a loud sound. Esc stops the input. R resets the puzzle.

To test the system default input on Linux or Windows, append `-- --device`
to the run command. The probe starts with capture off. M offers access for
this puzzle. Confirm separately with Enter within ten seconds. The status
line shows when the microphone is starting, active or unavailable. C samples
the room for a second and sets the threshold to twice its peak window level.
If the room is too loud, the meter suspends the action until recalibrated or
adjusted. Up and Down change the threshold from 2% to 80%. The button always
works, including during calibration, after denial and with no input device.

The worker asks CPAL for the default format. It supports interleaved integer
and float PCM from 8 to 192 kHz with one to eight channels. The callback
averages channels and measures RMS in 20 ms windows. Two windows above 10%
press the action. Five below 6.3% release it. The 0.63 release ratio follows
the chosen threshold. A single atomic value publishes the latest percentage,
threshold, flags and sequence. The callback never retains sample buffers.
The probe has no sidetone, recording, speech recognition, gain control, echo
cancellation or noise suppression. The device or OS may process the signal.
A loud speaker can also turn the windmill.

A new activation creates a fresh channel. Stop, focus loss, hiding the window,
suspension, completing or leaving the puzzle, a reported stream error or a
change of CPAL device ID revokes the old channel. A five-second start timeout
and 300 ms data timeout handle stalls. The worker also checks for foreground
updates every 250 ms. There is no automatic restart. Some backends identify
the default route only by an alias, so changing the physical source behind
that alias can be invisible. A hardware mute returning zeros looks like
silence. Use Esc to stop capture.

### Evidence and open checks

The injected tests cover seven sample rates, mono, stereo and six channels,
different callback splits, clipping, invalid buffers, rejection, calibration,
stale samples, interrupted holds, lost focus and equivalent button progress.
The study signal pressed in window 3 and released in window 9. The Bevy
window ran on a private Linux Xvfb display with llvmpipe. A sandbox without
sound devices exercised CPAL with ALSA's null input, a missing backend and
a virtual input from a FIFO. The FIFO delivered 20 ms chunks of 44.1 kHz
stereo float PCM into ALSA's file plugin with a null slave. A 1 kHz sine
with peak amplitude 0.5 read 35% and turned the windmill. Silence read 0%.
Stalling the FIFO during a hold timed out the action. Resuming the writer
left the gate at 45% and pressing Space moved it to 61%. After losing focus,
Enter alone left the input off. M and a fresh confirmation restarted it.
The missing backend left the gate playable.

```sh
cargo test --locked --release -p blockloom-runtime --example mic_meter -- --ignored --nocapture measure_control_path
```

Five isolated optimized Rust runs on a Core Ultra 9 275HX measured 10,000
synthetic stereo windows each at 48 kHz. The p95 calculation took about
2.3 microseconds per 960-frame buffer. Reading the result and stepping the
gate took under 0.1 microsecond p95. This excludes the driver, thread handoff,
Bevy scheduling and rendering. No physical microphone was used. Before
exposing a gameplay action, test real permission changes, device swaps,
unplug, speaker bleed, physical input latency and controller fallback on
each target. No web or mobile permissions changed.

### Loom parent experiment

The website checkout keeps the entire browser experiment under
`apps/loom/test-browser`. From `apps/loom`, run
`node --test test-browser/mic-parent.test.js` with Playwright installed.
Set `CHROMIUM` to the browser executable if it is outside `/usr/bin/chromium`.
The tests use a private browser context and in-memory pages. They never
request microphone access or connect to a site backend.

The parent requires a secure top-level page and two trusted clicks within
ten seconds. Only a synthetic stream factory is supplied. A zero-output
AudioWorklet reduces the input to 20 ms readings. The percentage stays
in the parent. The credentialless, scripts-only game frame gets a version
and a single boolean when the combined action changes. Space and the Blow
toggle work before consent and after failure. The fixture advances the
gate in explicit 20 ms steps.

All nine checks passed on Linux with Chromium 159.0.8154.112. Synthetic
windows at six sample rates pressed on window 3 and released on window 9.
The live Web Audio graph read 35% for a 1 kHz sine at 0.5 peak. The
windmill advanced six steps for each six-step hold. Tests injected denial,
late starts and callbacks, stale data, mute, track loss, hidden and blurred
pages, stop, page exit and processor failure. Each interrupted hold released
once. The frame could neither read parent state nor start the meter.

These results cover the test adapter. Browser permission prompts, policy
checks on a deployed origin, hardware processing, speaker bleed and physical
latency remain untested. Loom's public player and standalone Web exports
still have no microphone input.

## Voice forwarding

Study 136 has a separate test-only model. Run
`cargo test --locked -p blockloom-runtime --test voice_policy`.
Three players and a spectator send numbered pulses through a simulated
doorway. The model assumes trusted room membership and position. It checks
room, authenticated connection, seat generation, grant expiry, consent,
push-to-talk, team, distance, door, mutes and blocks before forwarding.
A new policy revision invalidates queued pulses. The test inspects recipients
at egress. Local pan reverses when the listener turns. Hidden speakers and
nonspatial playback stay centered without disclosing a position.

The default tests use no media. For the optional Chromium check, set
`LOOM_TEST_DIR` to the site's `apps/loom` with Playwright installed.

```sh
CHROMIUM=/usr/bin/chromium NODE_PATH="$LOOM_TEST_DIR/node_modules" \
  cargo test --locked -p blockloom-runtime --test voice_policy -- --include-ignored
```

Rust computes the allowed seats for each numbered packet. A private
page uses those routes locally. Its microphone policy forbids capture.
A sandboxed frame cannot access the parent controls. Only a trusted
button or keyboard hold starts the synthetic 48 kHz mono track after
opt-in. Releasing ends it. Losing focus, an expired grant, a track
ending or Stop disarms the control until the next opt-in.

Across five runs, Chromium encoded 36 Opus packets per run. The teammate
received 24. A closed door withheld packets 9 to 16 and a mute withheld
25 to 28. No other seat received a packet. A local decode and stereo
render checked the left, right and centered levels.

No game data or audio leaves the test page. Real voice would require an
independently authenticated media service, trusted capture controls,
moderation and two-device tests for latency, loss and revocation. The
microphone meter never feeds this model.

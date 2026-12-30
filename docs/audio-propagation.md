# Early reflections in a 3D room

Use this experimental desktop profile when a sound should come back from
a particular wall, or a moving screen should change what you hear. Ordinary
projects keep their existing spatial audio. For ambience or a recorded room,
use [Soundscape](audio-settings.md) or [room echoes](audio-echo.md).

## Walk through the parcel hall

From the repository root, choose two new folders. The first is an editable
project. The second holds a native build and ZIP made by the normal exporter.
This example uses a Linux x64 host.

```sh
just prepare-patched-deps
cargo build --locked -p blockloom-runtime --bin blockloom-runtime
cargo run --locked -p blockloom-core --example acoustic_station -- \
  /tmp/hall /tmp/hall-build target/debug/blockloom-runtime
target/debug/blockloom-runtime --test /tmp/hall
hall='/tmp/hall-build/The parcel hall (Linux x64)'
"$hall/The parcel hall"
```

On another desktop, use the launch path printed by the example. To generate
just the editable project, omit the output folder and player arguments.

Use headphones at a comfortable volume. Stand at the start and press R.
The bell rings dry, with a single reflection, then with several paths.
Listen for the tiled wall on the right and the timber to the left. The
short pulse makes separate arrivals easier to hear. Felt drops over the
tile, the bell rings again, then the office shutter shuts before the last
pulse. Watch the signal count. Six cues alert the lamp six times regardless
of how many paths the speakers play.

Walk with WASD, turn with the mouse. Keys 1, 2 and 3 play identical bell
recordings through the three treatments. Key 4 sends a pulse. F raises or
lowers the felt and E moves the shutter. Press L to repeat the bell while
you move. Stand in the office and close the shutter to cut the direct route.
L stops the loop. R stops it and opens both panels before starting a new
comparison. Loops leave the signal counter alone.

## Select sounds and surfaces

Add an optional UTF-8 file at `assets/acoustics.json` in the project. Replace
the example IDs with the exact IDs from the active scene. The desktop player
reads the file at the start of the run. Restart Play after changing it.

```json
{
  "version": 1,
  "scene": "hall-id",
  "sounds": {
    "assets/sounds/click.wav": "Pilot",
    "assets/sounds/chime.wav": "Full"
  },
  "materials": {
    "tile": {"absorption": [0.06, 0.09, 0.12]}
  },
  "surfaces": [
    {"actor": "wall-id", "half": [0.12, 2.5, 6], "material": "tile"},
    {"actor": "shutter-id", "half": [1.8, 1.35, 0.09], "offset": [0, 0, 0]}
  ]
}
```

- Use **play sound at** on the Sfx bus. Choose a mono WAV up to five
  seconds and 2 MiB, sampled at 8 to 96 kHz. Start at pitch 1 in a dry
  room. Use one camera with its default stereo listener. Leave headroom
  for the echoes. Keep a stock copy of a cue to compare.
- Supply the entire acoustic room, including any blockers. A box uses
  positive half extents and an optional centre offset in local metres.
  It follows the actor's translation, rotation and positive scale. Leave
  gaps between boxes for openings. Visual meshes, alpha, render visibility
  and unrelated colliders have no effect on this explicit model.
- Keep the source and listener outside the boxes, at distinct positions.
  Linked 3D doorways in the level disable the profile for that scene.
- Every box stops rays that hit it. Giving the box a material also enables
  reflections off its six faces. The three numbers are absorbed energy fractions
  in low, middle and high bands, each from zero to one. Pressure is scaled
  by the square root of the remaining fraction at each bounce. These are
  approximate bands, with transitions near 860 Hz and 6.85 kHz at 48 kHz.
  The upper transition lowers at low sample rates.
- The file covers one scene, at most 64 KiB, 128 WAV paths, 32 materials,
  32 boxes and 8 reflective boxes. Use coordinates within 8192 metres of
  the origin on each axis. Check references after renaming files or
  replacing actors. Studio treats this as an asset and does not rewrite
  these IDs. There is no new scene or network format.
- A local engine plugin can supply a moving frame. In place of `"actor"`
  use `"member":{"plugin":"p","name":"deck","incarnation":7,"shape_revision":1}`.
  The authored box rides the installed moving collider. The local simulation
  must own that member and publish a matching fixed-step pose. A pending
  replacement, stale revision, missing pose or remote replica cannot qualify
  it. Use `BLOCKLOOM_SERVER=direct` to test an installed member on desktop.
  The integrated server owns its own physics world, so its presentation client
  falls back for member references. The hall uses actor boxes in both modes.
  There is no automatic conversion of voxel cells or graphics meshes.

## How the two settings differ

**Pilot** keeps an immediate direct onset. Only a clear direct segment
and two verified reflection legs allow a tap. The strongest first reflection
arrives after the extra travel distance divided by 343 metres per second.
If the direct segment is blocked, the ordinary path takes over.

**Full** delays the direct sound and each reflection by its whole path
length divided by 343. It keeps up to four reflected arrivals, including
two-bounce routes. Every segment must clear the same set of opaque boxes.
A blocked direct sound can still reach the listener by reflection. A valid
room with no path in this family produces silence. Use ordinary occlusion
if sound should leak through the walls.

Both modes use the game's 45 metre range, the normal direct stereo gains,
and a separate pan for each reflection from listener to last contact.
The sum of reflected peak band gains is capped at 60% of the unattenuated
range reference with the same ear gain. These levels describe the game mix.
A turn changes what reaches each ear. The player rechecks moving geometry
each presentation update. Each solve freezes the poses at that instant.
A route that disappears loses its pending taps. Moving a box more than
one metre in a single update resets delayed history for the room. A jump
of that size by the source or listener resets the affected voice.
Changing the length of a continuing route blends two delay offsets over
2 ms. This does not simulate wave interception between updates, Doppler,
diffraction, transmission, HRTFs or acoustic travel through linked portals.

## Fallback and ownership

Only a local game cue already admitted by normal playback can gain paths.
[Hearing](audio-hearing.md), captions and network delivery stay on their own
rules. A wall does not hide a multiplayer game's ordinary sound effects from
other clients. Leave private audio on its authorized transport. No microphone,
chat stream or new recipient is connected. The renderer can discard pending
samples in its decoder. It cannot recall bytes submitted to an output device.

Eight propagation players may be resident. The ordinary file and voice
limits still apply. Unsupported files, missing geometry at admission,
active reverb or an unavailable slot use ordinary playback. During a cue,
lost geometry uses one immediate panned and muffled path on the existing
cursor. A pitch change or active room effect retires the extra paths for
that occurrence. New cues can use the ordinary room effect. No second
recorded impulse is mixed over the early arrivals. Loss of updates for
250 ms of source audio drops delayed history. A known blocked direct
route stays silent on expiry. Stop and actor replacement revoke the
decoder. A natural tail counts against capacity but does not extend the
input for ducking or the playing reporter.

Remove the file and restart for ordinary playback. Web and Android skip
this optional profile. Older readers can still play the underlying scene.
A required physical profile, editor controls for these references and
automatic cross-target conversion are outside this experiment.

## Verify the sound

For the Linux player, use a private PipeWire server and virtual X display.
See [audio verification](audio.md#verification) for prerequisites. Pass
the **game** folder. The script works on copies and never monitors the
desktop. Omit `--listening-dir` to skip saving WAVs.

```sh
python3 scripts/check-audio-output.py --acoustics "$hall/game" \
  --listening-dir /tmp/hall-listening target/debug/blockloom-runtime
python3 scripts/check-audio-output.py --acoustic-controls "$hall/game" \
  target/debug/blockloom-runtime
```

The first command sends R and checks both server modes. It measures
the difference from a dry onset, the first and later arrivals and the
left and right energy around the expected wall times. Closing the
shutter should suppress the office echo. Covering the tile should
weaken the right echo. The second command walks into the office with a
loop running, closes and reopens the shutter and stops the loop. Separate
copies test a missing wall, stock Hall reverb and local hearing admission.
In the last case, the lamp is close enough for all six events. The player
is out of range for the four Full cues. The test checks the hearing debug
log for each decision and the output for two audible bells. It does not
test an external voice service.

If simulation time catches up before the previous bell finishes, the dry
check compares the overlapping samples with the same part of an isolated
bell. The timing check sends two identical pulses from the same position
on one tick. Pilot starts immediately. Full should preserve the stereo
gains and arrive after the direct travel time. The source alternates
between the bell on the left and a farther position on the right.
Separate players can enter the mixer one frame apart. At each position
two of three pairs must match exactly and the third must be within one
frame. The decoder tests check each arrival on one shared sample clock.
Run `python3 scripts/test-audio-acoustics.py` to test the measurements
without an audio device.

At low volume, play `hall.wav` for Stock, Pilot, Full and Full with felt.
`listen.wav` plays A, B and X. Decide which of the first two sounds
like the third before reading `answer.txt`. The file uses Pilot and Full
in random order. The strikes start together within each excerpt and
have the same stereo RMS with one gain per pair of channels. A single
trial cannot establish a preference or a statistically reliable difference.

### Output device timing

The following ignored test plays quiet noise pulses on the **default output**.
Choose a stereo device with floating point samples. It runs three six-second
passes with eight voices and five arrivals per voice. It measures a decoder
mix, the Rodio mix at device rate and the Rodio mix with 96 kHz input. The
producer updates filters, pans or delays on a separate thread. Run optimized,
with the sound system in its normal state.

```sh
cargo test --locked -p blockloom-runtime --lib --release -- \
  --ignored --exact sound::physical::device::callback_periods --nocapture
```

The local gates are a p99 shorter than 25% of the buffer period for the
decoder mix and 50% for the Rodio mix. The test rejects callback work
lasting a whole period or a reported stream error. It also logs the
maximum and the count of start intervals over 1.5 periods. Scheduling
gaps can include queueing and startup. The probe measures time spent in
the application callback, with no physical microphone loopback or claim
of hardware latency.

### Local Linux measurements

The ordinary opening regression used a bell and listener four metres apart.
The ray narrowed by a second obstacle was clear to the shortened waypoint.
The returned waypoint still extended through the obstacle. Using the point
actually checked shortened the route from 4.181 to 4.143 metres. It kept
the same bearing in this example. A guard with a 4.16 metre hearing radius
then received exactly one event. At 4.13 metres it received none.

```sh
cargo test --locked -p blockloom-physics-probes --test audibility
cargo test --locked -p blockloom-runtime --lib shortened_opening
```

On 29 December 2026 the native Linux x64 launcher ran in both integrated and
direct server modes. The test used a 48 kHz private PipeWire sink, a software
renderer and a player built with `--no-default-features --features plugins`.
The early part of the four aligned bell recordings matched the dry onset
within 2%. The first pulse came back from the right at about 35 ms, the
left at 53 ms and the office at 64 ms after the direct sound. Felt reduced
the right echo's windowed amplitude by 64 to 66%. Closing the shutter
removed the office echo. The running bell fell silent in the sealed office
and returned on reopening. The guided sequence produced six lamp signals.

Paired pulses from about 2.06 and 4.96 metres had median delays of 289
and 695 frames relative to their immediate controls. That is 6.02 and
14.48 ms at the private sink. One direct-mode run started the immediate
voice one frame later and measured 288 frames on its first pair.
The nearer pair was stronger on the left, the farther on the right.
Both channels matched their corresponding immediate amplitudes. The
comparison measures the added delay within the mix, excluding device
latency shared by both pulses.

The output probe used an Intel Core Ultra 9 275HX and a SteelSeries Arctis
Nova 5 through ALSA and PipeWire. The stream supplied stereo f32 at
44.1 kHz with 512 frames per callback, an 11.61 ms period. These are
application callback times in milliseconds, with 519 callbacks per row.

| Work | Median | p95 | p99 | Maximum | p99 share | Long start intervals |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Eight decoders | 0.142 | 0.339 | 0.355 | 0.438 | 3.06% | 0 |
| Rodio at 44.1 kHz | 0.253 | 0.317 | 0.448 | 4.581 | 3.86% | 1 |
| Rodio from 96 kHz | 0.441 | 0.675 | 0.802 | 3.767 | 6.91% | 1 |

No callback spent a full period on the mix. CPAL reported zero errors.
The two long intervals warrant separate scheduling checks on other devices.
Hardware underruns, route changes and end-to-end latency remain unmeasured.
Both level-matched comparisons played through the headset. A separate
model listening check matched X in two of four bell trials and one of four
trials with a short knock in a test copy. It did not reliably distinguish
Pilot from Full. Human identification and preference remain unconfirmed.

To reproduce the local timing build, optimize the runtime in the test profile.

```sh
cargo test --locked -p blockloom-runtime --no-default-features --features plugins \
  --lib --config 'profile.test.package.blockloom-runtime.opt-level=2' -- \
  --ignored --exact sound::physical::device::callback_periods --nocapture
```

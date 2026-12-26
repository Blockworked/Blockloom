# Sound in Blockloom

Start in **Assets**. Import a recording or [make four variations](audio-sfx.md)
of a pickup or landing. Place a **play sound** block under an event, pick the
file and press Play. Use **Project Settings > Sound** to balance Master, Music
and sound effects. [Soundscape](audio-settings.md) controls how one scene
sounds and who can hear its cues.

## Two machines, one file

1. Put a Pump and a Fan on opposite sides of the listener. On each actor use
   **play sound at** with the same file, a volume of 60, pitch of 1 and
   looping on. An empty target follows the actor running the block.
2. On a switch actor, use **set sound volume pitch at**. Select the file,
   enter 40 for volume and 0.8 for pitch, then enter Pump as the target.
   Only Pump slows down. The loop keeps its place.
3. Use **stop sound at** with Pump as the target. Fan keeps playing. Clear
   the file slot to target all the positional sounds on Pump. A global
   sound has no emitter, even if Pump was the actor that started it.
4. Try the ordinary **stop sound** block with the same file. It stops the
   copies on both actors and any global copies. An empty file also stops
   the adaptive score. Weather follows the scene until the run ends.

Volume 100 plays at the file's level before the bus gains. Master applies once
to every sound. A sound on Music or Sfx also uses that bus's gain. Pitch 1 uses the
recorded speed. The pitch range is 0.125 to 4. A retune affects existing
copies, including ones still loading. The next play uses its own settings.

The listener follows the camera. Distance fades to silence at 900 pixels
in 2D or 45 metres in 3D. For shared-screen play, use one centred cue
and an on-screen indicator for the affected player. Playing one copy
per seat can double the volume. There is one output perspective.

## Choose what the player hears

| Goal | Where to start |
| --- | --- |
| Alert a guard through an open door and caption the bell | [Gameplay hearing](audio-hearing.md) |
| Place a room, soften underwater sounds or duck music during dialogue | [Scene settings](audio-settings.md) |
| Keep a recorded reflection after a short sound ends | [Finish a room echo](audio-echo.md) |
| Change tension on a beat while both recordings stay aligned | [Adaptive score](audio-score.md) |
| Match heel strikes through walk and run blends | [Footsteps](audio-gait.md) |
| Keep adjacent rooms and machines in sync | [Loop phase](audio-phase.md) |
| Check whether a cue survives one-ear listening | [Mono checks](audio-mono.md) |
| Check wall response, mute and resume in Studio or Loom | [Browser playback](audio-browser.md) |

The desktop editor authors these settings. Loom uses Web Audio and a
separate mixer. Its exporter reports unsupported features, including
adaptive scores, gait sounds and recorded room echoes. Test a standalone
Bevy Web build separately from Loom. Test player and editor builds from
the same revision, especially when using compiled logic or LAN play.

## Native playback limits

The native player holds up to 128 ordinary and weather voices combined,
with at most eight per file. A weather loop leaves one gameplay slot at
both limits. With **Prefer audible weather** enabled, a newly audible
layer can replace a silent weather layer when the new file is ready.
The displaced loop starts from the beginning if it returns. Leave this
option off for [phase-sensitive loops](audio-phase.md).

At either cap, a loading or unpositioned request can wait without
cutting off an existing sound. Up to 16 requests can wait this way,
four per file. A repeated request can replace its oldest waiting copy.
A full queue drops additional cold requests for other files. A ready
block can still play. Eligible requests replace the oldest unprotected
voice, using a voice of the same file when that file is full.

Short one-shots waiting at capacity expire after 250 ms. Loops and the
Music bus can wait longer. **Is playing?** includes retained requests.
A waiting request cannot trigger ducking. Stop clears matching requests
and restarting the scene clears the queue. File checks cover loading,
decoder startup and a first sample. A player submission cannot guarantee
audio device availability.

If an actor disappears after the player binds a voice, its copies end,
even if a replacement uses the same name. **Strict emitters** also
discards a positional request that loses its actor before dispatch.
Older scenes keep the global fallback for that case. An unknown target
entered in a block still produces an error.

## Verification

See the [Linux playback measurements](audio-playback-checks.md) for
voice capacity, acoustic query costs and the limits of each test.

Prepare the pinned audio dependencies and run the focused checks from
the repository root.

```sh
just prepare-patched-deps
cargo test --locked -p blockloom-core --test hearing
cargo test --locked -p blockloom-core --test codegen -- sound hearing
cargo test --locked -p blockloom-runtime --lib -- sound score hearing anim2d::
cargo test --locked -p blockloom --bin blockloom -- assets:: project_settings:: gait
cargo test --locked -p blockloom-app --lib -- sfx
cargo test --locked -p blockloom-app --test loom_export -- sound hearing gait audio score reverb
cargo test --locked -p blockloom-physics-probes --test browser_audio
```

On Linux use the executable paths printed by Cargo in the lines starting
with `Running`. These tests start a private PipeWire session in a
Bubblewrap sandbox with a null sink. They need WirePlumber, PipeWire
tools, D-Bus and Python 3. They compare synthetic output and never
record the desktop mix.

```sh
python3 scripts/check-audio-output.py "$runtime_tests"
python3 scripts/check-audio-output.py --phase "$runtime_tests"
python3 scripts/check-audio-output.py --sfx "$editor_tests"
```

For the 128-player test use the optimized runtime test binary. Debug
builds can miss device deadlines at this load. The game test requires
Xvfb, a software Vulkan driver and the Linux build toolchain. It creates
a temporary project, bakes a sound, builds a game with compiled logic,
launches it and checks the monitor for beat markers, a layer change and
two effects. Allow several minutes to build and run it.

```sh
cargo test --release --locked -p blockloom-runtime --lib --no-run
python3 scripts/check-audio-output.py --pressure "$release_tests"
python3 scripts/check-audio-output.py --weather "$release_tests"
python3 scripts/check-audio-output.py --emitters "$release_tests"
cargo build --release --locked -p blockloom-app --bin blockloom-shell
cargo build --release --locked -p blockloom-runtime --bin blockloom-runtime
python3 scripts/check-audio-output.py --game target/release/blockloom-shell
python3 scripts/check-audio-output.py --targets target/release/blockloom-shell
cargo build --release --locked -p blockloom --bin blockloom
python3 scripts/check-audio-output.py --hearing target/release/blockloom-shell
```

The second game check compares a surviving 3D trap, a removed trap
and a global click over 30 trials per case. It tests a near, far and
reversed listener with Strict emitters on and off in both server modes.
The [hearing check](audio-hearing.md#limits-and-diagnostics) uses the same
two modes and editor Play. It needs xdotool on the private display.

### Follow the same two machines across players

Build the [browser VM](audio-browser.md) in the matching site's
`apps/loom` directory. Use `LOOM_TEST_DIR` to point to a staged copy.
The export test can leave the native project and its web copy in a new
directory. The editor check uses xdotool on a private display.

```sh
export LOOM_TEST_DIR="$PWD/../blockworked.com/apps/loom"
export LOOM_TEST_PUMPS="$(mktemp -d)/fixture"
cargo test --locked -p blockloom-app --test loom_export -- --ignored --exact loom_worker_and_preview
node --test blockloom-app/tests/loom_audio.mjs
cargo build --release --locked -p blockloom --bin blockloom
python3 scripts/check-audio-output.py --pumps "$LOOM_TEST_PUMPS/Pumps" target/release/blockloom
python3 scripts/check-audio-output.py --compiled-pumps "$LOOM_TEST_PUMPS/Pumps" target/release/blockloom-shell
python3 scripts/check-audio-output.py --mix "$LOOM_TEST_PUMPS/Pumps" target/release/blockloom-shell
```

Both machines start at 440 Hz. Only the left one rises to 880 Hz,
drops to half volume and stops. Studio reads each voice after its
gain stage. The Linux tests separate the machines from the stereo
mix and check that the right machine keeps its phase until both stop.
The mix test uses a temporary copy for the [one-ear checks](audio-mono.md)
and two banks of four looping voices.

### Experiments

The [navigation phrase](audio-phrase.md), indexed voice pool and
[microphone and voice](audio-input.md) experiments are separate from
ordinary game playback. The input example needs an explicit start and
has a button alternative. Games gain no microphone access or voice
transport from these settings.

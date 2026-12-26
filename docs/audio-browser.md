# Sound in Loom

A game on the Loom site uses the browser Preview mixer and Web Audio.
Studio Play, Devices and the isolated player share this path. A standalone
Web build of the Bevy player has a separate runtime.

## Place a sound

Import a short clip into the Library. Use **play sound at** to have a
machine follow its actor. Stop or retune that actor's copies together with
the emitter blocks. An empty sound picks every positional sound on that
actor. Copies playing on other actors and global sounds keep going.

The mixer allows eight copies per clip and 32 voices overall. Enable
**Strict emitters** to drop a cue when its actor is missing or about to
be deleted, before the cue can steal another voice. Removing an actor
then retires its copies, as in desktop Play. With strict mode off, Loom
keeps older projects' behavior. An already playing copy whose actor
disappears loses its spatial position and continues at global volume.
Desktop Play retires that bound copy even with strict mode off.
A scene switch clears the scene's voices. Built-in thunder can finish
across that switch.

## Change the room

In a 2D or 3D scene, play the same clip on **Sound effects** and **Music**.
Set the effects bus to 50%. After playback starts, use **set reverb to**
with **Cave**. In a new scene, only the effects copy feeds the reverb.
The music copy stays dry. Try **Off** to remove the tail while both
sources keep playing.

The desktop [Soundscape](audio-settings.md) editor can choose a preset
or adjust the wet mix, size, decay, damping and excursion separately.
Loom imports these five dials and the selected buses. **Master** routes
every voice into the room. Older projects with no buses selected start
dry. Choosing a room with a block in such a project routes the effects
bus to it. The block's override lasts until the scene changes.

Web Audio mixes one stereo convolver in parallel with the dry voices,
after their volume and pan and before the compressor. It generates a
repeatable response for the room. The decay uses the native room scale,
with a maximum of six seconds plus up to 30 ms of initial delay. A new
scene, a global stop or turning reverb off clears the previous tail.
If the browser cannot create the convolver, dry playback continues.

Use desktop Play for recorded impulse responses, sound zones, adaptive
scores and automatic underwater muffling. **Underwater** is also the
name of a reverb preset. It can be selected in Loom without water in
the scene. Older browser documents can contain an underwater muffle
block, but Preview has no camera water sample to trigger that effect.

## Check a wall

In a 3D project's [Soundscape](audio-settings.md), enable **Wall occlusion**,
set **Gain per wall** to 25% and **Corner muffle** to zero. Put a solid,
queryable fixed wall between the camera and a looping source. Move
around it at constant distance. The blocked source should have one
quarter the gain, then return to its original level
without restarting. Increasing **Corner muffle** lets sound arrive from an
opening. The browser adjusts gain and pan. Use desktop Play to check
low-pass filtering from blocked paths.

The 3D query service distinguishes static scenery from moving bodies on
acoustic rays. The simulation wraps even static scenery in a fixed body.
Regular gameplay queries still report that body. Triggers, dynamic and
kinematic actors cannot block a sound. For a bell that must alert a
guard, use [hearing rules](audio-hearing.md). Those rules run before the
mixer refreshes any cached paths. The player can hide the captions
locally. Muting audio leaves the guard and the captions alone.

A service step permits 512 physics queries. Blocks and scripts go first.
For wall gain and pan the mixer asks about up to 16 positions per tick,
at most 12 rays each. It serves the oldest due voices first without
reordering playback. Each complete sample sets a deadline six ticks ahead.
With 32 continuously eligible voices and adequate query service, every
sample refreshes within seven simulation ticks. A denied or truncated ray
preserves the last complete answer and schedules a retry. A saturated
service provides no timing guarantee.

Any slots left after due voices can check new sounds before their first
output frame. Cues sharing a position can use the same answer. An
unmeasured cue keeps straight-distance gain until a real sample arrives.
This includes cases where the budget ran out or the emitter moved after
sampling. A short attack can finish in that interval.

## Resume a game

If the browser blocks or suspends playback, select **Resume audio**.
The game can keep running. Each voice records how many seconds of the
source have played, adding the step duration multiplied by the pitch at
that step. If both clocks stop together the node can stay in place.
When game time advances while output is suspended, the host retires the
frozen source. The next running snapshot decides which voices survive.
A loop starts at the recorded offset modulo its actual buffer duration.
A one-shot resumes only within its buffer. Expired events never queue up.
This path uses no microphone or device list.

Ship the browser VM and the matching site together. `Preview.audio()`
retains six fields per voice. New hosts request `audioV2()`, whose JSON
shape is `[2, [[serial, name, gain, pitch, loop, pan, sourceSeconds], ...]]`.
The isolated worker sends this only when the page requests version 2 and
the VM supports it. Older combinations retain legacy playback without
phase recovery. An empty list clears output once. The host resolves
names against the project Library. The empty name is built-in thunder.
`captions()` sends up to three changed lines with stable IDs.

A page requests `roomVersion: 1` independently of voice format.
`audioRoom()` returns changed routing as JSON
`[1, epoch, [mix, size, decay, damping, excursion], [[serial, wet], ...]]`.
Each wet amount is zero or the room mix. A changed epoch flushes the
old convolver even if the next room has identical settings. Returning
to dry sends `[1, epoch, null, []]` once. The initial dry room and
unchanged frames return no update. A host or VM without this optional
method keeps dry playback.

## Verify

Run the Rust mixer and query tests from Blockloom after preparing patched
dependencies. Build the browser VM into the sibling Loom site's public
directory, then run the Node and Chromium checks there.

```sh
cargo test --locked -p blockloom-physics-probes --test browser_audio
bash blockloom-gpui/web/build.sh
cd ../blockworked.com/apps/loom
npm --prefix ../community ci
npm --prefix ../community run pretest
npm ci
npm run build:3d
node --test test/audio*.test.js test/assets.test.js test/validate.test.js test/physics.test.js
node --test --test-concurrency=1 test-browser/audio*.test.js test-browser/devices.test.js
node --test test-browser/audio-profile.js
```

The workshop fixture uses four clips with eight voices each. It holds
the source four metres from the camera at both sample points. Preview
tests exercise 30, 60 and 120 Hz and a separate burst of 512 gameplay rays.
The Chromium test observes the gain and samples on every node before
the compressor. A second test checks a 100 ms cue's first samples. The
clock fixture suspends at 0.25 seconds of source time, advances half a
second at pitch 1 and half at pitch 2, then expects one replacement at
1.75 seconds and no expired one-shot.

The 2D Chirper case uses a half-second, 440 Hz test signal on two buses.
Chromium checks the effects send at 0.5, a nonzero wet return, the
original dry sources, recovery after suspension and the Off command.
The isolated worker switches from Cave to a silent scene. The test
checks that no wet node remains and that the compressor output is quiet.

The optional profile alternates five runs with occlusion off, direct
rays and an opening search against a fixed wall. Each row covers 300
batches of 24 fixed steps after warmup. The table shows the median and
95th percentile of the batch averages in milliseconds per step for
release Wasm, headless Chromium 159.0.8154.112 on Linux and an Intel
Core Ultra 9 275HX.

| Workshop, 32 loops | Median | p95 |
| --- | ---: | ---: |
| Occlusion off | 0.0292 | 0.0667 |
| Direct rays | 0.0292 | 0.0500 |
| Opening search | 0.0500 | 0.0708 |

The timer covers Preview and snapshot copy time. Small differences can
fall within scheduling noise. Web Audio callbacks, rendering, physical
device recovery, mobile timing and deployment require separate checks.

## Standalone Web player

For a streamed Web build of the same [two-machine fixture](audio.md#follow-the-same-two-machines-across-players),
use the Web player from this checkout. The following commands use the
Linux release shell, a local Chromium and the site's Playwright package.

```sh
bash scripts/web-player.sh release
out="$(mktemp -d)"
target/release/blockloom-shell --no-state <<END
open-project path="$LOOM_TEST_PUMPS/Pumps"
build-game path="$out" target=wasm32-unknown-unknown streamScenes=true
close-project
exit
END
CHROMIUM=/usr/bin/chromium NODE_PATH="$LOOM_TEST_DIR/node_modules" \
  node scripts/web-audio-smoke.cjs "$out/Pumps (Web)"
```

The test serves the exported files locally and exercises the worker and
direct modes. It measures the stereo buffers CPAL submits to Web Audio.
It checks the pitch and gain changes, the steady second voice and the
final silence. The 44,100 Hz browser run checks submitted samples.
It cannot detect a late hardware callback or measure speaker latency.

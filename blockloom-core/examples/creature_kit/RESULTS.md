# What ran on the creature kit branch

See the [no-code Studio guide](STUDIO.md), [commands](RUNS.md),
[study 530 table](../../../docs/creature-studio-audit.md) and
[515 handoff](../../../docs/creature-515-handoff.md). The first table
in the audit describes the five commits ending at `f890705e`. The
second maps the implementation, native checks, examples and limits of
the expanded kit. The [old measurements](EVIDENCE.md) stay separate.

## Try it

Extract [the examples](Studio%20projects.zip) to a writable directory.
Use the matching Studio, open the folder's `project.blockloom` and
press F5. The bundle contains saved projects. No generator needs to
run on open. Open the untouched project again to return to its
accepted revision. **Accept and save** creates a different project.

| Project | Try this | Actual recording |
| --- | --- | --- |
| Bellroot | Move the seed with M, hold Space to catch it, try B or D, then W to deliver | [From a blank graph to Play and another revision](evidence/studio/bellroot.mp4) |
| Bellroot painted | Edit the stalk layers in Creature surfaces | [Add a surface and reopen](evidence/studio/bellroot-edit.mp4) |
| Bellroot store | F calls the grip, S pulls the seed into a nest. Remove the nest with B | [Change the input and destination in Studio](evidence/studio/bellroot-store.mp4) |
| Keywing cliff | Watch the beak, handle and key. Press M or B early to interrupt | [Edit a locked wing in Studio](evidence/studio/keywing-edit.mp4) |
| Keywing grid | Inspect individual stair steps and the cream flash | [Cubic pickup](evidence/studio/keywing-grid.mp4) |
| Keywing paper | Inspect the outlined sprite and its hinge | [Planar pickup](evidence/studio/keywing-paper.mp4) |
| Reef crawler | Follow the high point of the mantle under the shelf | [Edit a shell ridge in Studio](evidence/studio/crawler-edit.mp4) |
| Tide pools 2 | Watch the crawler pass beneath the shelf and the wader clear the reefs | [Both in one habitat](evidence/studio/tide-pools.mp4) |

The Bellroot recording starts at 2x and switches to real time. Surface
and action recordings mark the 1.6x edit and 1x Play segments. These are
real Studio windows with scripted pointer and key input, recorded in a
private library. No user study was run. The graph, action, marking,
and receiver are authored. The generator selects only allowed variations
on chosen parts. Bellroot was built in Studio. The wildlife books and
habitats are authored example assets and code. The surface editor was
used on each keywing and the crawler. The wader keeps its authored gait.
The engine has no species-specific branch.

### What changed in the recording

The Bellroot in the ZIP and recording has family ID
`f36605a2c49143afa0221a5a511efe44`. Compare the [authored graph](evidence/studio/bellroot-authored.json)
and [Studio proposal accepted with seed 25](evidence/studio/bellroot-25.json).
Only West frond changed, from 44 to 56 pixels tall and 8 to 10 pixels
of travel. Its locked marking and all seven other parts stayed fixed.
After reimport this saved variant passed Live response in 175 ticks
and Unload and return in 165 ticks. It is outside the sweep counts.
A separate authored graph, `03bca3f435bd40ad8fb5039f074fbf21`, supplied
the [benchmark inputs](books/bellroot.json) below. The family key
is part of the seed calculation.

## Motion and review

The eight-part Bellroot is a planted, branching mechanism with a
sensing eye, mirrored pulse joints, sliding grip and two terminal bells.
Its mark actors move with their plates. Runtime blocks read target
distance and displacement, support and grip contacts, the live shutter
or nest, the carried actor's parent and the actual receiver. The player
can change each during Play. A contact or path failure holds the stroke.
The tests also require one actor with each of the unique anchor, item
and receiver names. A return trip checks that the old scene unloaded.

A second review changed Lift to Store and Hold to Tap on an existing
painted family. The look index and book stayed byte-identical. In
reopened Studio, Space left the seed alone, F caught it, W left it in
the grip and a missing nest stopped S. Restoring the nest allowed
one delivery. Both actions also ran from Linux packages. Each action
used five fresh processes. They covered saving a carry, reloading,
leaving and returning the scene with U and R, completing, reloading
again, trying another delivery, migrating a checkpoint without the
new fields and declining an unknown saved holder without changing its
save. The recorded transfer count remained one at the receiver.

These checks cover the supplied game and slot format. A scene-wide
save of arbitrary custom blocks, arbitrary future project versions and
LAN migration were outside the test. The kit never re-samples an
approved recipe when playing an older game. A new project gets distinct
actor IDs. A hand-edited saved project is checked again before acceptance,
including its source revision and the destination's availability.

## Matched encounters

[Rows including refusals](evidence/studio/encounters.csv) use the
original seeds 0 through 11 for each bird and 0 through 23 for each
walker. The inlet changes the stage. The graph also has a narrow,
off-centre port. Its inputs use the saved [Bellroot ID](books/bellroot.json)
and seeds 0 through 11 for both actions. Graph rows require passing both
the live response and unload tests. The controls use the same parts and
habitats without generating traits. Each row represents one project,
including where it runs more than one test.

| Form | Original | Inlet | Narrows | Control runs | Draw ms | Check ms | Cold native ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Smooth | 7/12 | 7/12 | | 2/2 | 2.368 | 2.762 | 1266 |
| Cubic | 5/12 | 5/12 | | 2/2 | 2.251 | 1.999 | 1161 |
| Planar | 7/12 | 7/12 | | 2/2 | 2.352 | 2.897 | 1093 |
| Crawler | 18/24 | 20/24 | | 2/2 | 3.303 | 34.538 | 1815 |
| Wader | 9/24 | 12/24 | | 2/2 | 2.159 | 13.567 | 1917 |
| Lift | 6/12 | 4/12 | 4/12 | 3/3 | 0.158 | 0.116 | 447 |
| Store | 6/12 | 6/12 | 6/12 | 3/3 | 0.172 | 0.133 | 493 |

The original 84 produced 46 completions. The inlet produced 51/84.
The graph produced 32/72. In all, **129 of 240** generated candidates
completed their tasks (53.75%). There were 111 refusals before launch,
zero skipped admissions and zero failed admitted runs. All 16 authored
controls completed. All costs are medians on a shared machine. Drawing
includes the reference trajectory for the original forms. Timing the
graph draw excludes building its game. Checks include early exits.
Cold native time includes player startup, loading, fixed ticks, verdicts
and process exit for admitted draws only.

- The 34 bird refusals were impacts between the key and the gate.
  The crawler rejected five crown and five marking collisions with
  the shelf. Wader toes hit 25 far and two near obstacles.
- Of 40 graph refusals, eight struck an arch. Twenty fronds overlapped
  the grip, six eyes overlapped a frond and six terminal plates hit
  the stalk. No refused candidate earned movement credit.
- [A separate checker](reference.py) used serialized raw tracks or
  reconstructed rectangles, including rejections. On these comparisons
  there were zero false accepts and zero false rejects. The checker
  shares the proposed inputs and tests specific margins, attachment,
  support and path constraints. This is agreement on those predicates.
  Rejected candidates were never launched to see whether gameplay could
  somehow recover.
- Seed 2 gets both walkers through. Seed 1 passes every original bird
  form. Seed 4 fails all three original birds. Bellroot seed 1 passes
  both actions on all three stages for the recorded ID. Changing the
  UUID by creating a new family changes the draw. Try 25 for the
  painted wing or plate detail. This is separate from the recipe draw.

The closed dam test passed by stopping short. Wader lift 40 mm was
refused at tick 80. A displaced key, a silenced eye and a missing
call each failed the expected control checks in all three original
representations. None enters ordinary yield. The authoring tool offers
the first valid graph within eight more seeds on request and leaves
the original rejection open if none works. It never auto-accepts.
There is no demonstrated advantage in learning a ranking over the
authored controls.

### Replay and the locked-mark comparison

During a second run on the initial Studio implementation, all gameplay
verdicts matched but 31 of 38 admitted graph projects differed in finish
time. The same saved pack repeated exactly. Giving actors new IDs changed
the order in which the global start handlers ran. Grip and marking
followers could see values from different ticks. New projects now start
the sensing, handling, pulse and follow loops from ordered messages
without changing the engine or rewriting existing saves.

The [before and after timings](evidence/studio/timing-regression.csv)
cover all admitted graph rows. The new native test also builds ten fresh
projects, reversing actor order on alternate trials. The two new graph
runs agree on all 78 rows. Lift took 175 and 165 ticks. Store took 177
and 167. The first 178 bird and walker rows were unaffected and
matched on the two original runs. I ran all 256 cases again after the
last clearance changes. The table and row timings come from this last
run. Its verdicts, hashes and ticks also matched. The [replay comparison](evidence/studio/replay.json)
covers normalized rows, reasons, hashes, verdicts and test ticks.
It excludes CPU durations and fresh actor IDs. It is not a cross-platform
bitwise physics replay.

For a paired check on a separate Studio ID, only the stalk marking
protection changed. On identical lists of 72 draws, [unlocked](evidence/studio/lock-off.csv)
completed 12 and [protected](evidence/studio/lock-on.csv) completed 54.
The authored controls still completed on all stages. Keeping a known
compatible face reduced conflicts for this layout. The comparison is
exploratory and contributes no extra cases to overall yield.

## Painted references and bounded variation

[All 68 rows](evidence/studio/wildlife.csv) include four primitive controls,
four authored layered controls, 48 ordinary drawn alternatives and 12
deliberate negatives. All eight controls and 48 ordinary variants completed.
No ordinary variant was refused, skipped, falsely accepted by the file
checker or failed in Play. This constrained set has no ordinary negatives
from which to estimate a false rejection rate. Keep these results separate
from the 240 less constrained draws above.

The authored sections define the bill curve, pivot, pad, swept crest, individual
primary groups, shell plates, soft joint membranes and asymmetric
cream stencil. Each form has its own chart and section design. A surface
draw varies the unlocked span, height, tip offsets and brush samples.
It leaves the layer list, pins, locked bends, material regions and protected
local polygon in place. A successful stroke is required again after
geometry changes. All 48 draws used seeds 0 to 10 and 25 on each book.
Each repeated bake reproduced the asset content hash. A fresh second
sweep also matched the 68 outcomes, all measured geometry and all 65
native tick counts. Geometry alone never counted as a catch or a crossing.

| Book | Draw, microseconds | Bake and check, ms | Cold native ms | Vertices | Triangles | Primitives | Decoded RGBA bytes | Asset bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Smooth | 117 | 1545.74 | 609 | 27,798 | 50,144 | 48 | 9,616,108 | 3,806,496 |
| Cubic | 107 | 287.17 | 685 | 93,456 | 46,728 | 43 | 0 | 3,958,868 |
| Paper | 106.5 | 5100.28 | 497 | 0 | 0 | 0 | 5,895,568 | 634,826 |
| Crawler | 142 | 788.60 | 2904 | 42,644 | 74,976 | 113 | 3,844,100 | 1,962,936 |

Times are medians of the 12 generated rows per book. Setup, export,
rendering and the independent checks are separate. Mesh and image counts
are for the painted authored references. The cubic form stores surface
color on its lattice mesh. Paper uses sprites, so the zeros exclude
ordinary sprite submission. RGBA counts decoded base levels once per
unique emitted file. Counting every instance would give the crawler
4,331,556 bytes. Driver allocations, mipmaps, frame buffers, old revisions
in the project and the rest of the habitat are outside these asset counts.

| Reference | Pin poses checked | Smallest obstacle gap | Mark overlap | Lowest drawn overlap | Motion |
| --- | ---: | ---: | ---: | ---: | --- |
| Smooth | 36,120 | 3.488 cm | 0.9547 | 0.9520 | 329 ticks |
| Cubic | 37,324 | 3.6471 cm | 0.8487 | 0.8487 | 329 ticks |
| Paper | 22,274 | 1.0939 px | 0.9807 | 0.9794 | 329 ticks |
| Crawler | 88,646 | 1.5 cm | 0.9232 | 0.9132 | 512 ticks |

The file-side audit uses emitted vertices or sprite alpha and authored
joint tracks. It checks the socket in both parts throughout motion,
projected obstacle separation and the cargo against body pieces, including
the contact links. The worst signed handle bound on the smooth control
was -0.00153 cm, within the 0.1 cm contact tolerance. The crawler had
at least three planted feet. Intentional overlap connects plates, pin
seats and feathers. The books declare extra off-axis pins
around the wing, crest, bill, plate and leg joints. Two over-wide patches
pass at rest but open at key 14 on the wing and 136 on the crest. The
native test requires both to fail before issuing a pack. These are
additional intentional negatives outside the 68-row matrix. The checker
samples intervening quarter steps. The independent pin totals in this
table count both sides at the actual keys only. This does not certify
arbitrary self-contact or blended meshes. Each protected stencil was unchanged. Overlap here means
the intersection over union of visible sampled ink and the local stencil.
Reflected wing ink disagreed at zero sampled positions. The maximum
axial texels per centimetre were 2.647 for the smooth reference and
4.444 on the crawler. The stored audit includes the distribution.

The three deliberate 112.5 cm keys failed at a 106.25 cm opening, even
though the unladen jaw fits. In a separate nine live tests the target
moved, the gate narrowed or the handle came loose after start. Each
admitted test passed by cancelling safely. They count as nine safe
stops, zero deliveries. The bird has one timed approach. Its ordinary
blocks require a live range check, both opposing pads, the same live handle,
the carrying interval, parent changes and a clear gate. A posed clip
alone cannot pass. The crawler and wader have authored kinematic routes
and contact checks. General navigation on new terrain is unverified.

## Screen measurements

[Neutral smooth](evidence/studio/keywing-smooth.jpg),
[grid](evidence/studio/keywing-grid.jpg),
[paper](evidence/studio/keywing-paper.jpg) and
[crawler](evidence/studio/crawler.jpg) pair the plain and revised
creatures. See [black outlines](evidence/studio/ink.jpg),
[close views](evidence/studio/close.jpg),
[grid and paper close views](evidence/studio/close-profiles.jpg),
[the smooth](evidence/studio/call.jpg), [cubic](evidence/studio/keywing-grid-call.jpg)
and [planar](evidence/studio/keywing-paper-call.jpg) crest signal,
[a turntable](evidence/studio/turntable.mp4),
[smooth](evidence/studio/keywing-smooth-draws.jpg),
[cubic](evidence/studio/keywing-grid-draws.jpg) and
[planar](evidence/studio/keywing-paper-draws.jpg) wing draws, plus
[plate draws](evidence/studio/crawler-draws.jpg). The lighting uses
ordinary materials. The crest changes shape with the call. It does
not require emissive shading.

| Habitat comparison | Call frames near / far | Idle to raised, near | Idle to raised, far | Minimum cream pixels near / far | Distance clip |
| --- | ---: | ---: | ---: | ---: | --- |
| [Smooth](evidence/studio/keywing-smooth.mp4) | 11 / 10 | 70 to 114 | 39 to 64.5 | 725 / 211 | [Near and far](evidence/studio/keywing-smooth-distance.mp4) |
| [Cubic](evidence/studio/keywing-grid.mp4) | 10 / 11 | 77 to 117 | 43 to 65.29 | 1064 / 316 | [Near and far](evidence/studio/keywing-grid-distance.mp4) |
| [Paper](evidence/studio/keywing-paper.mp4) | 11 / 11 | 77 to 111.98 | 39 to 57.76 | 997 / 251 | [Near and far](evidence/studio/keywing-paper-distance.mp4) |
| [Crawler](evidence/studio/crawler.mp4) | | | | | [Near and far](evidence/studio/crawler-distance.mp4) |

[Frame measurements](evidence/studio/calls.csv) use the actual event
caption to locate the call in the recorded 960 by 720 window. The
vertical distance from the centre of the largest red band to its top
and a cream mask in a wing-relative window are pixel proxies.
The cream window spans 48 or 49 frames around the call. The camera
and background matter. Pixel counts do not establish human recognition,
readability of individual tips or absence of all aliasing.

In the [camera retreat](evidence/studio/retreat.mp4) the smooth, cubic
and crawler forms were about 203, 214 and 107 pixels wide at the
intermediate holds. Over six inner frames on each of two holds the
largest silhouette area spreads were 0.20%, 0.04% and 0.19%. Cream
mask spreads were 1.28%, 0.13% and 1.90%. At the extreme distance all
three disappeared for 35 captured frames. Visible area after returning
was 99.9%, 99.9% and 100% of the starting value. See the [data](evidence/studio/distance.csv).
This is a visible cutoff in the standard model path, with no new
low-detail proxy. The narrow holds measure temporal variation on
a still model. The moving clips remain for human review.

### A drawing-order fault found on replay

After rebuilding the same views, [three of 31 stills](evidence/studio/frame-repeat-before.csv)
changed. All three were cubic. The control was steady. The painted
reference changed at 605 pixels, seed 5 at 123 and seed 25 at 574.
The largest change in a color channel was 137 out of 255. The issue
was visible around the face. Intersecting rigid parts had exposed faces
on the same planes. The camera could see either color depending on
the order of the actors.

The revised example seats those rigid parts at different depths
and small offsets on the other axes. One step is 1/16 of a local
cell. The moving actor carries the collision and the art together.
The beak contacts, handle, wing stencil, cell pitch, shape hashes
and the 44,422 occupied subcells are unchanged. The new motion is
`hinged-grid.v2`. No accepted project is rewritten. A native test
checks that the risky joints no longer share those planes and that
the eyes reflect. The [two new builds](evidence/studio/frame-repeat-grid.csv)
matched at every pixel on all eight still views. The two full repeats
of the cubic row group also matched all 17 admissions, live outcomes
and one deliberate refusal. These were replacement rows in the
68-case comparison. Neither extra frames nor retries increase yield.

## Frame cost

[Profiles](evidence/studio/timing.csv) come from three paired five-second
runs per form at 960 by 720 on an RTX 5080 Laptop under Vulkan on a
private X server with development binaries. Order alternated. Video
recording was off during measurement. The 24 profiles covered 4,003
frames. Entries are medians of per-run
means or per-run p95 values. Each pair lists the plain control first.
These are whole-window observations, including physics and the habitat.

| Form | Frame mean ms | Frame p95 ms | Fixed ms | Main ms | GPU ms | Peak allocated MB |
| --- | --- | --- | --- | --- | --- | --- |
| Smooth | 29.79 / 30.17 | 35.34 / 35.98 | 2.66 / 2.61 | 9.09 / 9.18 | 0.533 / 0.558 | 176.14 / 187.59 |
| Cubic | 29.09 / 29.54 | 35.53 / 35.24 | 2.62 / 2.46 | 9.14 / 8.91 | 0.558 / 0.583 | 174.69 / 179.19 |
| Paper | 27.94 / 28.27 | 31.81 / 30.64 | 2.20 / 2.21 | 5.73 / 5.83 | 0.108 / 0.116 | 68.33 / 75.19 |
| Crawler | 33.07 / 32.12 | 39.14 / 34.31 | 3.04 / 2.82 | 9.96 / 9.65 | 0.532 / 0.539 | 174.32 / 179.68 |

The frame times include the habitat and the window's pacing. They
do not isolate a cost per creature. Allocated MB is the median of
peak GPU allocations for each set of three runs. These development
builds ran on a shared machine. The numbers cannot predict a release
build or another target.

## Solid cells, actual subcells and the provider limit

The old block runs say which whole cells are filled. They have no
interior mask. The grid bird in the example bundle has a separate,
signed fine lattice per role. Its ordinary actor uses the exposed
lattice faces. This makes the cubic look playable with ordinary scene
physics. It does not give a VOXEL assembly an actor's inventory.

I grouped the painted bird into 8 by 8 by 8 masks and sent them
through the stock plugin in the [provider test](../../../blockloom-app/examples/creature_provider.rs).
The import recovered all **44,422 occupied subcells** on 13 roles after
serialization, with 342 partially carved hosts and 8 solid hosts,
4,129 carving edits and 350 hosts checked on restoration. This measures
occupancy in stone. It says nothing about transferring the colors, the
articulated flight or a functional keywing in the plugin.

The reusable [socket adapter](../../src/creature_kit/provider.rs)
checks the bearing and frame, the current member, shape and joint,
exclusive attachment, release and stale attempts. A ray went through
the notch and hit the solid side. The command probe exercised save and restore
and rejected the displaced socket, duplicate attachment and stale
release. No simulation tick is credited to this probe. The separate
[Rapier test](../../../blockloom-runtime/src/plugin_joints/voxel_integration_tests/creature.rs)
lifted one payload and released it using two plugin assemblies.

`--require-actor` exited 1 with `assembly_join: BadArgument`. The provider
still requires two positive assembly IDs in
[the command](../../../plugins/voxel/src/lib.rs#L4151) and an
[assembly bearing](../../../plugins/voxel/src/assembly.rs#L955).
[MeshJointEnd](../../../blockloom-plugin-api/src/mesh.rs#L75) and
[endpoint resolution](../../../blockloom-runtime/src/plugin_joints.rs#L133)
identify members of that plugin. To join a regular actor they need
an actor socket endpoint with a current incarnation and body revision,
a solver result, and atomic attach, detach and invalidation when
either owner goes away. A seat is not an item socket. No provider
code or renderer was changed. The unsupported request still fails.

## Builds, files and cold runs

The [launch ledger](evidence/studio/launches.json) records binary and
book hashes, the players observed under `/proc`, saved checkpoints and
the shipped test names and ticks. All runs used local Linux development
builds. The seven final editing sessions and their child Play processes
used `target/debug/blockloom` and `target/debug/blockloom-runtime`.
The CLI was `target/debug/examples/creature_kit`. No installed Studio
or player was substituted. For each export I ran the named launcher,
checked that the process was the shipped `.blockloom-player`, and
compared its digest with the build. Each ran with isolated game data.

- Ten exports covered the four layered references, four Studio-edited
  revisions, painted Lift and painted Store. They passed 30 checks on
  reimport and the same 30 on the shipped packs. The counts include
  expected cancellations. All active asset files matched the originals.
  Mesh projects also had cooked collision indices. There were 18 cold
  graphical starts, one per wildlife package and five per graph package.
- The editable ZIP contains eight projects and no local Studio caches.
  Its reimport kept the recipe, rig, surface book, look reference and
  creature assets byte for byte where present. All 20 native checks
  passed. I extracted it separately, used Studio to change Lift into
  Store on the painted project, then accepted, reopened and played
  that revision. The ordinary Room layout test built and played a
  non-creature game through the bell. A clean import has no revision
  counter. An existing damaged counter still stops review.
- One repeat of the cubic Studio edit reached Play and then failed
  while cleaning up the private desktop portal. A new session passed
  from start through cleanup. The export used that fresh session.
- Focused Rust tests passed for 43 core cases under the creature filter,
  five part cases, 12 example cases including the opt-in player tests,
  two backend integration tests and the carved solver test. Studio and
  Hub passed 520 tests. Three unrelated tests require their own Loom,
  sound and X11 harnesses and were ignored. No full workspace, mobile,
  web, release, LAN or VR result is implied.
- The current Studio and player hashes start with `a20251e4` and
  `09f771ac`. The command-line example changed from `0057a6ca` to
  `bde7a387` for the new grid placements. The ledger identifies
  which CLI produced each package. All four final timing sets used
  `bde7a387` and `09f771ac`. The original non-grid motion clips
  came from the earlier branch build in `earlier_gallery`.
  The final books gained additional moving seam checks. The visual
  file hashes for the four authored books and 48 draws did not change.
  I checked all 31 still views again, then repeated the eight cubic
  views twice with the new poses. The grid motion clips, near and far
  call and distance results use the revised placements. See the
  [grid editing recording](evidence/studio/grid-edit.mp4).
- In the stock [scene probe](scene_probe.py), the single green scene
  gave 4,084 green pixels. The two-scene model yielded 5,152 red pixels
  whether its default was scene 0 or scene 1. The two captured images
  were byte-identical. A pixel counts here if its channel exceeds
  both others by more than 60. The kit emits single-scene models with
  explicit role bindings. This result does not resolve imported bone
  names or change the general loader.

## Living part and integration

The [joint fixture](interop/README.md) uses an approved 140 mm support
made in Studio. The separate 515 consumer lost its marked foot, saved,
loaded it absent, regrew it under a new number and loaded it again.
The cream diamond came back with the original approved file. One
attached foot moved 0.640 m relative to the root during 5.945 m of
horizontal travel after the last load. The speed trait returned from
970 to 1140. The loss included the leg. This test verifies use and
retention, without attributing propulsion to a single foot.
[The recording](evidence/studio/mossback.mp4) shows a separate live run.
The reload evidence comes from the native test.

The trial uses the fixed-size template path on 515 `21e74c04`.
The [seven answers and reconciliation list](../../../docs/creature-515-handoff.md)
also cover a source comparison with `9b9d0ddc`. Neither a merged build
nor live per-individual synthesis was tested. 515 owns growth, genes,
living state and lineage. The kit provides an approved visual and
reviewable references. The joint trial requires no change to the
normal 530 player and no game-specific plugin.

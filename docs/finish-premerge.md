# Opaque finish review

Read [the authoring guide and reproduction steps](finish-gallery.md)
and [the initial qualification](finish-validation.md) together with this pass.
The earlier development timings and these release timings are separate.

## Imported model

In a new 3D project named Beacon, Studio imported a four-material GLB.
The Lantern actor used the model directly. I used New finish in the
inspector to target Opal with a blue palette. Using the same color at
each stop makes the identity test easy to see. The center shell and its
strip belong to Opal. The other two shells have the same base material
values and different names. The rail changes color on each source revision
so a stale image is visible.

The first application could leave Game showing the old surface until
Play. An actor edit now rechecks scene eligibility. A change rebuilds
the scene document. An idle Studio with finishes also checks the model
timestamp twice a second. A fresh instance resolves each named finish
against the loaded material handles. Repeated primitives can share a
handle. A missing name or two distinct handles with the same name
leaves that named finish unapplied and emits an actor diagnostic.

The replacement test changed the GLB on disk while Studio was open.
Moving Opal from index 1 to 0 retained the blue center. Renaming it
Ivory and duplicating the name on a second material both cleared the
tint with the expected Run log message. Restoring the source restored
the finish. Six more replacements passed at 3.5 seconds per pose.
One earlier capture two seconds after a change following Play showed
the new rail and a plain center. No capture showed tint on a neighbor.
These are settled checks. They do not certify every frame during loading.

Removing the component, undo, redo and undo again switched the finish
off, on, off and on. Reimport and cold open with the missing name kept
the assignment and reported the missing name. Undo after a reorder
resolved the current source. Actor history does not restore file bytes.
A replacement preserving the modification timestamp can escape polling.
Reusing the same unique name for a different surface cannot be resolved
from glTF names alone.

The final replacement removed Opal altogether. Port then covered both
the left and middle shapes. The diagnostic and plain appearance persisted
through live replacement, undo, save, cold open and Play. A cold open of
the reordered file also kept the correct tint.

Studio built three Linux x64 exports. In each case the ZIP passed its
integrity check and the packed GLB matched the replacement byte for byte.
Launching from outside the project, all 918 by 792 RGB pixels matched
the corresponding Play viewport for the reorder, rename and deletion.
The idle editor has its own camera and guides. I checked material identity
there separately. This does not prove cross-platform or arbitrary-scene
parity.

## Release measurements

The GPU was a GeForce RTX 5080 Laptop GPU on NVIDIA 620.85.02, Vulkan,
Linux, Core Ultra 9 275HX. The private X11 screen was 3840 by 2160,
matching the panel's preferred mode. The player reported the requested
physical resolution. The 31-actor moving gallery used 4x MSAA, fixed
EV 9.85 and vsync off. All modes used the same optimized runtime with
default features plus finish-trial. Only the cosine process set the
trial environment flag.

Five rounds per resolution rotated the starting mode. Each process
warmed for five seconds and then sampled six seconds. The allocator
walk used separate eight-second samples after warmup. GPU spans are
whole-frame GPU timestamp readbacks. Wall time includes presentation
on the virtual display. It is a poor proxy for native display throughput.
The GPU columns and wall columns are medians of five within-run
percentiles. SD and range describe the five GPU medians. Units are ms.

| Height | Mode | n | GPU median | GPU p95 | SD | Range | Wall median | Wall p95 | Allocated MiB | Reserved MiB |
| ---: | --- | ---: | ---: | ---: | ---: | --- | ---: | ---: | ---: | ---: |
| 1080 | pbr | 5 | 1.332 | 1.851 | 0.015 | 1.321 to 1.360 | 78.1 | 85.2 | 266.864 | 512 |
| 1080 | view | 5 | 1.412 | 1.763 | 0.028 | 1.408 to 1.473 | 77.2 | 84.3 | 266.910 | 512 |
| 1080 | lit | 5 | 1.414 | 1.820 | 0.031 | 1.395 to 1.473 | 76.2 | 85.3 | 266.909 | 512 |
| 1080 | cosine | 5 | 1.489 | 1.896 | 0.044 | 1.410 to 1.511 | 77.4 | 84.3 | 266.910 | 512 |
| 2160 | pbr | 5 | 2.872 | 3.436 | 0.107 | 2.729 to 2.976 | 310.1 | 363.7 | 743.114 | 1024 |
| 2160 | view | 5 | 3.089 | 3.464 | 0.103 | 2.880 to 3.121 | 298.4 | 315.4 | 743.156 | 1024 |
| 2160 | lit | 5 | 3.016 | 3.623 | 0.112 | 2.847 to 3.163 | 311.0 | 322.4 | 743.157 | 1024 |
| 2160 | cosine | 5 | 2.839 | 3.538 | 0.164 | 2.833 to 3.212 | 300.2 | 324.9 | 743.159 | 1024 |

The lit GPU median exceeded ordinary PBR by 0.082 ms at 1080p and
0.144 ms at 2160p. The view and lit medians were close at 1080p.
At 2160p variation overlaps the differences between modes. The 1080p
runs captured 67 to 82 GPU samples each, the 2160p runs 18 to 22.
Individual 4K frames have substantial influence on p95. Each memory
capture sampled the allocator three or four times at 1080p and once
at 2160p. These are sampled allocator peaks. Transient allocations and
total device memory usage cannot be inferred.

The runner checks two NVIDIA process samples before launch, ignoring
the desktop compositor and allowing at most 5 percent combined SM use
from other clients. It waits for other Blockloom players. During each
run it polls for player overlap once per second. The first version also
excluded CPU-only test processes. The later filter checks NVIDIA client
membership for headless tests. Existing exclusions stayed excluded.
A short overlap between polls or a differently named load can escape
detection. Other desktop activity and CPU builds continued. This is a
shared laptop without clock locks or thermal controls.

The three active modes each specialized one finish pipeline in this
scene. View and lit share the same shader and use different uniforms.
Only the comparison process adds LOOM_COSINE. PBR logged zero finish
specializations. These are counts for the extension in this gallery.
Other layouts and renderer variants are outside this count.

## Interruptions

The original development shell's status 143 is consistent with SIGTERM.
Its last complete JSON was written at 03:36:49 local time. There was
no per-player exit record. A release compile also finished just as its
shell recorded TERM at 03:58:48. The journal's first earlyoom termination
in the review window was at 04:07:50. It targeted the Blockloom runtime
compiler and explains the failed recheck at 04:07:51. On another retry
the waiting supervisor recorded SIGTERM directly from its command runner
at 04:09:48. There is no sender record for the original 143.

A later gated release rebuild succeeded. Its executable code section
matched the measured binary. The only two changed read-only data bytes
were line references after formatting. The entire series used the same
preserved player, SHA-256
`6141a7accf94f3788e1b0a83cf24c222e61bf58e472d8c2422177b4455640dac`.

The earlier pilot, contended attempt and unavailable Intel presentation
path are in separate directories. No numbers from those attempts enter
the table. The resumed NVIDIA series logged two display losses, one
player failing to open X11 (101) and one losing its X connection (1).
Both supervising shells returned 143. A separate controlled stop between
runs returned 130 to update the headless-test filter. The same slot
was retried each time. Only runs with valid timestamps, expected pipeline
logs, matching dimensions, completed sampling and exit 0 were accepted.
All 40 timed players and eight memory players returned 0. The final
supervisor exited 0. The event log also retains 25 excluded attempts
flagged for possible overlap. Their data is absent from the statistics.

## Matched footage

The 30-second silent H.264 video uses four 960 by 540 player captures.
It plays 32 key-selected poses per scene forward and back at 12 fps.
This preserves camera, light and wing poses across launches. It cannot
measure live frame pacing, subframe flashes or every history artifact.
The harness checks the world, actors, actions, finish inputs and actual
shader bindings. The opening pose is reapplied to handle delayed startup.
One early grazing sequence contained a startup pose and the capture
shell was terminated. The complete replacement is used here. No adjacent
poses in the final arrays were identical. The measurements below precede
video compression and use 8-bit display values.

| Start | Shot | View vs lit | Cosine vs lit |
| --- | --- | ---: | ---: |
| 0.00 s | Moving key, camera and wing | 0.671 | 0.136 |
| 5.17 s | Brush turns from 54 to nearly 84 degrees | 0.385 | 0.109 |
| 10.33 s | Shutter, one shadowed lamp | 0.091 | 0.020 |
| 15.50 s | Camera distance 19 to 23 | 0.040 | 0.007 |
| 20.67 s | Screen space reflections | Base PBR | Base PBR |
| 25.83 s | A, S, D, S, A in grayscale | Finish disabled | Finish disabled |

The table gives mean absolute channel differences across complete
frames. Empty background dilutes these numbers. On the moving key
the lit ramp changes where color falls on the flask compared with
the view ramp. The cosine curve makes a smaller change. No preference
or perceptual threshold follows from these numbers.

- In the four forward shots the largest positive change in display
  luma over ordinary PBR was 0.716 levels or less. No doubled highlight
  was evident. The shader replaces each point, spot or directional
  contribution with the shadowed term times a bounded RGB factor.
  Indirect light is unchanged. The display comparison alone cannot
  establish linear energy conservation.
- Switching off the last lamp in the shutter pack gave 5,886,377
  pixel samples with exactly unchanged PBR RGB. At those pixels every
  finish differed from PBR by at most one channel level. This includes
  unlit background and excludes penumbra pixels responding to the lamp.
  No finish-specific leak was evident in the sampled views.
- For x in [375,581) and y in [222,290) on the distant pass, mean absolute
  changes between poses were 3.47 PBR, 3.33 view, 3.37 lit and 3.37 cosine.
  The lit and PBR signed changes differed by 0.40 on average, 6 at p99.
  Fine geometry still shimmers. The samples show no clear extra instability
  from the finish. They cannot rule out local flicker.
- The polished floor showed actual SSR. Every attempted finish logged
  fallback and no finish pipeline. Mean absolute differences from PBR
  were 0.652 to 0.655, against 0.654 for a second PBR launch. SSR noise
  remains. The fallback covers the whole scene including the direct view.
- In plain mode the pointer turned left, upright, right, upright and left
  against the fixed scale. The shape and direction were distinct in
  grayscale. The repeated A and S frames were each byte identical.
  This is an input and image check. No human playtest was conducted.

## Evidence

All paths below are local to this worktree under `target/pass`.
The generator and harnesses are tracked. Large recordings, builds and
individual logs remain outside Git.

| Path | Evidence |
| --- | --- |
| film/comparison.mp4, film/metrics.json | Four-way video, pose checks and differences |
| film/*.png, film/*.pack, film/*.log | Still images, authored scenes and runtime logs |
| film/*.npy.zst | Lossless raw frames, decompress with zstd |
| cue.png, slots.png | Plain mechanical indicator and source replacements |
| Beacon, source, live-*.png, cold-*.png, undo*.png | Studio project, GLBs, reload and history |
| out-*, play-*.png, export-*.png, parity.txt | Standalone builds and viewport comparison |
| timing/events.jsonl, timing/verified.json | Attempts, process exits and accepted records |
| timing/*/stats.json, timing/*/player.log | Frame data, timestamps, memory and specializations |
| interruptions.txt, final-build.log | Termination chronology and release recheck |

## Recommendation

Merge the optional fixed-exposure opaque forward path for desktop with
the documented exclusions. Keep the ordinary surface as the default.
Retain the directional view ramp as the decorative control and the
light-dependent ramp for direct response. There is no compelling gain
here from cosine easing. Keep it behind the comparison flag. None of
these tests supplies spectra, phase, film measurements or polarization
states. Keep those proposals deferred.

The tests do not qualify traced reflections, dynamic render changes,
arbitrary plugin access to the camera meter, mobile or web. Other GPUs,
operating systems, full workspace regression and human review remain open.

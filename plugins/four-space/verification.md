# Four space verification

The evidence here covers an optional native desktop component, two games
and a section lab. See [the study map](study-526.md) for the limits on
what can be inferred from them.

## How to repeat the checks

From the Blockloom root prepare the dependencies, Studio, shell, runtime
and sealed package as in the [guide](README.md). Use the same source revision
for all binaries. Use a fresh data directory and a private graphical session
for the interactive tests. These commands use Python 3 and the release
plugin with a local editor. No existing project needs to be edited.

Build looks for the platform player separately from the Studio preview
process. For the Linux x86-64 setup used below, stage a matching player
in a new folder before using `--export`. Run the rest in the same shell.

```sh
cargo build --locked --release -p blockloom-runtime --bin blockloom-runtime --no-default-features --features plugins,multiplayer
export BLOCKLOOM_PLAYERS="$(mktemp -d)"
mkdir "$BLOCKLOOM_PLAYERS/x86_64-unknown-linux-gnu"
cp target/release/blockloom-runtime "$BLOCKLOOM_PLAYERS/x86_64-unknown-linux-gnu/"
```

Run the domain tests, shell checks and measurements with

```sh
cargo test --locked --release -p blockloom-four-space
cargo clippy --locked --release -p blockloom-four-space --all-targets --no-deps -- -D warnings
cargo run --locked --release -p blockloom-four-space --example targets -- target/plugins/com.blockworked.fourspace
python3 plugins/four-space/samples/verify.py --play
python3 plugins/four-space/samples/catalog.py
python3 plugins/four-space/samples/test_capture.py
python3 plugins/four-space/samples/build.py /tmp/four-games --export
cargo run --locked --release -p blockloom-four-space --example scaling -- 180
cargo run --locked --release -p blockloom-four-space --example motion -- 180
python3 plugins/four-space/samples/benchmark.py /tmp/four-cost --baseline --trace --linux-player target/release/blockloom-runtime
just prune-target
```

The sample builder starts from a normal project with ordinary assets,
a camera, lighting, an empty actor, a component and input actions. It uses
the public shell to apply each command in the JSON recipes, create block
strands and generate the script asset. The only application code written
directly into a project is the actor's editable Rust script. Each sample
is closed before a fresh process opens it, inspects the component and
optionally runs Build. Use a new folder for each run.

During the final rebuild an install failed because the Studio and standalone
shell builds sealed the same manifest keys in different orders. The package
builder now supplies sorted keys including the file map before sealing.
Two successive seals matched the original standalone package byte for byte.
An install against the populated cache then succeeded with the same version.

## Correctness envelope

- `tests/kernel.rs` checks the signs of the six planes, compound transforms,
  inverses, simultaneous rotations, drift, invalid poses and simultaneous
  movement. The separate oracles exercise 12000 slab sweeps and 8000 ball
  sweeps. `tests/oblique.rs` compares the oriented box test with feasibility
  on the original box features, in both orders, including nearly parallel
  cases. These are deterministic trials, without a proof for arbitrary inputs.
- Straight translation checks relative displacement on one time interval.
  Cardinal whole-centimetre boxes compare rational time bounds using integer
  products. The rounded case partitions at box faces and checks each quadratic
  minimum with integer signs. The other box sweeps include mixed triples
  from both bodies. Float tests use a 0.000001 cm clearance guard. Unresolved
  near contact is Unknown. In particular a near graze at an arbitrary angle
  may block a move that would succeed on cardinal whole cm geometry.
- For a turn, subtract the part of the child offset that stays fixed
  in the turn frame. The orbit of the remaining offset plus a bounding
  ball for the entire leaf gives a conservative radius. Sweep that bound
  with the root and pad it outward by 0.001 cm. Use coordinate bounds
  only to discard disjoint pairs. A separate test transforms 99,072
  corners through two parents for local and world turns and translations.
- Remaining pairs check midpoint separation against a bound on how far either entire
  leaf can travel. Subdivision has 4096 evaluations shared across the request.
  An unresolved half interval below 0.00001 of the request or exhausted
  budget gives Unknown. Inconclusive and penetrating requests leave the
  previous pose intact. No solver time, slide response or first contact time
  is inferred from the order of the scan.
- `tests/peg.rs` drives the same parts as the projects. It covers the shaft
  and grip hitting after the tip clears, an instant 620 cm crossing request,
  tangency at W 69, returning to W 0, the seat, reset, the XYZ control, grip
  recovery and the gate that rejects an upright key. Turning and translating
  both use physical tests. The lookup comparison has no role in gameplay.
- `tests/render.rs` decodes the real vertex streams, checks edge incidence,
  signed volume, winding, normals, source planes, material coordinates and
  slot retirement. The box oracle differentiates the clipped hypervolume
  by inclusion and exclusion. The ball oracle uses `sqrt(r² - d²)`.
  A cardinal closed end face can still be a solid section. A point, line
  or plane has no opaque volume. Corner distances within 0.00000001 cm
  are treated as on the plane. A positive ball gap below that tolerance
  has no triangles. The GPU uses float vertices in metres.
- `tests/view.rs` checks occlusion, refusal of ties, matching the drawn
  front to the analytic front and lifting the section hit into both part
  and world coordinates. The lab test sweeps all 321 integer offsets at
  each of seven tilts with hints alternating. A fresh pick rechecks the
  source generation and the click ray. This is a domain-specific tool.
  It does not read the displayed GPU frame or test unrelated 3D actors.
  Do not infer click certainty across a changing frame or camera.
- `verify.py` checks editing, undo branches, typed material references,
  selection, cold reopening, Play and Stop, and refusal before Play and
  Build for a bad shape, non-unit owner, parented owner or duplicate owner.
  `catalog.py` reads every declared block from the sealed package and runs
  it in a block strand and again from an actor script. It requires actual
  calls with zero plugin errors in both runs. Numeric oracles are separate.

## Motion recordings

Record the exported Sections player at its native 960 by 720 size with
guides off, no cursor and a lossless RGB recording. The checker uses
FFmpeg and NumPy. On Linux one suitable capture command for an isolated
display with the player at the upper left is

```sh
ffmpeg -f x11grab -video_size 960x720 -framerate 60 -draw_mouse 0 \
  -i "$DISPLAY"+0,0 -t 12.3 -c:v ffv1 -level 3 -pix_fmt bgr0 sweep.mkv
python3 plugins/four-space/samples/check_capture.py sweep.mkv
```

1. Press A. Hold E to +160 cm, begin recording, then press Space. Let the
   sweep reach -160 and return. Check with no flags.
2. Press A. Hold T to +55 degrees, start recording and hold Y to -55,
   then T to +55, at offset zero. Check with `--tilt`.
3. Press A. Tap T for a 5 to 18 degree tilt. Hold E to +160 and record a
   sweep with Space, as in the first run. Check with `--oblique`.
4. For an extra texture test, duplicate the project, select Globe, then
   choose Material. Set the image to `assets/weave.png`, the plane to XY,
   the period to 55 cm and roughness to 55 percent. Turn Globe by 30
   degrees in XW. Save and rebuild. Repeat step 3 with `--oblique --woven`.

The two rulers encode the requested view without using mesh vertices.
For each recorded frame, a pixel-center ray oracle predicts the sphere
and intersects the tesseract's eight authored half spaces. It allows one
pixel at the silhouette. For box pixels farther out it checks all four
sample positions used by this 4x MSAA run. The second box oracle intersects the ray with the XZ slabs
and tests the remaining Y interval against the two W ranges after rotation,
masking the nearer post. It checks the two colors, the ray label and the
marker in front of the boxes. On well-covered face interiors it
also compares brightness on predicted texture seams against a control
shifted a quarter of a tile. This is an aggregate texture check. It cannot
certify every texel, font, GPU frame, contact or hardware configuration.
Repeated frames count as frames, so distinct ruler values matter too.

For a separate stopped Studio check use the default dark theme at scale
one. Resize the window to 1240 by 920. Open Game and the bottom Four space
dock, hide the grid and choose Pick 4D section. Keep the viewport at
708 by 446 at (224, 222). Select LightBar, level the slice and hide hints.
Record a lossless 30 Hz RGB drag through the center to both sides beyond
W +/-155 and back, holding briefly at each end. Run
`python3 plugins/four-space/samples/check_studio.py studio.mkv`.
The checker masks the focus cross and selection brackets. It independently
intersects rays in the smaller viewport. For every frame it requires a
single whole-centimetre offset consistent with all four silhouettes and
the recent slider range. It allows two cm for the slider knob's display
rounding, up to 19 frames behind, and a one-pixel contour band. It also
checks for the dock shifting under the pointer. This is a continuity test.
An interval of indistinguishable sections cannot establish the exact
displayed revision or latency.

For the cold image check, save the same project at -165 cm and relaunch.
Start recording with no projected hints. Jump directly to 0, then +164,
then back to 0 cm using the slider, pausing after each jump. Use
`python3 plugins/four-space/samples/check_studio.py --cold cold.mkv`.
The only allowed sections are empty and within four cm of center. This
distinguishes a missing surface from a legitimate intermediate section.

## Measured scope on Linux x86-64

A release plugin ran with a matching development Studio and runtime,
using a private X11 display on a Core Ultra 9 275HX and RTX 5080 Laptop GPU
with the NVIDIA 620.85.02 Vulkan driver. Tests below are scoped runs.
The main workspace was not exercised as one suite.

| Check | Observed |
| --- | --- |
| Four space release tests | 44 passed. All targets passed Clippy with warnings denied. |
| Cold shell Play | 31 Clamp parts, 33 Passages parts, 10 lab parts. Respective Play sessions advanced 117, 111 and 105 plugin ticks, then Stop restored the inspected sources. A regular 2D game and a regular 3D game reported no plugins. |
| Block and script parity | 56 distinct operations through the canvas and all 56 through native actor scripts. |
| Plugin API, host and app | 85 API tests, 2 host target tests, 29 host world tests and 12 app plugin tests passed. |
| Studio and Hub | 521 passed. The ignored pointer-grab test passed on a separate private display. The publishing harness and sound device tests stayed ignored. |
| Core golden, physics gate and simulation | 13 passed, including ordinary 2D and 3D round trips. The golden file regeneration command was ignored. |
| Runtime | 127 selected dimension, world, plugin, mesh and array tests passed. Four ignored GPU readbacks passed in a separate run. The manual sensor publication benchmark was skipped. |

The runtime filters were `plugin_meshes::`, `dim2::`, `dim3::`,
`world::tests::`, `plugins::tests::` and `plugin_arrays::` with
`--no-default-features --features plugins,multiplayer`. The GPU rerun used
`--ignored` with `plugin_arrays::` and the mesh handoff readback test.

The sealed package advertises Linux x86-64 only. The manifest check used
Build's target predicate. It refused Web and Android for lack of a portable
module and Windows x64 and macOS arm64 for lack of a matching library.
Direct Build attempts for other desktops and Web stopped earlier at missing
platforms or players. None of those platforms was launched. A separate
older Linux player from the `30e533ca` worktree exited with status 1 on
the lab export, identifying `edit_scene_component` as unknown. This tests
one old player, without claiming general old editor compatibility.

## Studio and desktop runs

The Studio checks used a private window with a keyboard and mouse. A new
scene accepted a box, a copy at another W, projections, reveal, a combined
XW and YZ rotation, a viewport pick, local placement, slider movement,
undo, redo, save and reopening. A separate ball edit changed radius 55 to
83 and Fixed to Moving. Undo restored Fixed, redo restored Moving and a
new editor process read radius 83 and Moving. A drag from -72 cm through
both ends of the lab to -2 cm took one toolbar Undo. Redo restored -2.
A second drag to +72 cm had a separate Undo and Redo. Selecting Coral,
saving and reopening preserved the selection, hit and +72 cm offset.
Initially Studio treated slider focus as typing and swallowed shortcuts.
With the fix, Ctrl+Z and Ctrl+Shift+Z restored -72 and -2 in a fresh drag
without moving focus. Right moved one cm to -1. Ctrl+Z and Ctrl+S then
saved -2, confirmed in the scene file.

One live test found that applying a double turn while still editing the
second angle missed its value. Two clicks with XW 45 and YZ 30 produced
90 and 30 degrees. After reading the active fields on Apply, one click
saved 45 and 30 and the second produced 90 and 60. Undo and redo showed
the first and second orientations. A fresh process reopened the latter
with Tesseract selected at slice +72. Multiplying independent XW and YZ
matrices into the original basis matched both saves to within 1.2e-16
per entry. These angles are increments in the world frame.

In the final Blank workflow, Add box placed First at (-140, 0, 0, 0).
Duplicate offset it by (280, 0, 0, 90) cm. The stored Second had center
(140, 0, 0, 90) and both had half sizes (95, 85, 60, 32). Show projections
drew the hidden box as a wire. Reveal selection exchanged the wire and
the solid. With projections off a cold reopen, Play and Stop each showed
only the right box at +90 cm. The saved selection remained Second.

Both games ran after reopening in Studio, including from copies of the
delivered projects with the local script build directory removed. Both
were also played from freshly extracted Linux x64 Build archives outside
the checkout. The desktop runs used the release runtime, interpreted blocks,
the installed native plugin and the compiled actor script in the game.
The extracted player and plugin matched the built binaries byte for byte.
The pack did not contain the checkout path. Each run used the game's
directory, a fresh process and a separate data directory. A final comparison
checked all 37 files in the three archives against the extracted copies.

- In Clamp the XYZ comparison stopped at X -120. W input had no effect.
  Back in 4D a lift to W 60 let the tip clear but the shaft stopped at X -85.
  At W +120 the handle could be released off slice, found with F and
  grabbed with G. The tool crossed the peg and stopped at the upper W
  constraint at X 325. Space centered it and D seated the tip at X 356,
  W 0. R restored X -320 and the grip.
- In Passages the first passage ended at the red wall. After backing up,
  moving from W -200 to +200 exposed the blue passage. The upright key
  stopped at X -80. A 90 degree YW turn in free space allowed traversal.
  At X 335, W +200 the key intersected the receiver. Reset restored
  X -320, W -200. Both wins used input events, without writing a pose.
- A separate ordinary 3D comparison used a sphere, cuboid and ground plane
  with the same light and camera, with and without an empty Four space
  component. The two 960 by 720 exported player images were byte-identical.
  A fresh ordinary 2D project with a rectangle also exported and displayed.
- For an independent control, build the runtime from a clean archive
  of local master `9717fa24` and from the branch in the same development
  profile. For each game, copy the same desktop export to two temporary
  folders and substitute the corresponding `.blockloom-player` there.
  Both players launched each ordinary game. The 3D image from the branch
  matched the master PNG byte for byte. The separate 2D pair also matched.
  The player binaries differed and only the branch included the new
  command. Both emitted the existing Bevy schedule warning about redundant
  edges. Rebuilding both ordinary games and the empty-component comparison
  with the release player reproduced the same PNGs. This checks two static
  views on one adapter, without proving equivalence of arbitrary scenes.

For the lab at offset +160, toggling projections changed 6921 pixels. None
of the 28200 pixels on a sampled part of the plinth changed, nor did the
bottom readouts. The wire projections did not cast visible shadows there.
Holding the pointer over the projections reported a gap.

## Stopped preview

A 527-frame Studio drag initially found 85 frames with inconsistent
sections. A texture went missing on preview replacement. The Assets
button also disappeared during edits, moving the slider by 29 pixels in
207 frames. Keeping ready tiled images across preview restarts reduced
the section errors to zero over 542 frames. The slider still moved on
185 frames in that intermediate version.

A separate 180-frame recording started with every solid outside the
slice. Two frames showed the ball without the textured box on first
appearance. In the next run the plugin requested off-slice repeating
images at world start. Zero of 180 frames had inconsistent sections.
Both controls still had nine frames with a shifted slider. This check
starts after the editor has loaded. The image service is asynchronous,
so the test does not qualify an immediate jump on a slow device or an
image being reimported.

With the panel held steady, both tests passed together. The continuous
drag had 542 frames, 99 slider readings and 73 distinct silhouettes. The
cold test had 180 frames. No frame in either run showed displacement or
an inconsistent section. For the drag the minimum age consistent with
the pixels was three frames at p95 and at most seven frames. For the
cold jumps it was two frames at p95 and at most nine frames. These are
lower bounds on preview delay at 30 Hz.

Repeating both checks with the final keyboard and form changes found zero
slider or section errors in another 542 drag frames and 180 cold frames.
There were 99 slider readings and 60 silhouettes on the drag. Minimum
consistent age was three frames at p95 and at most five. The cold check
saw all three changes with a maximum of four frames.

## Front surfaces and material coordinates

Three lossless recordings of the exported Sections game covered 1872
frames. An additional 738 frames came from the woven Globe variant
with the same release runtime and plugin. All four checks found zero
missing or extra pixels outside their tolerance bands, no ray label
errors and no missing front marker. Contrast is the mean intensity
difference at the predicted seams and in the shifted control. The
sample count refers to pixels on seams across distinct observed poses.

| Recording | Frames | Distinct readings | Box seam samples | Contrast | Shifted |
| --- | ---: | ---: | ---: | ---: | ---: |
| Offset, level | 738 | 277 | 77401 | 19.30 | -2.06 |
| Tilt at offset 0 | 396 | 92 | 63699 | 19.78 | -2.15 |
| Offset at 15 degrees | 738 | 295 | 77910 | 19.76 | -2.04 |
| Offset at 13 degrees, woven Globe | 738 | 248 | 68278 | 19.37 | -2.03 |

The first pixel-center check of the fourth clip reported seven extra
Coral pixels in each of two frames and one Violet pixel in each of three
frames. At W 117 the rays at (630 + 5/8, 360 + 7/8) see Coral just
behind the post. At W -124 the sample at (730 + 3/8, 338 + 1/8) sees
Violet. Each of the 17 flagged pixels had exactly one covered sample.
`test_capture.py` checks both examples and rejects an uncovered pixel,
a hole and a stale surface. The earlier four recordings also passed the
revised checker.

The extra Globe check measured 68583 seam pixels with contrast 12.77
and a shifted control of -0.80. An early version confused the smooth
brightness gradient with weak texture contrast. Subtracting the local
mean before measuring fixed that error. With the final checker a plain
ball failed the woven test as intended, with contrast 0.00 and a shifted
control of -0.01.

Ten exported player pointer readings at offsets of zero and YW tilts of
0 and 55 degrees matched an independent pinhole calculation to within
0.0044 cm per component including display rounding. This used integer
pointer positions, the lab's authored camera and a 75 degree vertical field
of view. For example, at pixel (654, 412) and +55 degrees the ray hit
Violet at (255.11, -35.25, 75, -50.34) cm. At (630, 389) on the same view
it hit LightBar at (205.87, -9.38, 110, -13.4) cm in front of Violet.
Above the horizon the stock 3D pointer may have no ground crossing.
The lab treats its fallback (0, 0) as ambiguous, including a true crossing
at exactly that point.

A deliberate copy at the same pose as Tesseract exercised a co-front
ambiguity. The first build logged repeated failures while the button
was held. The corrected build returned Ambiguous without a plugin error.
Moving the held pointer to Globe recovered the hit and its coordinates.
Studio Play also displayed pointer hits during a tilt, gaps and projections.

## Motion query cost

The release motion example uses the same dry-run operations as blocks
and scripts. Two rigid groups carry evenly spaced leaves. The benchmark
includes request decoding, candidate validation, pair tests and the answer.
Each cell below is p95 milliseconds over 180 calls after eight warm-ups.
There is no graphics, simulator or plugin process in these numbers. The
number of possible cross-group pairs is 1, 16, 256 and 4096 respectively.
An Interior result can stop the scan early.

| Query | Result | 2 | 8 | 32 | 128 |
| --- | --- | ---: | ---: | ---: | ---: |
| Cardinal boxes | Clear | 0.00107 | 0.00553 | 0.05145 | 0.65074 |
| Balls | Clear | 0.00117 | 0.00636 | 0.06374 | 0.88030 |
| Oblique boxes | Clear | 0.00115 | 0.00690 | 0.06596 | 0.84943 |
| Tangency | Touch | 0.00127 | 0.00632 | 0.05250 | 0.65108 |
| Relative motion, clear | Clear | 0.00141 | 0.00596 | 0.05213 | 0.68148 |
| Relative motion, hit | Interior | 0.00146 | 0.00370 | 0.01469 | 0.05960 |
| Translation with turn | Clear | 0.00110 | 0.00374 | 0.01760 | 0.09713 |

The two moving group controls agree in XYZ and W coverage. They differ
in shared time. W first touches at half time. X overlap ends at three
eighths in one case and three quarters in the other. Only the second
crosses. During the 90 degree YW turn the two W half widths sum to at
most 6 sqrt(2) + 6 cm, always below the 20 cm center gap. The initial
implementation spent its subdivision allowance on distant pairs. It
returned Unknown for 128 parts at 5.89 ms p95. The conservative envelopes
ruled out all those pairs, giving Clear at 0.097 ms. For the separate near-gap
case in `tests/kernel.rs` the budget still has to stop the request.

## CPU cut and transfer cost

The release example uses the plugin's own command, packing, serialization,
decoding and mesh or instance validation. Values are p95 milliseconds over
180 changing offsets after eight warm-ups. They exclude the Bevy world,
script, GPU, display and process isolation. The scenes are resident.
Each ball has 2208 triangles. The dense oblique boxes start at 20 triangles
each. The two sparse cases have only one visible solid.

| CPU workload | 1 | 8 | 32 | 128 |
| --- | ---: | ---: | ---: | ---: |
| Cardinal box | 0.0022 | 0.0133 | 0.0536 | 0.2206 |
| Oblique box | 0.0107 | 0.0489 | 0.1764 | 0.6789 |
| Untextured ball | 0.0023 | 0.0068 | 0.0247 | 0.0946 |
| Sparse boxes | 0.0018 | 0.0044 | 0.0159 | 0.0654 |
| Sparse oblique boxes with hints | 0.0101 | 0.0132 | 0.0272 | 0.0818 |
| Balls with the same UV chart | 0.1255 | 0.1310 | 0.1513 | 0.2644 |
| Balls with distinct UV periods | 0.1267 | 1.0259 | 6.2333 | 28.5914 |

The cardinal and hidden guide cases can reuse unchanged surfaces.
With 128 parts and hints the first submission used 4684642 bytes,
followed by at most 2766 per update. With 128 identically textured balls
the maximum update fell from 13582531 bytes before chart sharing to
110613 bytes. Changing the period for every ball deliberately defeats
sharing and cost up to 13631109 bytes, because every step sent each whole
sphere again. The integration review below replaced that with new texture
coordinates only. The 128 part admission bound is not a frame guarantee.

## Exported frame cost

A separate run used 29 freshly built Linux x86-64 desktop games. Every
player was checked byte for byte against the release binary before launch.
The workload makes no ray queries. Each ran under Xvfb on the same Vulkan adapter at 960 by
720 with 4x MSAA, integrated server, VSync off and mesh tracing on. The
player sampled five seconds after three seconds of warm-up. In total it
reported 5231 frame samples and 5231 GPU samples. Each trace advanced
ticks, registered no plugin errors and installed no physics meshes.
An earlier run before the final picking and preload changes recorded 5032
frames. One private display stopped mid-series in that run. The partial
trace was discarded. The final run used one uninterrupted display.

The table gives p95 frame interval in milliseconds. The last three columns
are p95 main thread, fixed simulation and GPU times at 128 parts. In the
baseline row they apply to zero parts. These distributions overlap and
are not additive. The desktop workload has smaller objects, radius or
half size 15 cm, to fit the grid on screen. Its script moves the offset
one cm per tick in the interval -12 to +12. The control uses an empty
tick script without the component.

| Workload | 1 | 8 | 32 | 128 | Main | Fixed | GPU |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Empty scene, 0 parts | | | | | 2.12 | 0.65 | 0.274 |
| Cardinal boxes | 30.62 | 29.99 | 29.87 | 29.50 | 3.36 | 1.81 | 0.355 |
| Oblique boxes | 29.29 | 31.67 | 29.45 | 32.53 | 5.15 | 3.31 | 0.363 |
| Balls | 32.21 | 29.26 | 28.88 | 28.07 | 3.53 | 1.42 | 0.455 |
| Sparse boxes | 27.94 | 28.31 | 28.04 | 27.55 | 2.74 | 1.31 | 0.345 |
| Sparse oblique with hints | 28.23 | 27.80 | 41.53 | 28.48 | 2.97 | 1.42 | 0.406 |
| Balls, same UV chart | 27.92 | 27.88 | 30.18 | 29.64 | 3.99 | 1.87 | 0.450 |
| Balls, distinct periods | 28.99 | 29.72 | 37.25 | 119.96 | 114.28 | 104.79 | 0.937 |

The empty scene took 28.17 ms per frame at p95. Short runs on a busy
machine and a virtual display cannot isolate incremental display cost.
One ball in the last two rows is the same workload. The difference
illustrates run-to-run noise. Do not treat the lower intervals as a speedup.

At 128 balls both textured runs submitted 282624 triangles in the main
opaque pass. The originals are hidden prototypes, so the mesh trace's
visible source count alone cannot measure drawn instances. With distinct
periods the game averaged 10.34 frames per second and advanced 168 ticks
over the sample. It fell behind real time. Reusing one chart yielded
36.07 frames per second and 301 ticks. The earlier run saw 122.72 and
28.68 ms per frame at p95 respectively. Matching style and mapping matter
more than triangle count here. Neither this nor the GPU time by itself
qualifies a 60 Hz release budget.

## Integration review of the distinct mapping cost

The rows above predate this change. A section of a mapped ball keeps its
sphere, so only its texture coordinates differ from one offset to the next.
The `mesh_uvs` effect sends those and leaves the geometry, material and
copies in place. A chart that changes image, tint or roughness still sends
the whole mesh. `examples/scaling.rs` measured 128 distinct periods at
1533171 bytes and 1.95 ms p95 per step, against 13631109 bytes and 28.4 ms.

Exported games compared both versions in turn, three rounds each, on an RTX
5080 Laptop at 960 by 720 with 4x MSAA, VSync off, a focused window, three
seconds of warm-up and five of sampling. The display was a private Xwayland
on the GPU rather than Xvfb, whose own p95 interval is near 29 ms with an
empty scene. Other work ran on the machine. Values are the range of p95
milliseconds over the rounds.

| 128 textured balls | Frame | Main | Fixed | GPU |
| --- | ---: | ---: | ---: | ---: |
| Same chart, before | 2.78 to 4.81 | 2.03 to 3.12 | 0.94 to 1.23 | 0.43 to 1.22 |
| Same chart, after | 2.57 to 4.62 | 1.89 to 3.00 | 0.81 to 1.04 | 0.43 to 0.45 |
| Distinct periods, before | 101.18 to 125.33 | 96.50 to 119.29 | 88.29 to 108.00 | 0.78 to 1.99 |
| Distinct periods, after | 14.02 to 15.03 | 7.00 to 7.81 | 4.50 to 5.04 | 0.45 to 0.47 |

Holding the offset still with the same meshes, materials and draws took 2.4
to 2.6 ms before the change, so drawing was never the cost. Each step took
longer than its 16.67 ms tick, and catching up then ran several per frame. A
held offset drawn by both versions matched pixel for pixel.

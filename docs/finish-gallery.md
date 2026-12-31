# Lustre

## Finish a surface

Select a 3D actor, then Inspector > Material > New finish. Turn on Keep finish.
On a model, choose the original glTF material name or type it exactly.
A blank name targets all supported slots, or the ordinary actor surface.
An explicit slot wins, even at strength zero. Repeated uses of one named
material share a setting within that actor. Use unique names in the source
file. Keep names stable on reimport. A missing or ambiguous name cannot
select a new slot by index. Renaming or reusing a name needs manual review.

Set Face, Transition and Edge as sRGB colors. Middle stop moves the
transition along the ramp. White leaves a channel unchanged. Dark colors
attenuate direct light. The preview strip shows the multiplier on a smooth
plane for a lamp sweep. The result on the model also depends on its
roughness, base color, normals, visibility and every light.

- For glazed pottery start at strength 0.8, light influence 0.75,
  directional sheen 0 and middle stop 0.2. A little pink at the edge
  separates the silhouette from the cool transition.
- For brushed metal set directional sheen to 1. Rotate Local XY angle
  across the grain. The direction belongs to the mesh, independent of UV
  charts. The two ends of the axis are equivalent.
- Light influence 0 is decorative view color. At 1 the ramp follows
  view and lamp together. Both tint only direct illumination.

Apply and inspect in Game. Move a lamp or orbit the camera, then Play.
To add a second slot reopen New finish. To remove one, uncheck Keep finish
and Apply. Undo restores the component. Zero strength keeps the settings.
Material asset > Save as new asset makes a separate file. Use material
links the complete surface. Reimport refreshes the selected linked copy
and keeps its overrides. Copy finishes only replaces the finish list
without linking the file or changing the base. Apply to asset changes
the shared file. Undoing an actor edit does not erase files.

Use fixed exposure and opaque forward PBR on desktop. Projection, graph
effects, tiles, 2D and other unsupported paths keep their own appearance.
The imported model owns its own base maps. Keep important cues in geometry
and controls. See [rendering](architecture/rendering.md) for exclusions.
Set BLOCKLOOM_PLAIN_MATERIALS=1 before launch to compare base PBR.

## Run the comparison

From the checkout with Python 3 and the normal Blockloom toolchain, use a
new output directory. The optional final argument creates a desktop build.

```sh
just prepare-patched-deps
cargo build --locked -p blockloom --bin blockloom
cargo build --locked -p blockloom-runtime --bin blockloom-runtime
cargo run --locked -p blockloom-core --example finish_lab -- /tmp/lustre "$PWD/target/debug/blockloom-runtime"
target/debug/blockloom /tmp/lustre/Lustre
target/debug/blockloom-runtime --play /tmp/lustre/Lustre/lit.pack
```

A, S and D turn the raised ivory pointer to the left, center and right.
The fixed scale stays still. On fixed poses, use 2 to cut close, 3 for a distant view and 1 to recenter. The wing, camera and key lamp move on a loop.
Compare lit, view, pbr and zero packs. For fixed poses append -0 through
-11 before .pack. Debug players can set BLOCKLOOM_COMPARE_COSINE=1 to
try cosine easing with the same light, direction and palette inputs.
BLOCKLOOM_TRACE_FINISH=1 logs the actual slot bindings and pipeline defs.

On a private X11 display at least 1920 by 1440 with xdotool, numpy and
Pillow, run the following commands separately with no other benchmarks.

```sh
python3 blockloom-core/examples/finish_lab/review.py target/debug/blockloom-runtime /tmp/lustre/Lustre /tmp/lustre/images
python3 blockloom-core/examples/finish_lab/review.py target/debug/blockloom-runtime /tmp/lustre/Lustre /tmp/lustre/motion --sequence
python3 blockloom-core/examples/finish_lab/review.py target/debug/blockloom-runtime /tmp/lustre/Lustre /tmp/lustre/stress --stress
python3 blockloom-core/examples/finish_lab/review.py target/debug/blockloom-runtime /tmp/lustre/Lustre /tmp/lustre/timing --profile
python3 blockloom-core/examples/finish_lab/review.py target/debug/blockloom-runtime /tmp/lustre/Lustre /tmp/lustre/memory --memory
```

The larger native still is a sampling comparison. Its box reduction is
in display space and its residual error is unknown. Do not treat it as
a linear-light reference or a quality threshold. GPU timing uses the
runtime timestamp queries, separate from delivered frame intervals.

Start with a clean environment and leave the display to the runner.
The script resizes and focuses each new player. Use a fresh directory per
run. For a continuous player with repeatable steps, sequence mode drives
Dolly, Sweep and Silk together with keys qwertyuiopkl. The same key selects
the same pose in each mode. The regular packs animate continuously.
The stress run writes modified packs in its own directory. The allocator
walk runs separately from the timing pass. See [validation](finish-validation.md).

## Pre-merge review

Use a private, empty 3840 by 2160 X11 display. The trial feature keeps
cosine available for an optimized comparison. It is off by default.
Generate the gallery above with target/lustre as the output directory.
Run capture and timing separately. Start with an unused output directory.
The capture uses Pillow with DejaVu Sans, NumPy, xdotool and FFmpeg with
libx264. Allow about 1 GiB for the raw frames.

```sh
cargo build --locked --release -p blockloom-runtime --bin blockloom-runtime --features finish-trial
python3 blockloom-core/examples/finish_lab/footage.py target/release/blockloom-runtime target/lustre/Lustre target/pass/film
python3 blockloom-core/examples/finish_lab/measure.py target/release/blockloom-runtime target/lustre/Lustre target/pass/timing
```

For an idle Intel adapter select its Vulkan ICD and pass the matching
`--rc6 /sys/class/drm/card1/gt/gt0/rc6_residency_ms` to measure.py.
Check the render device and card number first. Without this option the
runner checks NVIDIA device 0. Keep other tests off the measured GPU.
For an interrupted series preserve the output directory and event log.
After the old player exits, pass the same arguments plus `--resume` to
reuse only verified runs. Keep hardware, settings and gallery unchanged. Five rounds rotate which mode goes first.
The table reports the median of the five medians, median of the five
95th percentiles and sample deviation of the five medians.

## Check a model replacement

Run `python3 blockloom-core/examples/finish_lab/forms.py /tmp/beacon --beacon`.
In a fresh 3D project import initial.glb, assign it as a model look and
put a blue finish on Opal. In Game the middle shell and its top strip
should tint. Replace the imported file at the same path while Game is
idle. Wait for the bottom rail to change and the model to settle.

| File | Rail | Expected result |
| --- | --- | --- |
| initial.glb | Gold | Blue center only |
| reorder.glb | Green | Blue center still, Opal moved from index 1 to 0 |
| missing.glb | Blue | Opal renamed, missing Opal in Run log |
| removed.glb | Pink | Opal removed, no tint on the merged surfaces |
| duplicate.glb | Red | No finish, ambiguous Opal in Run log |

Repeat the green revision after the red one. Remove the finish and undo.
Save and reopen. Check Play and a new desktop build from each of the green
and blue revisions. Undo changes the component, leaving the external model
file in place. File polling relies on a changed modification time. Use
a fresh timestamp when replacing the source.

See the [release checks and limitations](finish-premerge.md).

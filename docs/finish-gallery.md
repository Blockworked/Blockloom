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

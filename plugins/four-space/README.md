# Four space

Four space is a native Blockloom plugin for bounded Euclidean XYZW scenes.
A 3D camera looks into a movable three-dimensional slice. Move the slice
to find a hidden part, or move the actual part along W to clear an obstacle.
Those actions change different things.

## Start in Studio

Use matching editor and player builds from this branch. The plugin runs local
native code. Only install packages you trust. From the repository root, run

```sh
just prepare-patched-deps
cargo build --locked -p blockloom --bin blockloom
cargo build --locked -p blockloom-runtime --bin blockloom-runtime --no-default-features --features plugins,multiplayer
just four-space-samples /tmp/four-examples
target/debug/blockloom /tmp/four-examples/Clamp
```

Use a new output folder on each run. Append `--export` to the samples
command to also run Build for the host desktop. Append `--level Blank`
to make a clean scene with the plugin already attached. The other choices
are `Clamp`, `Passages` and `Sections`. The three samples are independent
editable projects. You can open them from the Hub and press Play.

To add the capability to an existing game, run `just four-space-plugin`.
Install `target/plugins/com.blockworked.fourspace` as a folder in Plugins.
Use **Create 4D scene** in the **Four space** panel and choose one empty
actor at the origin of a 3D scene. Keep that actor at identity, without
parent, physics or Persist. Remove its Look if it has one. Edit the parts
in the panel. Ordinary 2D and 3D projects need no plugin.

1. Choose **Add box** or **Add ball**. Give the part a unique ID. Enter
   centimetres for local XYZW, box half sizes or radius. Fixed parts
   block motion. Moving parts travel with their root. Sensors are visible
   and queryable but do not block.
2. Select a row. **Duplicate** copies one part, including its material,
   with a local offset. **Parent** preserves world pose. Use the same role
   for every part of a compound. **Role** changes that whole group. Use
   **Dimensions** for a box and **Radius** for a ball. **Position** changes
   a local translation.
   **Turn** applies a world or local rotation in degrees. An XW turn sends
   +X toward +W. For a simultaneous double turn use disjoint planes such
   as XW and YZ. A zero second angle gives a single turn.
3. Drag the slider or enter a slice offset. **Turn slice** rotates the
   observation frame about an object or the origin. **Reveal selection**
   puts the selected center in the slice. **Reset to W 0** levels the view.
   **Show projections** adds faint blue wires for hidden objects.
4. In the 3D view choose **Pick 4D section**, then click an opaque surface.
   The panel reports the source ID and XYZW hit in cm. For a tie, edge-on
   ambiguity or hidden object choose a row by ID. The tool queries this
   domain only. Keep ordinary scenery clear of the editing ray.
5. Choose **Material** for a tiled project image. The period is in cm.
   Choose Faces for a fixed chart per source box side (XY on a ball) or
   a coordinate plane such as XW to watch a pattern move through a section.
   Edge-on stripes can collapse to a line. Set the color to white for an
   untinted image. The section uses the ordinary lights, shadows and depth
   buffer. There is no four-dimensional simulation of light.
6. Undo or redo in Studio, save, close and reopen. Play works on a fresh
   copy. Stop returns to the authored scene. Use Build for desktop export.

## Try the games

- **Clamp**. Try D against the peg, then C to compare with a three-axis
  world. C restarts in the other mode. In 4D hold E until the tool clears
  in W, hold D to cross, hold Space to center, then D to seat the tip.
  A backs up. Q lowers W. W/S and Z/X change height and depth. The upper
  chart shows X and W bounds, with +W up. F follows the tool or returns to
  the starting slice. G releases or grabs the visible handle. R resets.
- **Passages**. The same XYZ route runs at W -200 and +200. Return left
  with A if necessary. Hold E to cross between passages. Try D without
  turning the key. Back up, hold T to rotate Y into W and D to pass through
  the gate. Y reverses the turn. The layout, targets and key are project
  parts. The goals read accepted contact and pose. Controls are project
  input actions.
- **Sections**. Watch the automatic sweep. Space pauses or resumes. Q/E
  scrub. T/Y tilt the slice, A levels it at zero and R resets the sweep.
  G toggles projected guides. The ray readout probes the right-hand pair
  at a common XYZ position. The two boxes occupy different W intervals.

## Blocks and scripts

Use the **Four space** category. The block IDs are also the script call
names. Position, displacement, dimensions, angle and material fields use
the same units as the panel. An empty object argument uses the selection.
Ray origins and reach alone use the 3D camera's metres. Use a normalized
direction. See [the controller](samples/play.rs), [the slice lab](samples/sections.rs)
and [the catalog](package.py) for complete argument order.

```rust
const SPACE: &str = "com.blockworked.fourspace";
let w = me.plugin_number(SPACE, "coordinate", &["Key".into(), "W".into()]);
let step = ["Key".into(), 0.into(), 0.into(), 0.into(), 5.into()];
if me.plugin_text(SPACE, "test_slide", &step).as_deref() == Some("Clear") {
    me.plugin_call(SPACE, "slide", &step);
}
```

| Purpose | Operations |
| --- | --- |
| Create or change a part | `box4`, `ball`, `duplicate`, `remove`, `parent`, `place`, `turn`, `size`, `radius`, `assign`, `paint`, `material` |
| Inspect source | `root`, `role`, `coordinate`, `basis`, `extent`, `extent_along`, `select`, `selected` |
| Observe | `view`, `tilt`, `focus`, `align`, `slice`, `normal`, `slice_center`, `slice_basis`, `visible` |
| Pick | `ray`, `probe`, `hit_coordinate`, `probe_at` |
| Hold one part | `grab`, `grab_ray`, `held`, `held_root`, `hold_point`, `carry`, `twist`, `release` |
| Move a root | `slide`, `turn`, `arc`, `pair`, `last`. Prefix the first four with `test_` for a dry run. |
| Query parts | `contains`, `segment`, `contact`, `sweep` |
| Restart | `reset`, `compare`, `dimensions` |

In Play, position and rotation requests sweep moving roots, including
children. Construction operations such as resize and reparent validate the
resulting scene and are not continuous motions. A grip holds one leaf-local
point and carries the whole root. It survives changes to the slice. A pick
alone never grants a grip. The `probe` reporter returns text containing JSON
with the ID, world and local point, distance in cm, side mask and UV, or
`null` for a miss. An ambiguous hit returns `{"ambiguous":true}`.
The `ray` reporter returns an ID, empty text for a miss or `?` for
ambiguity. Check for both before using the ID. An ambiguous click cannot
select, grab or supply coordinates.

Scripts enqueue statements. Reporters read the current scene. To preview a
proposed tilt and offset before changing the view, use `probe_at`. It can
return the object ID, a label rounded to hundredths of a cm, or the full
JSON report. Its object and report formats use the same miss and ambiguity
values as `ray` and `probe`. A label displays Ambiguous for uncertain hits.
The preview changes neither the scene nor the selection.
Use `extent` for the half width along one world axis. For an arbitrary
direction, such as a slice normal, `extent_along` normalizes the given
XYZW direction and returns the half width in cm.

In **Sections** the Probe input calls `probe_at` while held. Hold the left
mouse button over a surface to see the source ID and XYZW hit. Release to
restore the fixed probe. The mouse uses the camera ray through the reported
ground point. Above the horizon or at an ambiguous ground reading the lab
asks you to move the pointer.

A motion checks the full interval at shared time. `pair` translates two
roots together. `arc` translates and turns one root together. Separate
requests run in order. `segment` takes a point and displacement in XYZW.
`sweep` takes two part IDs, each with its displacement. Clear and Touch
allow movement. Interior and Unknown keep the old pose. The last report
can identify a blocking pair, without promising the first time of impact.

## Scope and verification

Keep up to 128 parts with at most 16 ancestors. Centers and slice offsets
are bounded to 100000 cm in magnitude. Half sizes and radii range from
1 to 10000 cm. Each requested turn is bounded to 720 degrees per plane.
The section is opaque. Balls have an analytic section and a 48 by 24
display tessellation. Box cuts share vertices at edge crossings. A point
or line has no opaque section. Each part has its own surface. Avoid
coincident faces across parts.

The comparison takes the W=0 sections of cardinal whole-centimetre boxes
with all moving centers at W=0, then sweeps XYZ alone. It refuses other
scenes. There is no ordinary physics proxy, deformation, dynamics, mesh
importer, cross-world transfer, multiplayer or resumed gameplay state.
Native packages and scripts need a matching desktop target. See the
[study map](study-526.md) and [measurements](verification.md) for the
correctness envelope, remaining research gates and repeatable checks.

# Signed dock

A small native 3D world for testing VOXEL across x = 0. The orange corner
sits at (-1, 1, -1), the teal wedge at (0, 1, -1). The gray slab, stair,
ramp and post use the stock names. A tree, an arch and a cave sit across
the dock. A second arch stands near (76, 14, -84).

## Create a disposable copy

Use the shell beside your editor and the matching **sealed package** folder
containing `plugin.json` and `engine/src`. The package in this source tree
needs staging first. Use an empty profile if you are trying a development
build. The generated project contains a local path dependency and has
its own project ID and save. The script refuses to overwrite a folder.

```sh
python3 setup.py /tmp/my-tests --shell /path/to/blockloom-shell --package /path/to/adapter
python3 setup.py /tmp/my-tests --shell /path/to/blockloom-shell --package /path/to/adapter --name "Control" --control
```

The script creates a project, syncs offline, saves it and requests a project
runtime. With an exact installed player that last step reuses the binary.
It prints the chosen runtime and project folder. Open that folder in the
matching editor. Use `--camera third` for a third-person run or `--far 6`
for the distant view. Both runs keep the near radius at one section.
The control uses a stock stair and ramp in place of the two custom shapes.

## Play

Walk with WASD. Fire breaks the targeted cell. Interact places an east-facing
corner in the custom world and wood in the control. Press L to remove the
left top light at (7, 11, -11). Only the right light should remain at that
height. Press G once in a new save to lift the 4 by 4 patch on the right.
Press M to translate it two units and turn it 36 degrees, then return.

Stop, reopen and build the same project. The standalone game should show the
same edited beacon and respond to M without another G. Use a fresh name for
each independent trial. An exported game starts a new save on a clean device.

## Define a solid

The sample's [block set](assets/blocks/dock.blockset) points at an
[inside corner](assets/blocks/corner.blockdef) and a
[wedge](assets/blocks/wedge.blockdef). The block's numeric ID starts its
range of material states. The model has its own namespaced ID and positive
integer revision. Keep that ID unique and change the revision when changing
geometry. Keep an unmodified copy of definitions for older saves.

Use one to eight boxes with lower and upper XYZ corners in multiples of
0.125 from 0 to 1. Boxes can touch. Their interiors must be disjoint. To
make a ramp, replace the boxes with `"wedge": true`. It rises toward +Z
(south). Use `facing_property` to read a state, or `facing` to fix the
orientation to south, west, north or east. Omitting both selects south.

The model is a colliding static solid in a cube world. Use `shape X Y Z
force_cube` to override it with a full cube. Use `shape X Y Z default` or
the older `cube` spelling to clear the override. An analytic wedge cannot
be chipped. Moving and fracture tools reject these custom solids.

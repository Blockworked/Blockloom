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
Use `--simulation 1 --detail 3 --far 6` to set the three
[streaming distances](../../../../docs/voxel-distant-terrain.md#set-the-three-distances)
explicitly. The dock is only 256 cells wide. Its edited sections always
keep full geometry, even at the maximum `--far 256`.

## Test an installed desktop kit

Use a folder containing `editor/blockloom-shell`, its runtime and
plugin worker, `editor/engine/stock` and the sealed `adapter` directory.
On Windows the three applications have the usual `.exe` extension.
Run `python3 desktop_smoke.py /path/to/kit` to create a temporary
five-body walker project and start its export twice on loopback.
Add `--play` to start the first run with the shell's Play command.

The first run builds the walker and takes its seat. The second must
see the chassis before adding a wall. The check fails if a process
misses a lease, a motor is still powered in the checkpoint, or the
saved cells differ. It verifies the export against the project and
the packaged binary against the installed player. It needs no keyboard
input and removes the temporary profile on exit.

## Check a build against the project

Keep the complete project folder, including the sealed local plugin
and `plugins.lock`. For a second desktop platform, open a copy in the
matching editor on that platform. Sync, build the runtime and use
Build game. For Android, use the full editor's engine kit or set
`BLOCKLOOM_ENGINE_SOURCE` to the matching checkout. The desktop smoke
fixture only ships a native player. Install the SDK, NDK and Rust target
as described in [Build a custom player](../../../../docs/android-play.md#build-a-custom-player).
Use one ABI per APK for this check.

```sh
python3 check_export.py "$project" "$build_directory" --player "$installed_player"
python3 check_export.py "$project" "$apk" --player "$project/.blockloom/runtime/bin/x86_64-linux-android/libblockloom_runtime.so" --llvm-strip "$ndk_bin/llvm-strip"
```

For an APK, set `ndk_bin` to the build NDK’s LLVM tool directory. The
checker strips temporary copies of the original libraries before comparing
their digests. Omit `--llvm-strip` if the build shipped unstripped libraries.

On Windows run `py check_export.py "C:\Tests\Stepper" "C:\Builds\Stepper (Windows x64)"`.
Pass the folder containing `game` and the application, or the APK
itself. The check compares the project ID, actors and scripts, input
bindings, world settings, adapter version and hash, sealed source files
and packaged assets. It prints the target and the player SHA-256 after
reading the executable header. Supply `--player` to verify that the build
used the expected binary. Windows embeds the project icon during export,
so the check compares the entry point and every executable section with
the installed player and checks for every icon image in the resources.
Run the game on the target to check its view,
controls and saved world.

## Generate a grove and two gates

Add `--grove --name Grove` to the setup command. This creates a
[terrain graph](grove.blockgen) and uses it for the whole world. Try
`--seed 23` with another project name for a different set of tree heights.
The default seed is 7. Enable `--far 6` to see the other gate across
the beach.

Open World generation and leave File, Text and Preview seed empty. Run a
map from X -11 to 5 and Z -12 to 4. The upper limits are exclusive. A
slice at Z -7 from Y -4 to 12 shows the first gate across the boundary
between grass and sand. The wedge blocks on its roof face opposite ways.
The second gate stands at (32, 1, 64).

In Play, **L** removes the orange corner over the first gate. **P** clears
the tree at (-8, 1, -9) and digs two layers below it. **U** and **Y** undo
and redo one stroke. **F** flies out and back. On return and after reopening,
the gate and pit retain the edits. A new graph preview always shows the
original trees and gates. It samples the generator without player saves.

## Compare a generated gate with a hand placement

Add `--gates --name Gates` to the setup command. This creates a pair
of dirt walls on grass at z = -4. The left wall shares its anchor with
a higher-priority gate. The gate spans x = -3 through 1. Its two
empty roof corners let the lower wall's lamps through.

Open Plugins, Panels, World generation. Leave File and Text empty.
Choose slice, set X0 to -4, X1 to 9, Y0 to 0, Y1 to 7 and Z to -4.
Run should report two pages, three plans, `gate.blockstamp` at 90°,
14 blocks placed and nine cells cleared. The middle of the left gate
is open, the right wall solid. Save the same preview from the shell
with the project open before Play.

```sh
blockloom-shell --attach --eval 'plugin-call command=com.blockworked.voxel/preview_worldgen args={"view":"slice","x0":-4,"x1":9,"y0":0,"y1":7,"z":-4}' > slice.json
```

In Play press X to outline the right gate, H to hide it or P to
place it. The sides, slopes and opening should match the left gate.
Press U to undo and Y to redo. K removes the left gate's outer corner.
Press F and wait for the return trip before stopping. Reopen in Play
or the Linux export. Both gates and the cut should survive.

Use the checkpoint from the project's `com.blockworked.voxel/voxel`
save directory and the slice you saved above. The checker expects
the original sample recipe. Use `initial` after undo, `placed` after
placement and `cut` after removing the corner on the left.

```sh
python3 check_gates.py /path/to/gates.json cut slice.json
```

In a disposable copy, delete the three `clear` entries whose last
coordinate is 2. A new slot leaves a dirt post in the centre. An
existing checkpoint keeps the open gate it started with. Changing a
wall position in the graph itself should refuse the old save.

## Check the distant view

Create a project with `--survey --far 6`. Face forward at spawn. F flies
straight back, diagonally across the bay and home in about 18 seconds.
Watch the arch and the ground beneath it as the tree and cave recede.
V looks down, climbs to y = 121 and returns in about 10 seconds. Wait
until you land before starting another flight. Both flights suspend
the controller and motor, then restore them at the dock.

Press P to clear the tree and cut a five by five hole beneath it.
Repeat the flights and reopen the project to check the same hole at
both distances. U reverses the cut during the same run. Use a separate
project with `--far 0` for a near-only comparison.

To check the horizontal flight, build a first-person, single-player
survey with `--far 6`. Run the export from its folder, replacing
`Survey` with the project name. Use a new trace filename for each run.

```sh
BLOCKLOOM_PROFILE_SECONDS=27 BLOCKLOOM_PROFILE_WARMUP=1 \
BLOCKLOOM_PROFILE_VSYNC=1 BLOCKLOOM_PROFILE_PASSES=0 \
BLOCKLOOM_PROFILE_MESHES=flight.jsonl BLOCKLOOM_PROFILE_OUT=profile.json ./Survey
```

Press F once about four seconds after launch. Leave the mouse still
and wait for the player to close. From this sample folder run
`python3 check_survey.py /path/to/flight.jsonl`. The check follows the
arch through both handoffs, checks the page count and verifies landing.
It checks camera draw lists. Watch the actual arch for missing pixels.

To compare moving bodies, make two copies with `--survey --far 0` and
`--survey --simulation 1 --detail 3 --far 256 --member-pixels 40`.
In each, press G to lift the deck and T to load it. Fly with F and
then V. On each trip press M during the ascent or retreat to move
the deck. In the near view the deck should disappear with the dock.
At maximum range the dock stays visible while the deck becomes too
small to draw. Check the cargo again on both returns.
For both flights in one trace use `BLOCKLOOM_PROFILE_SECONDS=48`.
Run `python3 check_survey.py --deck /path/to/flight.jsonl` on each
recording to check draw coverage, page count and landing.

## Compare texture sampling

Create fresh projects with `--chart array` and `--chart tile`. Each opens
on the same wall. The top checker is 64 by 64, the middle one is 16 by 16
and the bottom row has solid color boundaries. The stairs and ramp show
the same scale. Press H once to cut two recesses on opposite sides of
x = 0. The right recess gets a matching insert. Its colors should line
up with the face, including after U and Y. Saves are disabled on the wall.

Compare the close view, then walk backwards down the center. For an
oblique view, walk right and turn left to look along the wall. Watch
the fine checker fade to a steady gray. Add `--variation` to both builds
to compare marked tiles with four possible colors and four turns. The
mark on each block should stay put through the cut, undo and rebuild.

### Compare square and triangular art

Add `--inlay triangle` or `--inlay square` to either chart. Try all four
combinations in fresh projects. Keep the camera and lighting unchanged.
Each uses three [convex posts](#shape-a-post), a tiled wall, a sloping
panel and two cuts at x = 0. The two right caps touch along the seam.
Their gold grooves should meet even though the motif turns on the right.
The triangles are painted into ordinary opaque textures.

Use C for a close look, Z to zoom in, V for a grazing view and F to fly
away and back. The first-person camera hides its own shadow here.
Use B to return to walking. H cuts two recesses and fills the right one
with a matching insert. Check U and Y in each view and reopen the save.

Run these checks from the sample folder. Point GAME at the folder with
`game.pack`. Use `--save FILE` without `--cut` for the untouched wall.

```sh
python3 check_inlay.py
python3 check_inlay.py --assets PROJECT GAME
python3 check_inlay.py --save FILE --cut
python3 check_inlay.py --zoom VIEW.png --art triangle --bake-size 288
```

Each cap has 216 paint slots and each wall motif has 576. Keep the default
288 pixels for a comparison at equal decoded size. For a smaller texture,
use `--bake-size 144` and check how many samples differ from the painted
source. The CSV separates PNG bytes, decoded bytes and mip storage per
texture. It measures nearest sampling before lighting.

The last check requires Pillow and a 960 by 720 capture of the first-person
Z view without window borders. It projects the pixel centers onto the caps
and checks gold against stone. The view must face straight ahead before
pressing Z. Compare the authored colors separately from the PNG texels.

## Play

Walk with WASD. Fire breaks the targeted cell. Interact places an east-facing
corner in the custom world and wood in the control. Press L to remove the
left top light at (7, 11, -11). Only the right light should remain at that
height. Press G once in a new save to lift the 4 by 4 patch on the right.
Press M to translate it two units and turn it 36 degrees, then return.
Each leg takes two seconds. Stop Play halfway through either leg. The next
run resumes the trip and parks the deck at its starting pose.

In the custom world, Fire and Interact use surface picks with fixed collision
checks. Aim at a block boundary to place. C chips one eighth-cell cube.
J places a cut stone block with a lamp and 96 subcells of water at
(-2, 1, 2). B places a source in an empty adjacent cell. N drains a
targeted source. Water stays still unless you create the project with
`--ticks`. K opens two holes on opposite sides of the path at z = 4.
Press U to undo a stroke and Y to redo it during this run.

After G in the custom world, let the deck settle at home. Press T to load
a second wet lamp, a corner and a wedge. Use U and Y to remove and restore
all three together. The same history also tracks edits ashore. Try M and
stop mid-trip. After the deck returns, press R to turn it 90 degrees.
Wait one second, then O to dock. Check the lamp at (6, 2, 6), the corner
at (6, 2, 5) and the wedge at (7, 2, 5). G lifts them all again. The
controls find the new deck by name. Lifting, turning, travel and docking
are separate commands outside the undo history.

Stop, reopen and build the same project. The standalone game should show the
same edited beacon and respond to M with a deck already afloat. Use a fresh name for
each independent trial. An exported game starts a new save on a clean device.

## Wait for a published surface

Create a fresh copy with `--display --camera third`. The player aims a
fixed ray at a corner in front of a roof. Press I to inspect the target.
After the first upload the status should be `hit`. Press K to attempt
two cuts in one tick. On the next tick the player should report
`accepted / not_ready`. Only the corner disappears. When the empty space
has cleared both physics and the renderer, I finds the roof. U restores
the corner and Y repeats the cut. Save and reopen to check which surface
remains. Repeat in a standalone game with a fresh profile.

## Check support during edits

Create two new projects with `--support --camera first` and
`--support --camera third`. Neither saves the edits. Launch the editor
or exported game with these environment variables. Use a fresh output
path per run.

```sh
export BLOCKLOOM_PROFILE_MESHES=/tmp/cuts.jsonl
export BLOCKLOOM_PROFILE_VSYNC=1
export BLOCKLOOM_PROFILE_WARMUP=1
export BLOCKLOOM_PROFILE_SECONDS=120
export BLOCKLOOM_PROFILE_PASSES=0
```

1. Wait four seconds on the upper deck. Tap K, L, J and I in order.
   They cut the floor at x = -24, -7, 6 and 0. Tap U four times.
2. Hold W and tap K, L, J and I again before reaching the wall.
   Release W at the wall. Hold Space for a third of a second to hit the
   low ceiling, then release and land. A short tap cuts the jump early.
3. Press R to return. Wait for the player to settle. H cuts one block
   underfoot. The capsule should catch the rim of the hole. Wait one
   second, press U and return with R.
4. Press X to clear the path around the block. Wait for the deck to
   settle, then press H. Land on the lower floor. Press U, then R.
   Wait again. Hold the up arrow for a quarter second. It moves forward and cuts
   the block 0.05 seconds into the walk.

Leave a few frames between taps. Run `python3 check_support.py /tmp/cuts.jsonl`
after closing. For a timing control, repeat with O in place of every
edit key including U, and W in place of the up arrow. Keep jump and R
unchanged. Pass that second file with `--control /tmp/control.jsonl` to compare the approach to
the wall. The checker reads the fixed capsule, its drawn position and
the camera independently. The drawn capsule must track the fixed height while
supported, during the cleared-block wait, and after landing on the lower floor.

## Check navigation after a cut

Use `--bridge` and stay at the starting view. Press H to send the gold
courier across the wood bridge. Press K before it reaches the middle.
The centre block should disappear. The courier flashes teal when the
terrain update arrives and should wait on the left. Press U to restore
the block. The courier should flash again, then reach the other side.
Press H to reset it and start another crossing.

K replaces the usual two-hole test in this scene. The movement uses
**navigate to** in a loop. A separate **when voxel regions change**
script handles the color. On a new run the courier resets to the left,
and the bridge keeps its saved state. Use a fresh project for a clean run.

## Light the seam

Use `--lighting --camera first --far 6` for a stone floor at dusk.
Stay at the starting view. I puts a carved lamp with 96 wet subcells
on the last block left of the seam. U removes it, Y restores it and
U clears it again. Repeat with J to place it one block farther left.
The stone on both sides should brighten and darken together. Use
`--bridge` too to see the courier react to the same edits.

For the 960 by 720 standalone view, sample the floor at x = 419 to
445 and 620 to 649, y = 620 to 648. Measure from the top left of the
game, excluding the window frame. Compare each patch with its own
midpoint between lit and unlit brightness. Check for samples in which
only one side crossed its midpoint. Record the largest sample interval.

## Inspect the locker

Create a single-player copy with `--scanner --camera first --far 6`.
Press Q. Only the teal marker should light up. The scanner checks
the marker's kind and the orange locker's label with **inspect block
entity**. Neither block needs a saved record yet.

Press X once to label the locker `Pier` and put six ropes inside.
Press Q again. Both lights should be on. The locker is the only
saved entity, with four ropes in one slot and two in the other.
Press Z to clear the lights. Stop, build the game and run it under
the same user profile. Q should light both blocks again without X.

## Check autosave with 512 sections

Create a fresh project with `--markers` and the default first-person camera.
The floor crosses X 0. Each of 512 sections has one stone in its last
cell, even where the section is outside the stream radius. Keep the camera
still. Q turns the block ahead blue (53) and X turns it pink (52).
Alternate them and compare each color with cell (-1, 2, 3) in the
`markers` save. It is offset 3167 in section (-1, 0, 0). Reopen in Play
or export the same project and check the last color before pressing a key.

## Place an arch

Create a fresh project with `--stamps`. Face the six stone blocks at
the end of the path. The two lamps above them mark cells that should
stay untouched. The original arch runs north to south at X = -10.

| Key | Action |
| --- | --- |
| B | Preview the saved arch in strict mode. Crosses mark six blocked cells. |
| Q | Capture the standing arch and preview a replacement. |
| X | Preview a replacement from `assets/stamps/arch.blockstamp`. |
| P | Place the last preview. A blocked or stale plan leaves the world alone. |
| H | Hide the outline. |
| K | Add a stone above the opening to invalidate a pending preview. |
| U, Y | Undo or redo one stroke. |

Try **B P**, then **Q P**. One turn brings the opening across X = 0.
Fourteen cells build the arch, nine explicitly clear the doorway, and
the two lamps stay put. A minus marks a clear and a slash marks a
replacement. Undo, then use **X P** for the same result from disk.
After undo, **X K P** should leave the added stone in place. Undo the
stone, preview again and place. Restart to check the saved arch.

Run `python3 check_arch.py /path/to/arch.json placed` against the
runtime checkpoint under `com.blockworked.voxel/voxel`. Use `initial`
after undo and `obstructed` after **K P**. The checker reads all 50
cells and prints a digest of the full save for comparison.

The [source selection](arch.json) and [saved stamp](arch.blockstamp)
are independent after capture. See [voxel stamps](../../../../docs/voxel-stamps.md)
for the block inputs and file format.

### Author the same arch

Start a separate `--stamps` project. Before playing, open **Voxel stamps**
under **Plugins**, **Panels**. Name the selection `selection`.

| Field | X | Y | Z |
| --- | ---: | ---: | ---: |
| From | -10 | 1 | 1 |
| To | -10 | 5 | 5 |
| Pivot | -10 | 1 | 3 |
| Opening from | -10 | 1 | 2 |
| Opening to | -10 | 3 | 4 |

Enable **Opening** and leave **Leave** empty. Preview the 14 blocks,
nine clears and two untouched cells, then choose **Create file**.
Under **Place a stamp**, select `selection.blockstamp`, set the pivot to
(-1, 1, 0) and use one turn. Preview in strict mode to see six conflicts.
Choose replace and preview again. Apply adds 20 edits. Three cells of
the opening were already empty. Undo, redo and save the project. Open
Play with a fresh player profile to start with the arch already built.

## Ride the lift

Add `--lift --camera third --name Lift` to the setup command. Face the
wooden deck. Its left edge touches the stone base at x = 0. The glowing
block above the right edge is a physical stop.

1. Press **G** once to extract the two 4 by 4 members and pin them
   together. **R** raises the deck. It should stop against the glow
   block near 15 degrees. **B** tries to remove a bearing and should
   report the socket that protects it.
2. Press **T** to fit a corner board. The deck should stay attached.
   **K** clears the stop. The same motor should continue to 45 degrees.
   **L** lowers the deck. At level, press **H** to brake.
3. Press **P** from the starting spot to mount. Hold **I** to raise or
   **J** to lower. Tap **M** while holding to check the pilot status.
   A limit or the overhead stop should report `blocked`. Release the
   key to let the motor coast. The deck settles back to level.
   Press **O** to leave once the exit is clear.
4. Save or close the player during a ride. On reopening, the seat is
   empty and the pilot drive is off. Mount again to start a new lease.

Use `check_lift.py` on the saved `com.blockworked.voxel/voxel/lift.json`
at each stop. The checks cover all 32 moved cells and their old locations,
member and joint identities, the driver binding and the world-space
distance between the two socket centres.

```sh
python3 check_lift.py "$checkpoint" blocked
python3 check_lift.py "$checkpoint" raised --edited --clear
python3 check_lift.py "$checkpoint" level --edited --clear --retired
```

## Walk on two runners

Add `--stepper --camera third --name Stepper` to the setup command.
Start on the wooden chassis. Its two feet each have a pair of long
wooden runners. Each foot can rise on its own carriage and slide along
the chassis. The five bodies are dynamic. Open the Walker's blocks to
change the stride, contact checks or controls in the project.

1. Press **G** once to build the machine. Let it settle and press **P**
   to take the seat. Hold **I** to move right. The leading foot lifts
   while the other bears the load. When it lands, the rear foot lifts
   and the chassis catches up. Release to turn off all four motors.
   **J** reverses the direction. **O** leaves the seat.
2. In a fresh save, press **F** before walking. The glowing stop at
   x = 11 blocks the first foot. Hold **I**. A stalled swing stops
   the drive. Release, clear the stop with **K** and try again.
3. **T** cuts two trenches under the second foot. A lost support
   or a change of its revision stops the stride. **M** shows the last
   result. Release the control and stay seated. Press **U** to raise
   the rear foot. The floor returns once the front foot is planted
   and the rear foot is clear. Wait for the repair message before
   starting another step.

Use `check_stepper.py` with the saved `com.blockworked.voxel/voxel/stepper.json`.
It checks the cells inside each member and their former locations, slider
travel and alignment, seat links and that the saved drives are off.
Use separate saves for the following two checks.

```sh
python3 check_stepper.py "$blocked" --wall --leases 1 --minimum -0.1 --maximum 0.1
python3 check_stepper.py "$walked" --leases 1 --minimum 0.5
```

### Share the walker

Add `--lan` to the stepper setup. Player 2 can build the walker with
Select, place the stop with the right shoulder and clear it with the
left. Both guests can try the seat with the top face button. Hold the
right trigger to step forward or the left to reverse. Release to coast.
Click the right stick to dismount. These controls also work for the
local player in a single-player project.

Use a fresh build with the same engine and plugin sources for this
headless check. Set `BLOCKLOOM_STEPPER_GAME` to the exported `game`
folder. Run from the repository root.

```sh
BLOCKLOOM_DATA_DIR="$(mktemp -d)" cargo test --locked -p blockloom-runtime --lib \
    exported_walker_stops_at_a_wall -- --ignored --test-threads=1
```

## Share the dock

Use `--lan` when creating a fresh custom project. It adds two walkers,
their player inputs and a shared slot in the middle of the dock. It
doesn't advertise a game or open a port. The host starts Play and
opens a [LAN session](../../../../docs/multiplayer-lan.md). Use
`127.0.0.1:0` for a private test on the same machine. Give each guest
an export of this same project and join using that build's player.

Guest Interact (E or gamepad west) asks the host to fill (0, 1, 1).
Player 2 places a west corner and a light at (-1, 1, 1). Player 3
places an east slope and a light at (1, 1, 1). Only the first stroke
fits. Check for one shape and one light. The host can use U to clear
both. Leave the slot empty when repeating the race.

The host drives the deck with G, T and M. Join during travel, wait
for the deck to park and press O on the host. A returning guest
should see the docked blocks and the same light. Save data belongs
to the host.

### Give guests the lift controls

Use `--lan --lift --name Harbor` for the two-seat version of the powered
lift. Build the game once and use that same export for each player.
You can [host without a window](../../../../docs/multiplayer-lan.md#host-an-exported-game-without-a-window).
This variant uses the `crew` save slot. The shared placement still uses E.
Use the west face button on a controller for that placement. This project
reserves the right shoulder for a board edit. The host can still use the
left mouse button to chip terrain.

| Player | Action | Key | Gamepad |
| --- | --- | --- | --- |
| 2 | Build the lift once | G | Select |
| 2 | Clear the overhead stop | K | Left shoulder |
| 2 | Replace a deck board | T | Right shoulder |
| 2 or 3 | Take the driver seat | P | North |
| Driver | Hold to raise or lower | I or J | Right or left trigger |
| Driver | Leave the seat | O | Press right stick |

Raise the deck into the stop, then remove the stop while holding the
control. Disconnect the driver during travel. The joint should lose power
and the other guest can take the seat. A returning player has to mount
again before driving. A checkpoint keeps the hinge and board edit and
parks the motor.

For a run where Player 2 won the placement, both guests took one turn
driving and the deck returned to rest, check the host's save with
`python3 check_lift.py "$checkpoint" level --crew 2 --leases 2 --retired --edited --clear`.
Copy that parked checkpoint before restarting. Let the host settle and
stop again without making an edit. Repeat the command with
`--resume-from "$copy"` to compare every saved field. Only the deck's
unit quaternion can differ, by at most 0.000001 in Euclidean distance
after accounting for an equivalent sign. The check prints the full save
digest, the digest without that rotation and the measured drift.

To exercise both guest controllers with a packed game on Linux, run
this from the Blockloom workspace. Point `BLOCKLOOM_DOCK_GAME` at the
directory with `game.pack` in a fresh Harbor export. The test feeds
buttons to Bevy's gamepads in two client worlds over loopback. It uses
the game's scripts and bindings and the workspace's native plugin.

```sh
export BLOCKLOOM_DOCK_GAME="/path/to/Harbor (Linux x64)/game"
BLOCKLOOM_DATA_DIR="$(mktemp -d)" cargo test --locked -p blockloom-runtime --lib \
    exported_guest_controllers_drive -- --ignored --test-threads=1
```

## Edit a shape before Play

Open Block shapes on the bottom bar. Start with a fresh project copy.
Detach the panel or drag the top of the dock up to see all the controls.
Use Next state to check the four facings of the corner. Turn view changes
only the camera. Compare Surface, Collision and Pick. Pick marks a cell
boundary in blue and an inset or slope in gold.

Use Forward twice to select box 3. Raise its upper X bound from 2 to 3.
The panel uses eighths of the block. Check the wider side, undo and redo
the change, then Save. Only `corner.blockdef` should change. A second
edit made before saving is part of the same revision. To revert on disk,
use Undo and Save while the same block is open. Reload discards the local
history. If someone else edits the assets, check their changes before
discarding your draft.

New block adds an inline definition to the set. Without a block set, it
adds a line to the world's block list. Choose Box, Corner, Wedge or Hex post and set
a free material ID, a name, a solid ID and a color. Use Turn block to set
a fixed facing. For independent trials keep the original project and saves.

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

The model collides in terrain, on moving bodies and in cubic fragments.
The Collision preview marks the center of mass for a single material. Use `shape X Y Z
force_cube` to override it with a full cube. Use `shape X Y Z default` or
the older `cube` spelling to clear the override. Only boxes have an exact
eighth-cell mask. The game refuses a chip on a wedge or extrusion. Use a
matching native player for moving convex hulls.

## Shape a post

Choose Hex post. Back and Forward select the corners in the order they
appear in the file. Surface marks the selected point with a ring. Adjust
X or Z in sixteenths and Base or Top in eighths of a cell. Bevel point
cuts off a corner. Remove point connects its two neighbors. A rejected
edit leaves your draft and undo history intact.

[Basalt](basalt.blockdef) shows the complete definition, including the
four facing states. Its six edges follow a regular hexagon to the nearest
1/4096. The post still occupies one cell on a cubic grid.

To author your own `extrusion`, list three to eight XZ points around
a convex polygon in either direction. Omit the repeated closing point.
Use `y` for the bottom and top heights. Every coordinate must be a
multiple of 1/4096 between 0 and 1. Leave at least 1/64 for each edge and
the height. Keep each corner at least 1/1024 from each nonadjacent edge.
The geometry is solid all the way between the caps.

For a textured block choose Surface under Texture scale, or put
`"texture_projection": "surface"` beside `textures` in its definition.
This measures texture distance along a slanted side or ramp. Grid keeps
the original axis projection.

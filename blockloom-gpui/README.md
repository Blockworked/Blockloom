# Blockloom GPUI editor

From the Blockloom checkout, build the editor, Hub, runtime and plugin worker
together. On a fresh checkout, prepare the patched engine dependencies first.

```sh
just prepare-patched-deps
cargo build --locked
cargo run --locked -p blockloom
cargo run --locked -p blockloom -- /path/to/project
cargo test --locked -p blockloom -p blockloom-hub
```

The root workspace pins Rust 1.100 and standalone GPUI. The editor, Hub
and backend use the same Blockstitch revision.

The editor uses the real project library. It saves after 1.5 seconds of
inactivity and flushes pending edits when you close the project or quit.
Use a disposable copy for testing. Set BLOCKLOOM_DATA_DIR to a temporary
directory to isolate the library.

## Project library

Launching Blockloom without a project opens its own project library. In the
editor, use the **All projects** folder beside the project name to return.
On Linux, drag the project name or empty title bar to move the window,
double-click to maximize or restore it, and drag the edges to resize it.

In Projects, create a game from a template, import a folder, or locate
a missing project. Press Ctrl+F (Cmd+F on macOS) to search. Use the arrow
keys to select a match, Enter to open it, and Escape to clear the search.

## Offline checkpoint rooms

Choose **New project**, **2D**, then **Checkpoint bridge** or **Checkpoint supply**.
Use **Checkpoints** for archive, import, travel and build permissions. **Code**
edits the key handlers. **Play** opens a separate local player. See the
[walkthrough and controls](../docs/checkpoint-forks.md).

## Room layout

In Projects, choose **Room layout**. The starter game puts a flower north
of the player, a locked bell room to the east and an optional gallery to
the west. Use Tab and Shift+Tab to move through the dialog, Enter or Space
to activate a button and Page Up or Page Down to read a long review.

1. Under **Rules**, choose **4-room garden** or **12-room district**.
   Each keeps its own draft until you leave the dialog. Pick the number
   of flowers needed to open the gates and
   ring the bell. Turn **Creator intent** on to require keyboard controls
   and text cues, limit actors or crossings and set preferences. A larger
   weight gives a preferred style or shorter route more influence. A
   preference can never override a requirement.
2. In **Rooms**, select a room on the map or use **Previous** and **Next**.
   Pick a direction to add a room or cycle through open, gate and wall.
   **May skip** lets the search omit that passage. **Protected** blocks
   access until the gates open. The player must be able to win without
   visiting any **Optional** rooms. Pin a room to keep its position when
   arranging the rest.
3. Choose **Preview**. Read the proposed route, room list, actor changes,
   destination and files. Step numbers mark each visit on the reviewed
   route. Returning to a room adds another number. The full route is
   also written below the map. **Unknown** means the checks could not establish
   a result. For example, raise the search limit if the search ran out of
   decisions. **Try another seed** compares two previews. **Review previous
   seed** runs the checks again on the earlier seed. Editing the draft or
   cancelling invalidates the approval.
4. Choose **Create project** to open the checked game. Use Play, then move
   with WASD or the arrow keys to collect the flower and touch the bell.
   Stop and press H to check the room number, exits and gates. Follow
   the distance hint one axis at a time to line up with the door.
   Edit the ordinary actors, prefabs, interface and blocks as usual. Test
   each exported build separately.

In a generated game, stop Play and save. Choose **Tools > Room layout**
or search for **Room layout** in the command palette. **Check current
project** checks the saved scene. To regenerate, change the rules, styles
or pins and choose **Preview**, then **Create copy**. The original project
stays in place. The copy keeps room identities, connections and game roles.
Change **Flowers needed** to revise the objective and the original player,
gate and bell blocks. Review lists the affected actors. **Show actor IDs**
also reveals the block IDs. A hand-edited condition stops the copy.
Turn on **Arrange unpinned rooms** to try new positions. Review lists
moved actors and any wall pieces that would leave the copy. To change
a pinned room, first make a copy with that pin turned off. If an edit
conflicts with a room change or falls outside the supported 2D scene,
the dialog explains why it cannot create a copy.

The Linux keyboard smoke uses Xvfb, xdotool, D-Bus, AT-SPI, Python D-Bus
and Pillow. Run it against the built editor in a private display and
temporary library with `python3 blockloom-gpui/tests/room_layout.py target/debug/blockloom`.
The run uses **Rename actor** in the command palette to name the player
Scout, then checks its name and block graph after moving rooms, undoing
and redoing.
Set `BLOCKLOOM_TEST_PLAY=1` to walk the embedded Game view, read its
rendered objective and recheck saved files in a fresh editor process.
This needs NumPy, Tesseract and Mesa software Vulkan.
In a separate run set `BLOCKLOOM_TEST_DETACHED=1` to edit the spawn in a
detached Inspector and check that review commits the pending field, blocks
further edits, explains the invalid spawn and leaves the edit undoable.
Set `BLOCKLOOM_TEST_REVISE=1` for a separate run that changes the district
requirement, undoes and redoes the copy and checks its shorter route.

The player test uses NumPy and the same private display. Run it on a
trusted Linux build from the [garden demo](../docs/room-layouts.md).
Use the Mesa lavapipe ICD for the reference colors. It checks the
inventory, rendered player and gates, and live AT-SPI text in a clean
home each time. The first run uses WASD and the visible landmarks. The
second uses arrows at twice the text size and reads the H directions
from AT-SPI to line up each turn. Both check the lock in grayscale.

```sh
player="/tmp/my-new-garden/build/Mint Garden (Linux x64)/Mint Garden"
python3 blockloom-gpui/tests/room_layout.py "$player" --player --scale 1 --out /tmp/garden-wasd
python3 blockloom-gpui/tests/room_layout.py "$player" --player --scale 2 --out /tmp/garden-arrows
python3 blockloom-gpui/tests/layout_evidence.py /tmp/my-new-garden /tmp/garden-wasd /tmp/garden-arrows
district="/tmp/my-new-district/build/Bell district (Linux x64)/Bell district"
python3 blockloom-gpui/tests/room_layout.py "$district" --player --scale 1 --out /tmp/district-wasd
python3 blockloom-gpui/tests/room_layout.py "$district" --player --scale 2 --out /tmp/district-arrows
python3 blockloom-gpui/tests/layout_evidence.py /tmp/my-new-district /tmp/district-wasd /tmp/district-arrows
```

Use `--out` with a fresh folder to keep screenshots, the accessibility
tree and input trace. The district test collects one flower, checks that
the gate still blocks the player, then takes a second flower, rings the
bell and collects the third flower after winning.

`layout_evidence.py` matches the project documents, both zip files and
the installed files to the build receipt. It checks the capture order,
keys and recorded hashes for both text scales. Run it before further
edits. It checks consistency of trusted local runs. It does not play
the game, authenticate the reports or judge screen reader usability.

## App settings

Use the settings button in Projects, press Ctrl+Alt+, or search for
App settings in the editor command palette. General lets you follow the
system theme or choose light or dark for the GPUI editor and its library.
Automatic crash reporting starts off. When reports are waiting, Projects
lets you send them once, enable automatic reporting or delete them.

Open Android to check the installed tools. Clear a folder field to use its
default. **Save paths and check** writes the paths immediately. Installing
packages and accepting licenses each require an explicit action.

## Standalone Blockloom Hub

The Hub is a separate application. Build both executables in the same folder
so the Hub can start the editor for new and unassigned projects.

```sh
cargo build --locked
cargo run --locked -p blockloom-hub
```

Open uses the assigned editor, then the default installation if the
project has no assignment. With neither, it starts the adjacent GPUI editor.
New project opens the creation form in that editor. Editor and backups lets
you change the assigned editor or restore a backup. Installations manages
release bundles, development repositories and optional tools.

## Version control

Open **Git** in the bottom row beside **Profiler**, or press Ctrl+K
(Cmd+K on macOS) and search for **Git**. Save your edits first.
**Refresh** reads the saved folder. **Checks** lists project errors and warnings.
Use **Set up Git** to start a local repository on `main` in the game folder.
Choose **Git default**, **SHA-1** or **SHA-256** for the new repository.
Use the same format when creating a remote. Git shows the active format
beside the branch name. Changing formats requires migrating history, which
changes commit IDs and invalidates existing signatures. The editor leaves
existing repositories in their original format.

Git must be on PATH. The editor creates `.gitignore` and `.gitattributes`
only in a project outside an existing repository with neither file present.
Set your Git name and email before the first commit. Use Git 2.38 or newer
for merges.

- **Log** shows the graph across local and fetched branches. Click a branch
  to filter without switching, or right-click it for branch actions. Search
  the loaded commits by subject, author or hash. Use **Load older** to go
  further back. Click a commit to see its message and files, then a file to
  read its patch against the first parent. Click the hash to copy the full ID.
- **Changes** shows saved files. Click a path to preview its contents or
  diff. Select the files to include, enter a message and click **Commit**.
  The editor checks the selected snapshot and leaves unrelated staged
  changes alone. Finish partially staged files in your Git client.
- **Branches** creates, renames and switches local branches. **Delete**
  asks for confirmation and only removes a local branch already merged
  into yours. Git also protects branches in use by another worktree.
- **Remotes** accepts HTTPS, SSH and absolute paths. Add a remote such as
  `origin` and choose **Fetch** to refresh its branch list. **Track and
  switch** creates a local branch for a fetched branch. **Remove** drops
  the local connection and tracking references, leaving the server intact.
- **Pull** fetches and previews the same branch name on the chosen remote.
  To merge a different fetched branch, click **Merge** beside it. **Push**
  shows the commit, branch and destination before sending. If the server
  rejects the update, fetch and review its changes. There is no force push.

Stop Play and co-editing before changing branches. Switching and merging
need a clean project and reload the startup scene with an empty undo history.
Use Git's credential manager or SSH agent. Keep passwords and tokens out
of remote URLs. The editor disables Git hooks, so use an external client
for hook-dependent workflows, including Git LFS uploads.

### Resolving merges

Click a conflicting path to compare the versions. Choose a whole file or
open **Edit** for a text conflict. Review the current, incoming and base
text for each hunk. Use one as a starting point or type your own result.
**Save and next** moves through the conflicts. **Apply edits** records the
file in the preview. Non-conflicting lines around the hunks stay intact.
Binary files, LFS pointers and inputs over 2 MiB use whole-file choices.

For a rename, choose the destination under **Save as**. If both sides
renamed a file differently, **Keep both** preserves each branch's version
under its own name. If two files converged on one name, it restores the
original names when they are free. Review asset indexes and references
together with the move.

**Cancel** discards the preview. **Finish merge** checks the resolved
project before advancing the branch. A fast-forward reuses the incoming
commit. A divergent merge records both parents. For overlapping tree
collisions the panel cannot represent, close the editor and use your Git
client. Finish or abort externally started merges there too.

### What to track

Commit `project.blockloom`, `assets/`, `assets.index`, `plugins.json`,
`plugins.lock` and `terrain/` when present. Keep asset moves together with
their index changes. The Room layout recipe in `.blockloom/layout.json`
stays in your local folder for regeneration. New Git repositories ignore
it and project imports skip it. Include custom `.blockloom/pipeline.json` settings,
plugin data and required probe bakes. Review the files for private data,
signing keys and exports before staging. Keep generated builds outside
the project. Large binary assets can use Git LFS. Keep scene and index
files as text.

If you develop a plugin inside the game, use a project-relative path such as
`path:plugins/com.example.world`. Select the entire plugin folder together
with `plugins.json` and `plugins.lock`. Keep `plugins.local.json` private.
After changing plugin files, reseal the package and sync it before committing.

In a fresh clone, fetch any LFS objects, then check the folder before opening it.

```sh
blockloom-shell --no-state --eval 'validate-project path="/path/to/game"'
```

For automation, check both `ok` and `result.valid`. The first says the
command ran. The second says the saved files passed the checks. Read
`result.issues` for errors and warnings. A clean report cannot tell whether
every file is tracked, whether a plugin will run, or which edit you intended
to keep. Reopen the project, check the startup scene and test Play and Build.

## Editor

Choose **Create** to add an actor, drawing, model or scene. In **Code**,
select an actor, then click **Add When Run** or drag an event onto
the canvas. Snap an action below it and click **Play**. To see a complete
script first, choose **Try a sample script**. Edit “Hello!” on the second
block, then press **Play**. One Undo removes the example. Close the start
panel with the X to work on an empty canvas. Switching actors resets it.
**Stop** returns to scene editing. **Tools > Close game** ends the runtime.

Switch between **Code**, **Game**, **Interface** and **Devices** with
Ctrl+1 through Ctrl+4. Use **Split** or `Ctrl+\` to put Game beside Code.
Drag the divider to change the split or select either tab to expand it.
The game keeps its state when you change tabs. Click the scene name to
switch scenes while stopped.

Toggle **Actors**, **Blocks** and **Inspector** beside the view tabs.
On a narrow screen, hover over an icon to see its action. When both
sidebars cannot fit, the last one you open stays visible. Widen the
window to see both again. Use **Window > Reset layout** to start over.

**Project** holds settings, file, build and sharing commands. The title
bar shows the local save status when space allows. Use **Tools** for
actor and scene tools, plugins, AI connections and playmode tests.

Open **Search commands** with the search button, Ctrl+K or Ctrl+Shift+P.
Try an action name or a word like `sprite`, `mesh` or `properties`. Use
the arrow keys to select a match and press Enter. Open **Tools > Keyboard
shortcuts** to record a new binding, clear a shortcut or restore the
default. The editor flags conflicts before saving a new binding.

Open Project settings with Ctrl+, and search for a setting such as
master volume or the startup scene. Apply saves the changes to the
project and supports Undo. Under Input actions, select a named action
or create one. Enter a binding such as `space`, `mouse:left` or
`gamepad:south` and press Enter. For Move or Look, choose the direction
first. Apply the changes before starting the next play session.

Choose **Project > Export this project** or press Ctrl+O to import a
`.blockloom` archive.

The bottom tab strip keeps **Assets**, **Run log**, **Problems**, **Profiler**, **Git**,
**Cutscenes**, **Living world** and one toggle for each declared plugin panel in view. Click a tab to open or
focus that panel, and click again to hide it. Multiple bottom, side and plugin
panels can stay open together as tabs or splits. Ctrl+Shift+A also toggles Assets.
Double-click a folder or scene to open it. Search looks through the
whole project. Select a row to copy its path, show it in the file
manager, rename it or check references before deleting. Drag onto a
folder, the up arrow or the root icon to move it. Clear the search
to import files or create a folder, file or scene in the current folder.
Refresh picks up changes from other programs. Use **New lighting** for
a `.blocklighting` asset. Double-click audio or choose **Play sound** to
preview WAV, OGG, FLAC or MP3. Escape stops a preview. Select an HDR file
to adjust its exposure bias from -16 to 16 EV.

Use **Sound effects** in Assets to preview a pickup or landing and bake
four variations. Choose **Add sound block** on the new recipe to play
a variation by event number, or use any WAV directly. See
[Bake sound effects](../docs/audio-sfx.md) for the settings and shell commands.

To try both editors, choose **Lily Pad Launch** when creating a project.
Start in 2D for the pond or 3D for the launch pad. Play and click the frog
or press Space to launch. Click the rocket or press R to return. Stop the
game and open either actor's artwork in **Appearance**.

Choose **New drawing** or **New model** in **Create**, **Assets** or the
command palette. When Assets is closed, wider windows also show **Draw**
and **Build model** at the bottom right.
Draw freehand or combine shapes. Select a shape to move it, change its
colors or adjust its order. Use **Polygon** (P) to place corners and click
the first corner or press Enter to close the shape. **Reshape** (A) lets
you drag points, add corners by clicking a polygon edge or remove points
with Alt-click. Dragging a rectangle corner in Reshape turns the rectangle
into a polygon. **Export SVG** writes a vector copy without
closing the drawing. An imported background stays a bitmap in the SVG.
Build a model from up to 32 boxes, spheres, cylinders and cones. Orbit
to inspect the result and use Move to reposition parts. Undo and redo
inside each tool affect the open design.

Save creates a PNG or GLB in the current folder. Double-click it to edit
the shapes or parts again. Double-click an actor with an image or model
in the tree or choose **Show in Assets** from its menu to find the file.
For an asset already on an actor, open
**Appearance** and choose **Edit drawing** or **Edit model** beside its preview.
Drawing on an imported image makes a new PNG.
Changing an existing design's name saves a copy. Outside tools can strip
the editable data, so keep the original file when exporting elsewhere.
Import the PNG or GLB into web Studio to keep editing the shapes or parts.
The web size limits can flatten drawings with large bitmap backgrounds.
The builder edits parts saved by Blockloom. Other models can still be
imported and assigned to actors.

To design for a specific actor, open **Appearance** and choose **Draw for
actor** in 2D or **Build model for actor** in 3D. **Save and use** saves
the file and puts it on the actor. For an existing asset, select the file in
Assets and choose **Use on selected actor**. Undo restores the previous
look and keeps the file in Assets.

Select a prefab to **Place in scene**, a material to **Use on selected
actor**, or an environment or lighting file to **Use in open scene**.
Stop playback first. In Project settings, open Lighting and click **Lighting
asset** to search the project. Select **Scene lighting** to unlink the file
and keep the current values. Apply the link separately from changes to
individual lighting settings.
**Plugin imports** shows the status of each imported source. Update stale
imports in bulk or confirm a single reimport to replace generated files
you edited by hand.

Select a PNG or JPEG to preview it. **Inspect import** shows how the
pipeline processes it. Use **Change role** to set its purpose, then
**Reimport** to process that image again.

Choose **Tools > Plugins** or press Ctrl+Shift+X to inspect packages, check
diagnostics or preview a package change. For a local plugin, choose
Add plugin and select the folder containing `plugin.json`. Review
its identity and permissions before installing. Only add plugins
from sources you trust.

When **Installed player** appears in the Plugins dialog, the editor
already has a player for those exact engine plugins. Review any trust
requests before Play. **Use installed player** checks the file again.
Changing an engine plugin can require a runtime build.

Choose **New plugin** to create a Declarative, Portable, Native or Engine
package. Select a parent folder. Blockloom creates a new subfolder named
after the plugin ID. Follow the generated README for any build and sealing
steps. Preview and installation are separate actions. In **Project data**,
edit the selected actor's plugin components and the project's resources
using the fields provided by installed plugins. Click an actor, choice or
asset field to search its options. Actors show both name and ID. Asset lists
match the requested file type and also accept typed paths. Color fields
offer swatches, RGBA sliders and hex input. Enter accepts and Escape cancels.

Choose **Assets** in **Project data** or **Panels** to show project files
beside the form. Search by path, then drag a file onto a matching asset
field. Blue marks a valid drop and red marks an incompatible file.
Press Escape to cancel. Save the form to keep the reference. The file
stays in its original folder. Wider panel docks have the same Assets button.

**Panels** in the **Plugins** dialog lists every declared plugin panel with its
current dock location and controls to **Open** or **Focus**, dock on the **Left**,
**Right** or **Bottom**, or **Detach** and **Dock** it in a separate window.
Each plugin panel has its own independent controls, forms and command results,
and can be docked, tabbed, split or detached separately from other panels from
the same plugin. Drag any panel tab or heading onto the Left, Right or Bottom
edge to move it, or onto a panel's center, left, right, top or bottom zone to
tab or split beside it. Use the ellipsis menu in any panel header to move,
split, detach or close that panel. Moving a panel keeps its current edits;
if a shared plugin resource changes elsewhere while you have unsaved edits, the
panel holds your draft and lets you **Overwrite** or **Revert to latest**.
Use **Dock** in a detached window or the **Window** menu to bring a panel back
to its previous side and split ratio.
In a 3D scene, **Plugin tools** in Game lists installed scene tools and
overlays. Select a tool to edit its options before using it in the scene.

Drag any dock edge splitter, internal panel split divider, or the block palette
edge to resize it. Double-click a splitter to restore its default size or 50/50
split ratio. Hover over a clipped block to see it immediately over the canvas.
Its + and × buttons work across the edge. The rest of the preview leaves the
canvas clickable.

Scroll to pan the Code or Interface canvas. Hold Shift to pan horizontally
or Ctrl to zoom around the pointer. A mouse wheel step moves the canvas
by the same distance as a list. A touchpad can pan in both directions
at once, including while dragging a block.

Use **Window** to show, hide, detach or re-dock any built-in or plugin panel,
or choose **Swap sidebars** to flip the Left and Right docks. Select **Dock**
in a detached window to bring it back. Blockloom remembers the active view,
Code/Game split, peripheral dock trees, split ratios, panel sizes, visibility
and detached windows for each project folder on this computer (automatically
migrating older `layouts/v1` layouts to `layouts/v2`). Window positioning
depends on your desktop. Save your edits before closing the project. The layout
only stores panel placement and visibility. **Window** > **Reset layout**
returns to Code, closes the bottom dock and separate windows, and restores the
default sidebars.

Search by name or component to find
actors inside collapsed branches. Drag onto the middle of a row to nest an
actor, onto an edge to reorder it, or into empty space to return it to the
top level. Right-click an actor or open its row menu to rename, duplicate, hide, show or
delete it, move it to the top level or save it as a prefab.
Use the inspector on the right to edit its transform, visibility, 2D draw layer,
Rigidbody and colliders. You can edit older Body components in place or
upgrade an individual actor.

For a prefab instance, the inspector lists changes relative to the prefab.
Revert one field or all the selected actor's overrides. Applying to the
prefab replaces the shared file and updates its other instances. Unpack
keeps the entire instance as independent actors.

The Inspector keeps the actor's name and visibility above the settings.
Expand **Transform** for position, rotation and size. In **Appearance**,
choose **Shape** for color and dimensions. Each attached component has
its own heading. Click it to show or hide the controls. You can have
several sections open at once.

With playback stopped, choose **Add component** at the bottom. Search
for a name or what you want to do, such as "follow" or "jump". Click a
result or use the arrow keys and Enter. New settings open in the Inspector.
Search for an attached component to open its settings under **On this actor**.
A 2D scene offers conveyor belts and 2D
lights. A 3D scene offers light probes and fracture. Expand the existing
**Physics body** to upgrade it before adding a Rigidbody or collider.
A Rigidbody enables constraints. Additions, changes and removals support Undo.

Use the other tabs under **Appearance** to set sprite
effects, or edit animation clips and states. In **Clips**, add a clip and
choose individual frame files or a sprite sheet. Set its rows, columns,
first cell and count. Step through the preview or play it at the clip rate.
Click a thumbnail to pause on that frame. Scroll over the strip or drag
its scrollbar to browse longer clips. With the strip focused, use Left and
Right to step or Home and End to jump. Dots mark frames with events.
The eye button toggles the first supported 2D collider on the preview
and thumbnails. These controls only change the preview.
If a frame is missing, restore its file and click **Retry frame**.
In **States**, assign clips, choose the initial state and enter transitions
such as `idle on end` or `run if speed > 2`.

### Actor and scene tools

Stop playback and select an actor. The inspector includes physics constraints,
legacy joints and behavior trees. Open **Tools** or press Ctrl+K to find
the following tools.

- **Rust scripts** opens the actor's scripts. Press Ctrl+Space for suggestions,
  Ctrl+F to find literal, case-sensitive text or Ctrl+H to replace it.
  F3 and Shift+F3 cycle through matches. Ctrl+G accepts a line number or
  `line:column`. Escape returns focus to the source. Replacements stay
  in the draft until you save with Ctrl+S or save and check with Ctrl+Enter.
  Click a diagnostic to jump to its location. Open larger files in your IDE.
- **Material** edits the surface, textures, masks and shader settings. Save
  a new material asset or link an existing one. Revert discards local
  overrides. Unlink keeps the current appearance.
- **Terrain** edits the ground, paint layers, grass and scatter. After adding
  terrain, open Heightmap to add a paint layer or replace the heights from
  a project file. Erosion offers thermal and hydraulic passes.
- **Lighting** edits the scene, including the day colors and shadows.
  Link a lighting asset to share settings or detach it to edit locally.

Apply pending edits before linking assets, importing heights or running
erosion. Use project-relative paths for files.

In the inspector, choose **Add brain** to build a behavior tree. Use the
plus button on a Selector or Sequence to insert a child. The arrows move a
step and its children together. Each structural change has its own undo step.

### Environments and materials

In Project settings, choose **Director** to set the clock, add a time of
day preset, or edit a track. Click the graph to insert a key, drag to
move it or double-click to remove it. You can also select keys with
Previous and Next and edit their time, value and tangents. **Weather
presets** lets you make an editable copy. Under **Environment asset**,
save or link a scene look, revert local changes, update the shared asset
or unlink. In 3D you can also bake cloud noise.

In a 3D scene, open **Project settings > Cloud layers** to add up to four
layers. Start from the seed or choose a coverage image in the project.
Paint with **Cloud**, clear with **Eraser**, soften edges with **Blur**
or drag with **Advect** to move coverage. Strokes wrap around tile edges.
Radius is a percentage of tile width. **Undo stroke** removes the last
stroke on the selected layer. **Cancel** discards the draft. **Apply**
writes the painted PNGs under `assets/clouds` and keeps the source images
intact. Use the editor's Undo and Redo to revisit applied strokes.

Under **Material**, change the glow strength and emissive color or check
a draft WESL shader. Play to verify engine-provided imports. In **Normal
map**, choose a height image up to 8 MB and 16 megapixels. Preview and
drag to move the light. Bake creates a new PNG beside the source, even
if you cancel the dialog. In 3D, assign the texture and apply the material.
For a linked material, revert individual overrides or confirm replacement
of the shared file.

### Shader graphs

Open **Material > Node graph**. The graph starts from the current built-in
effect or loads the nodes saved with a generated shader. Choose **Add node**
to insert an input or operation, or press A on the canvas. Drag from a
card's output to an input such as A or B to connect them. Drag the empty
canvas or scroll to pan, Ctrl+scroll to zoom and press F to fit every card. Ctrl+Z undoes
and Ctrl+Shift+Z redoes. **Find output** brings the output back into view.
Select a card to see its inputs and edit a constant's colour. **Use as
output** chooses which node colors the surface. The preview samples a thumbnail
of the actor's image or albedo texture with its tint and UV settings.
If a texture cannot load, the preview shows a warning and falls back to
the tint. Box projection shows one flat face. Time-dependent graphs show
three samples.

For an unchanged built-in effect, click **Export graph** first.
**Apply graph** enables the effect and writes a new file under
`assets/shaders`. Older files stay available to other actors and Undo.
For a hand-edited shader, use **New graph** to start separately or keep
editing the WESL file outside Blockloom.

### Finite materials

For a playable example, open [Sluice yard](../docs/sluice-yard.md) from
the project library.

To try the water transfer, open a fresh 3D project. Stop Play and choose
**Living world > Set up > Finite materials**. Drag the top of the bottom
panel up for more room.

1. Choose **Add two vessels and a bank**, then **Turn on**. The left vessel
   starts full with 10,000 water tokens. The right vessel and bank start dry.
2. Choose **Preview 60 ticks**. Check where the water went and when the bank
   got wet. The preview starts from the storage cells every time. It holds
   the initial controls fixed and leaves rules, actors and saves alone.
3. Choose **Edit controls** to go to **Regions > yard > Fields**. Enter
   `valve 1, dig 0, heat 1, return 0`. Return to **Finite materials** and
   preview again. The vessels exchange water, the bank stays dry and
   the heater adds 50 heat tokens per tick. Set `dig 1` to
   reconnect the bank. A heater at zero removes up to 25 per tick. In Play,
   have your rules set `valve` and `dig` to 0 and `return` to 1 to pump water
   back to the left vessel.
4. With a field attached, **Apply** writes the entire living draft in one
   project undo step. **Drop changes** discards it. Press F5 and look under
   **While playing > Everything** for the host's tick, water and heat accounts,
   queued ticks, storage cells and controls. The default world tick lasts
   one second.

For your own layout, choose **Start with one cell** instead of the example.
Use **Storage cells** to add a vessel or pore space. Set **Wet at** to a
positive water threshold. A wet bearing has half its dry strength. Water
adds one unit of load per token. **Rests on** sends the cell's load to a
supporting cell. Leave it on **Ground** to end the chain. Zero strength
turns the failure test off. The cell becomes hot at 1,000 heat tokens plus
its **Latent heat**.

Under **Connections**, choose both cells. **Water per tick** caps the flow.
**Passive flow** and **Heat exchange** use thousandths. Keep each sum at
a cell at or below 1,000. **Pump one way** sends water from the first cell
to the second. **Earlier** gives a connection priority. A named valve needs
a positive number in the control region. Set **Watch cell** and **Open when**
to gate the same connection on a cell's state at the start of the tick.
**Add missing controls** creates new controls at zero. More than one
**Water substep** needs equal capacities, passive flow and no controls,
heating or support links.

To move something with the water, choose **Bind an actor** and select a
top-level 3D decoration or kinematic body. For the right vessel choose
**Water**, **Full value** 10,000 and **Travel (mm)** `0, 1000, 0`. A full
vessel lifts the actor one metre from its authored position. The binding
drives the actor one way. Use one binding per actor. Choose a full value
of 1 for **Wet**, **Hot**, **Failed** or **Open**. **Open** means a passive
connection to that cell is open. **Changed** reads the last tick its wet,
hot or failure state changed. **Topology** reads the field's revision.
In **Clock and limits**, use **With the game**, turn off **Time away counts**
and allow at least one physics step per world tick.

For a terrain surface that must also support bodies in a headless game,
choose **Add terrain support** and select its actor. Use a top-level 3D
terrain with collision enabled. Leave out manual colliders, rigid bodies,
controllers and actor bindings on that actor.

**Copy field** and **Paste field** exchange a recipe up to 1 MiB. Check
actor references and initial controls in the destination. **Remove field**
leaves region fields in place. A saved field needs its original recipe
and clock. After changing either, choose a fresh save slot or confirm
**While playing > Start over**. The panel's preview handles up to 256
cells and 768 connections.
Use Play for larger fields. The live panel lists up to 24 cells and 24
controls. Finite materials use the server-authoritative game. VOXEL water
levels and actor moisture keep their own behaviour.

For a single linked provider, see [Shared saves](../docs/architecture/materials.md#shared-saves).
Select **Shared save plugin**, use **With the game**, turn off time away
and save only when asked. To start a fresh run, stop Play and enter an
unused **Shared save slot** before pressing Apply. Leave it blank to
return to the default slot. The ordinary Start over action cannot reset
a shared body and its field.

Use **Carried cell** and **Grams per drop** for a moving tank. Start
with an empty cell, connect it by controlled pumps, and use the same
owner, capacity and grams per unit on the tank block. A waiting transfer
stays separate from the accepted reading. Preview alone cannot confirm
that a body can accept a change in mass.

### Simulation graph

Stop Play and choose **Tools > Simulation graph**. Each project can have
one decorative graph across its scenes. Start with **Fireflies** for
moving points, **Ink** for a spreading field, or **Islands** for a
seeded landscape. The **Firefly trail**, **Ink drift** and **Island
hopper** sample games each include an editable graph. Graphs cannot
move actors or change collision shapes. While a graph is attached, the
gameplay scene luminance sensor reads zero and exposure uses manual EV.
This keeps the decoration from feeding back into gameplay.

Try blending terrain into the ink.

1. Choose **Ink**, then **Add node > Blend**. Blend becomes the output,
   with the current flow connected to A. The draft needs a second grid.
2. Choose **Add node > Terrain**. Drag its **Grid** socket to **B** on
   Blend. Both grids start at 96 x 54. If you resize one, resize the
   other to match.
3. Select Blend and set **Weight** to 25. Press **10 steps** to see ink
   moving over the landscape. **Reset** returns to the first step.
4. To feed the mixture back into the next step, drag Blend's **Grid** to
   **Next** on the grid delay. Its **Previous** socket supplies the seed
   at the start and the last accepted value after that. Every loop needs
   a delay.

Drag a card to move it, press F on the canvas to fit the graph, and
select a card to edit its numbers or **Use as output**. Connect all
required inputs and remove unused cards. Check the CPU preview and
per-step costs. Click the preview to inspect a cell value or follow the
nearest particle by its slot. Coordinates start at the top left. Particle
positions wrap at 65,536 on each axis. **Show WGSL** lists the generated
kernels by node.
**Undo** and **Redo** work within the draft, including preset changes.

New drafts start on the CPU. The three sample games have **Allow GPU**
on to demonstrate checked compute. Each GPU answer is checked against a
CPU step, so CPU alone can be faster. **Allow CPU fallback** keeps
the decoration visible on the CPU if compute is unavailable or fails.
Clear both to keep the graph but hide it. **Apply graph** saves the
draft as one project edit. Play and check the **Run log** for the result.
The effect is centered at the origin, 640 x 360 pixels at z = -1 in 2D
or 6.4 x 3.6 m facing +Z in 3D. Older editors that expect a list of
scripts cannot open graph projects. Remove the graph in a separate copy
before taking it back to one of those editors.

### Players, scenes and blocks

Choose **Make this a player** in the inspector and preview a preset for
the scene's dimension. If Blockloom needs to change the actor's physics,
review the changes and select **Convert physics** before applying them.
Adjust the controller, motor and camera, then save a profile to reuse the
setup on another actor. In **Character motor**, use **Movement** for
speed and **Jumping** for height and number of jumps. Open **Jump timing**
to change how late a player can jump after leaving a ledge. Distances
use pixels in 2D and metres in 3D.

Use the scene name beside the panel toggles to switch scenes, create a 2D
or 3D scene, rename, duplicate, choose the default or delete a scene.
Stop playback before changing scenes. Each project keeps at least one scene.

Select an actor and search **Blocks** by name or by what you want to
do. Try "walk", "change color", "teleport" or "score". Read the hint
below a result or hover for more help. Search for "score" to make your
first variable. Try "when left arrow" and then "move left" to make
an actor move each time you press the left arrow. The block already has
the direction and distance filled in. You can change either one.
Drag events onto the canvas, actions below an event and
rounded or pointed blocks into a matching input. You can also double-click
a block or press Enter to add the first search result. A new action can
connect to the bottom of a single visible script. With several scripts,
drag to choose where it goes. If you placed an action first, click
**Add start block** to run that stack when you press Play.

Click an empty hexagon to pick a test. Try **Key held?** in **Wait until**
to pause until the player holds the chosen key. You can also drag a
hexagonal block into the slot.

Click **Space** or its arrow in **When Space pressed**. Search for a key
or click **Record a key** and press it. This also works in **Key held?**.
Escape cancels recording. To use Escape, select it in the list. You can
also search Blocks for "when E is pressed" or "hold Ctrl". In a dropdown,
a check marks the current value. Use the arrow keys to highlight a
different option and Enter to choose it.
Use the arrow next to a name to pick from your project. You can still
type a new name. Color fields accept a swatch or a hex value.
Click **Mix** on a sound block for volume, pitch, looping and routing.
You can set inputs before dragging a block or change them in the script.

Drag a block back to the palette to remove it. Undo and
redo apply to these edits. Right-click a block to duplicate, delete, cut,
copy or annotate it. Paste on the canvas of any actor in the same project.
Closing the project clears the block clipboard. Use Make a Block in
My blocks to define a custom block. Its optional inputs can be set in
the palette before a drag or edited on the canvas afterward.

In Data, make a variable, list or dictionary for the current actor or
share it with every actor. Use the checkboxes to show collection cards.

Edit groups, defaults, input rows and sensing labels directly in
`src/palette.json`. Update help and search terms in
`src/palette/guide.txt` and exact requests in `src/palette/goals.rs`.
The Rust vocabulary supplies the 3D restrictions.
Run `node check-blockwork-parity.mjs /path/to/Blockwork` to compare the
shared entries with Blockwork's catalog.
Built-in reporter verbs keep their palette labels on the canvas. The Plugins
category appears when an active package contributes blocks. Its event hats,
statements and reporters use the package's labels and argument order.

## Build a game

Choose **Project > Build a standalone game** or press Ctrl+B
(Cmd+B on macOS). Choose a platform and an output folder. Each platform
lists the tools it needs. Enable native block compilation and HDR where
supported. For Android release builds, the project must already have a
keystore and alias. Remembering passwords in the system keyring is optional.

You can cancel a running build. On success, open the output folder or
reveal the shareable ZIP. Build again keeps your platform and folder.

## Interface and Devices

Stop the game before editing Interface. Click or drag a widget from the
palette, select it in the hierarchy or on the stage, and use the inspector
to edit it. Drag a widget in a free layout to reposition it, or drag its
edge or corner handles to resize it, even inside a rotated parent.
Middle-drag to pan, Ctrl-scroll to zoom at the pointer and choose **Fit**
to return to the whole stage. Edits join the project's undo history.
Search the hierarchy by widget ID or text. Double-click a row or press F2
to edit its ID. Ctrl-click to select several widgets for moving, duplication
or deletion. To align widgets, select two or more unrotated, visible,
unlocked siblings in a free layout. Select at least three for even gaps
across or down. One Undo reverses the whole arrangement. The eye and
lock buttons affect only the design view.

Use **Timeline** to key widget properties, move keys and scrub the animation.
Preview rotation directly on the stage. Use **Layouts** to save and reuse
a whole layout or turn a widget into a component. Instances keep their
overrides until you reset them. Detach an instance to edit it independently. To make space for
per-instance content, select a container in the source component, name a
slot and choose **Expose slot**. On the instance, choose a root widget
and **Move here** to fill that slot.

In Devices, start a scan to find Android devices and emulators. Select
a device to see deployment, screen and log controls. Screen mirroring
is opt-in. The Android SDK and an authorized device or emulator are
needed to deploy. Leaving the tab closes the mirror.

## Game view on Linux

Run `./run-game.sh` from this directory to build the matching debug runtime
and editor. The script also builds the Hub and plugin worker.
Use `./run-game.sh --build-only` to stage both without opening a window.
It leaves the system installation alone. Use an absolute project path if
passing one on the command line.

Choose Game to open the current scene. Play (F5) starts the scripts
directly from Code or Game. Click the picture to give it keyboard focus.
Pause, step, resume or stop from the toolbar. In an idle scene, switch
between the editor camera and game camera with Scene. Use Move, Rotate,
Scale, Snap, Grid and Frame selected in the scene toolbar. With the scene
focused, W, E and R select tools, G toggles the grid and F frames the
selection.

The toolbar above Game stays visible during Play and pause. **View** selects
the render pass. **Aspect** and **Resolution** both start at **Free**, so
the game fills the pane at the display's pixel density. Choose an aspect
to fit that shape inside the pane and filter the resolution list. A fixed
resolution uses one device pixel per game pixel when space allows and scales
down in smaller panes. Changing aspect clears an incompatible resolution.
The settings last until you close Game.

Use **View options** (the aperture beside the grid, or beside the camera
during Play) to adjust snapping in pixels or metres,
rotation and scale. **Display** shows exposure, clipping, bloom and other
render passes. **Physics** draws colliders, bounding boxes, contacts, joints
and axes. In 3D, **Lighting** controls volume bounds, blend diagnostics
and the reference path tracer on supported devices. Check each volume's
priority, weight and overrides at the camera. **Freeze blend** shows how
each property changes from its project value through the active volumes.
Leaving scene editing turns off tracing and releases the frozen blend.
**Save EXR** captures linear output under the project's screenshots folder.

Stop playback and select a Tilemap actor in a 2D or 3D scene. Expand
**Tilemap** in the inspector to choose an image, import a Tiled tileset,
set sheet and map dimensions or configure collision. Press T in Game
or choose **Tiles**. Open **Tile sheet** to choose a tile. Shift-click to
add variants and raise Jitter to mix them. You can also enter tile numbers
starting at 0.

In the Tilemap inspector, choose **Animate a tile**. Enter the base tile,
frames per second and a sequence such as `0, 3, 15, 3`. Play the preview
before applying. **Mark a region tile** assigns a region to a tile. The
same tile can have both a region and an animation.

Paint, erase, fill, draw lines or rectangles, scatter or pick a tile
from the map. **Overlays** shows collision, regions, rooms, parallax
and 2D guides.

In a stopped 3D scene, select a terrain actor and press B or choose the
pencil icon. Drag on the surface to sculpt it. Each stroke is one undo
step. The arrows beside **Heights** switch to holes, paint layers, grass
and scatter. Adjust radius in metres, strength and falloff before painting.
Noise and Terrace also expose scale and step height respectively.

Open Run log (Ctrl + backtick) in either view. Filter by type or search
by actor or message. Click a line to read or copy the full message.
Pause log freezes the display while the game continues. Resume log
shows the latest output. Run tests (Ctrl+F5) opens the log and runs
the project's tests.

During Play the open canvas outlines blocks in green as they run and in
amber where a stack is waiting. A block that failed gets a red marker:
hover it for the reason, or click it to open the run log's errors. The
marker stays after Stop so you can fix the block. **Tools > Hide running
blocks** turns this off. Problems lists failed blocks on any actor in the
scene, and **Show block** opens the canvas on one.

Problems (Ctrl+Shift+M) lists project errors and warnings. Select a
problem to read the details, copy them or reveal the associated script
when a path is available. Profiler (Ctrl+Alt+P) shows live frame rate
and timing groups during playback. Filter by name and pause sampling
to inspect the latest, average and peak values over up to 30 samples.
Assets, Run log, Problems, Profiler, Git, Cutscenes, Living world and Creatures
share the bottom panel.

Cutscenes lays out camera shots, moves, signals, slow motion and volume
weights on a timeline and plays them in the scene view. See
[The Cutscenes panel](../docs/cinematics.md#the-cutscenes-panel).

Living world sets up a world that goes on by itself and shows what it is up
to while the game plays. See
[The Living world panel](../docs/living-world.md#the-living-world-panel).

Creatures makes families of made-up organisms for that world, offers variants
to take, change or turn down, and shows who is alive while the game plays. See
[Creatures](../docs/creatures.md).

On Wayland the compositor scales the picture. On X11 an input-transparent
child window draws it with EGL and OpenGL ES. Clicks, drags and scrolling
go to the same GPUI controls on both systems.

When a game locks the mouse, press Escape to release it. Click the
picture to capture it again. Switching windows also releases capture.
In the 3D editor, hold the right mouse button to look around. On X11,
movement follows the desktop pointer speed and acceleration. On Wayland,
a focused, running Game accepts multiple touches in the picture, including
when using MJPEG. Losing focus cancels active touches. X11 supports mouse
input only for these gestures.

If the runtime disconnects before the first frame, the view tries a
fresh GPU connection once. Systems without compatible buffers use
the MJPEG stream at up to 15 fps.
Set `BLOCKLOOM_GPUI_MJPEG=1` to force this path. Pointer capture also
works with this stream on Wayland and X11. See the
[Game view study](../docs/architecture/gpui-game-view.md).

After staging the debug binaries, run `tests/game_view.sh wayland` or
`tests/game_view.sh x11` in this directory. Append `mjpeg` to check the
fallback. The test opens a temporary project in a private KWin session,
checks keyboard and pointer input, switches tabs and exercises split view.
It changes the resolution while the scene is open on both preview paths.
It then closes and reopens Game and copies speech and project test results
from the Run log. It checks the palette background with and without the actor
tree. Before returning to the library, it edits an Interface button, changes
actor gravity, binds a gamepad action, moves and renames an asset, and
creates a 3D scene. It also previews, installs and removes the local
Health example in the temporary project. It checks the saved files on disk.
Run `tests/hub.sh` to check the separate Hub and editor processes. Each script lists
the required tools and prints the directory containing the captures.

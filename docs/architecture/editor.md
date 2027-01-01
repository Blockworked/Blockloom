# Editor frontend and Hub

The GPUI editor and standalone Hub share the project backend and on-disk formats.

## Default GPUI editor (`blockloom-gpui/`)

`blockloom` opens the library or a project. Its framed workspace hosts
Code, Game, Interface and Devices. The scene selector in `src/workspace/scenes.rs`
uses undoable backend commands and locks scene changes during play and pause.
The separate `blockloom-hub` package in `hub/` builds `src/hub_main.rs`.
It manages projects and installations through `blockloom-hub-state`.
`src/startup.rs` handles project paths, `--project` and `--new-project`.
The editor worker polls for Hub reuse and activation requests while open.

The command worker in `src/backend.rs` decodes the backend's ordered
`Event::State` messages. `src/updates.rs` applies the initial snapshot and
subsequent patches in place. It tracks changes to the actor tree, the
selected script and the Game view separately. An edit to another actor's
script leaves the active canvas alone. Save runs after 1.5 seconds idle.
Quit drains queued commands and closes the project before shutting down.

`src/block_run.rs` draws a playing game's blocks on the open canvas with
Blockstitch's run marks (see Watching blocks run in
[Blocks and scripts](blocks-and-scripts.md)). Its messages update the canvas
alone, not the rest of the window. Tools > Hide running blocks turns it off
and is remembered in `<data dir>/editor-running-blocks`.

The bottom Git tab and Version control command share a tray host with
Problems. The Git view in `src/problems/git.rs` owns file selections,
branch controls, remote confirmations and merge choices. Its Log draws
parent links in date order and virtualizes both commits and changed files.
Filtering by branch leaves the checkout alone. Text searches hide graph
links when intermediate commits are missing. The hunk editor keeps drafts
in memory. Fetch, pull preview and push run on a
separate thread and return through the same panel reply queue. Refresh
checks saved files on the command worker. Reply tokens distinguish panel and project changes.
Set up Git offers Git's default, SHA-1 or SHA-256 before confirmation.
The Git panel shows the repository's format beside the branch.
The editor blocks input during checkout
and resets the canvas, inspector, game view and other project panels on
reload, even when the folder path stays the same. See
[Version control](../../blockloom-gpui/README.md#version-control).

The native editor offers Publish to Loom in the Project menu and command
palette, with a header shortcut when space allows. Set
`BLOCKLOOM_PUBLISH=0` to hide it. It targets Loom canary until
production Loom is deployed. The sheet's Use Loom / Use Loom canary button
switches server and remembers it in `<data dir>/loom-server.json`;
`BLOCKLOOM_LOOM_SERVER=production|canary` fixes it. The server's name is
always on the sheet. Debug builds also accept `BLOCKLOOM_LOOM_SERVER=local`
for a disposable Loom server on `http://127.0.0.1:8816`. This choice cannot
be saved and does not use the system credential store. Use a separate
`BLOCKLOOM_DATA_DIR` and a copy of the project for this test.

Sign-in (`src/loom_auth.rs`) opens the system browser with loopback PKCE.
The rotating refresh token is kept per server in the OS credential store
(`src/loom_auth/store.rs`: macOS Keychain, Secret Service through
`secret-tool`, Windows Credential Manager), never in a plain file; the access
token stays in memory. With no usable store the sheet says sign-in ends with
the editor. Opening the sheet signs back in without a browser. A lock under
`<data dir>/loom-sign-in/` serializes rotation, so two editors never replay
a rotated token. Only a refused token is forgotten; an outage keeps it. Sign
out forgets locally, then revokes. Draft links are per server and account.
The default format checks a local editable copy without uploading.
**Use playable Web build** runs the hosted exporter on a background worker,
checks file digests and asks Loom whether it hosts that exact player. A check
sends only the engine filename and size. A private save sends the manifest
and its opening and scene packs. The player is registered separately. Built
games stay linked to one format, with a new game required to change formats.
Creators manage hosted releases and withdrawal in the browser. Test privately and Publish flush Save on the ordered worker,
then verify the folder owner, revision and exported content before upload.
Browser sign-in, export and network calls run off the UI thread. Only
a public action with fresh consent for the selected format advances the private draft to a
release. The game link opens the latest public version. Ordinary Save and
autosave stay local.

The sheet reads the linked game's releases from Loom when it opens and shows
what is public, waiting for review, not approved or removed. A project made an
App on Loom keeps that kind: desktop saves don't reset it, and Publish becomes
Submit for review. Withdraw takes down one public version or a pending review
after a confirmation that says what the game link will open next. A pending
review blocks sharing another revision until it is withdrawn. The last status
is cached in the folder's link journal, and the Hub's project page shows it
with Open on Loom and Copy link. The Hub never publishes.

When Loom has a newer revision than the folder last matched, nothing is
uploaded. The sheet offers Save Loom copy, which downloads the linked draft with
its media back in place as a `.blockloom` file outside the project folder (the
same file Loom's own Download gives), and Publish as new game. When a reviewer
gives a reason for a rejection or removal, Loom keeps it on the release and the
sheet and the Hub show it as the reviewer's note.

The third-person template exports its character as a sampled mesh. Loom
uses a kinematic controller capsule for the player and preserves dynamic
bodies on scenery. The sample’s collision triggers a baked fall and recovery.
Full skeletal ragdoll simulation and arbitrary desktop models remain desktop
features. Test the web copy privately before publishing.

A model with several base color textures exports them as layers of one
texture, up to 8 plus a white layer for untextured parts, with a layer index
per vertex. The layers share a 256 by 256 pixel budget.

`blockloom-app/src/loom_export.rs` keeps a 3D world's camera, sun, Director
and the settings in its `WEB_ENVIRONMENT` table, which mirrors Loom's
`environmentFields`. Keep the two lists together. Any other world setting
that differs from the starter is named by its path in the preflight error.
It also keeps 3D `Material` and point or spot `Light` components with the
dials Loom's `validateSurface` accepts, up to 8 lights and one camera per
scene, and names any other setting that differs from the native default.
`Parent` links within a scene export too. The browser player's
`blockloom-gpui/web/src/parents.rs` carries each child with its parent every
tick, and a block's move to the child becomes its new offset.
Project settings keep custom input actions (known key, button and axis
names only) and sound volumes, while quality and display reset to the
browser's own and the touch controls switch is left out. A physics material library and layer matrix export as they
are, and a collider's library material must be one made for its world.
A `PlayerCamera` exports with any values its own checks allow, given a
`Camera` on the same actor. The browser player starts the view behind the
body, turns the body in first person when asked, and Loom's renderer trails
the eye by the camera's smoothing.
A 3D `Emitter` exports when its dials are already in the inspector's
ranges and it uses no ribbon, mesh-surface spawn, flipbook image, lit or
soft particles. `blockloom-gpui/web/src/particles.rs` steps each emitter on
the native CPU pool within the world's particle budget, colliding through
Rapier, and sends every live particle's position, size, color and turn in
the frame. Loom's `src/particles3d.js` builds one quad per particle on the
CPU with the native soft dot.

The desktop editor keeps the bottom tab strip visible even when the bottom
dock is closed. `src/workspace/dock_tree.rs` stores a normalized binary split
and tab tree for each peripheral edge (Left, Right and Bottom) around the
protected Code, Game, Interface and Devices center workspace. `PanelId` treats
all eight built-in panels (Actors, Inspector, Assets, Run log, Problems,
Profiler, Git and Cutscenes) and every declared plugin panel (`PanelKey`) uniformly so
any panel can tab, split, resize, hide or detach independently. `normalize()`
enforces single-mount ownership across all dock edges, detached windows and
hidden homes, and `resolve()` folds cramped docks or splits per frame without
mutating saved sizes, split ratios or paths. When both sidebars cannot fit,
`prefer_left` keeps the last requested side visible. Opening a panel or
the block palette exits Split if both panes would leave too little room.

`src/workspace/docking.rs` renders leaf tab bars with leaf-scoped IDs, edge
and five-zone split drop targets, axis-aware region and split splitters, and
pushed-state detached native GPUI windows. `Detached::render` never reads
`Editor`, avoiding cross-window entity subscription leaks, drops its mounted
view before deferring window close, and blocks keyboard input while a Git
checkout reloads the project. `Inspector` is hoisted out of `Actors` on native
builds so both panels dock, resize and detach independently while `web.rs` keeps
its combined sidebar.

`src/plugins/windows.rs`, `src/plugins/dock.rs`, `src/plugins/panels.rs` and
`src/plugins/records.rs` key live panel hosts by plugin ID and declared panel
name (`Mode::Panel(PanelKey)`). The persistent Plugins modal (`Mode::Manager`)
renders panel status and dock action cards instead of mounting live hosts, so
no plugin form is ever mounted twice. Replies route by request token across
panel hosts and the manager, `panel_args` flushes all graph boards and checks
siblings in deterministic key order, dirty record forms edited elsewhere keep
their local draft behind an explicit Overwrite or Revert conflict prompt, and
absent plugins with unsaved drafts stay dormant without losing edits.

A [scene component panel](plugins.md#editing-a-scene-component) binds
its own commands to the actor that holds the component.
`src/plugins/panels/scene.rs` refreshes the sheet on source changes
including undo and redo. Inspection tokens exclude older answers.
The dock stays in place while the slider submits the most recent value.
One pointer drag has one history session, scoped to the owner and command.
The slider handles arrow keys and leaves the editor shortcuts available.
Apply reads mounted number and text fields before transferring focus,
including the last field if its edit event has yet to arrive.
The [Four space](../../plugins/four-space) panel uses this path to scrub
a section without storing its meshes in project history.

For a command with `editor_output`, the panel keeps the preview picture,
summary and host review together on that form. A review shares a row
with its picture where space permits. These forms scroll directly so
the wheel still works when the list shrinks after a review. Changing a
value clears the review. Leaving a field unchanged keeps it.
Apply flushes the focused field and submits the host review
only if it still belongs to the active form. The player repeats the
query before the editor writes anything. [Voxel stamps](../voxel-stamps.md)
use these controls to create documents and append terrain edits.

The Block shapes panel (`src/plugins/solids.rs`) mounts for a declared
`asset` item bound to a blockset field. It edits one local draft at a
time. Save checks the resource payload, then submits one change to the
inline list or one atomic asset write. The optional `expected` map on
`write_text_asset` checks the index and referenced definitions under the
project lock. A changed source leaves the draft available. Reload reads
from disk and Discard replaces a dirty draft. Undo and Redo stay local
to the open block. Save an undo to apply it to the game.

The panel compiles the selected solid with the same pure Rust format and
geometry modules as VOXEL. Surface projects the exposed polygons. Collision
shows the terrain triangles. Pick casts against their clipping planes. These
previews inspect the recipe. Play uses the selected native player to
validate the whole block registry and install the physical terrain.
The Hex post preset edits the source polygon in vertex order. Surface
marks its selected top corner after the state's quarter turns. Bevel
replaces a point with two points snapped to 1/4096. The draft validates
every point and height edit before adding it to local undo history.
The texture projection choice changes only the material.

The panel also reads `block_names.rs` from VOXEL. It shows which name
and default ID win when two spellings differ only in ASCII case. Warnings
cover inline definitions and files together. New block skips occupied
IDs, including the implicit level states of fluids.

`src/workspace/layout.rs` saves workspace choices, peripheral dock trees,
region sizes, split ratios and detached window bounds under `layouts/v2` in
the local data directory, keyed by a hash of the project path, with read-only
fallback migration from `layouts/v1`. Writes are atomic and debounced; closing
the main window, quitting the app or switching projects flushes pending writes
before closing detached windows. Layouts exclude form contents and commands.
Restoration skips unavailable panels while keeping dormant plugin placement,
and `fit()` tolerates slightly negative OS window-frame offsets when checking
bounds against attached displays.

The native Inspector keeps actor identity, Transform, Appearance and
attached components in a single scroll view. The selected actor and
**Add component** stay within reach. The picker in
`src/sidebar/inspector/components.rs` searches names and purposes across
the registry, physics, player and behavior controls. It filters by
dimension and prerequisites. Existing components expand in place.
Adding one opens its section and scrolls to it. A search can also
reveal an existing component. Use the tracked scroll handle to keep
keyboard selection visible. The physics and player
editors own their specialized components, including Camera. The physics
editor shows named collision layers and preserves the other bits when
a checkbox changes.

Property forms load on demand and keep expanded groups across edits.
Fixed arrays have named axes. `ui.option_labels` changes the displayed
names while writes retain schema keys. In `src/plugins/picker.rs` the
form supplies the field bounds, and the picker fits the choice list or
color controls inside the same pane. This keeps the native game surface
clear. Only long lists and file pickers need a search box. The worker
checks the project,
scene, selected actor and playback state, then merges only changed fields
into the latest component. Conflicting edits fail without overwriting
newer values. Each change uses the existing component commands and
undo history.

In Appearance, States offers [footsteps](../audio-gait.md) for strided 3D
blends. `src/sidebar/inspector/appearance/gait.rs` edits by cue ID so a phase
edit can reorder the rows. A matching marker strand that plays the same file
gets a warning. Both requests remain available to the author.

`src/commands.rs` routes command search, shortcuts and toolbar actions.
The Project, Create, Tools and Window menus in `src/workspace/menus.rs`
share command labels, availability checks and shortcuts. Short windows
page through menus. The empty Code canvas in `src/first_script.rs` uses
Blockstitch's palette activation to insert a start event in desktop and
both web views. Closing the start panel affects only the view and
resets when the selected actor changes. The Hello example uses `paste_instructions` with fresh IDs
and a visible insertion point so the entire stack undoes together.
When the only stack starts with an action, a second prompt can prepend
`WhenStarted` using the usual `add_instruction` command. It leaves the stack
in place. Dragging a palette block hides these prompts.
`src/shortcuts.rs` resolves the editor actions against the shared keymap
and user overrides. The palette sends a fixed set of diagnostic queries
to the Run log. Each accepts an empty argument list. Project settings
in `src/project_settings.rs` keep drafts in the dialog until Apply.
Performance writes the [VR mode and refresh preference](vr.md#graphics-modes-and-frame-timing)
through `set_quality`. Android's room switch uses `roomSurfaces` in
`set_android_settings`. Neither switch starts a headset session in the editor.
[Soundscape](../audio-settings.md) groups the open scene's playback, room,
score, weather, ducking, underwater and hearing rules into one undoable
`set_soundscape` command. Timing checks decode both stems on a background worker.
Audio and lighting pickers list project files off the UI thread. For lighting, Apply
checks the scene and file and dispatches `set_scene_lighting_asset` with
the scene ID. Selecting Scene lighting unlinks the file. The Assets tray
offers the same command via its checked assignment worker.

The Assets panel verifies the project, scene and material target on its
worker before placing prefabs or assigning shared assets. Plugin status
runs on demand. Audio uses a Rodio player on a dedicated thread that
releases its output when the selection changes or the panel closes.
It queues the clip before connecting to the mixer so the first frames
use the file's channel count and sample rate. It appends 150 ms of
silence to the preview queue so device buffers can drain. The WAV stays
unchanged. The preview plays the source channels. Check
[positional and mono cues](../audio-mono.md) in Play.
The Director and linked environment controls live under
`src/project_settings/`. The material editor in `src/scene_tools/` keeps
preview generation and shader checks separate from applying scene edits.

The [sound effects baker](../audio-sfx.md) lives in `src/assets/sfx.rs`.
Preview and bake call the same integer PCM encoder in `blockloom-app/src/sfx.rs`.
The project worker stages four WAVs and a versioned manifest together.
`commands/sfx.rs` verifies that set before adding an undoable custom block
to the selected actor. Its ordinary PlaySound slots let the asset index,
rename commands and Loom exporter see every variant.

`src/assets/art.rs` opens the drawing and model editors from Create,
Assets and the inspector. On save, `art_file.rs` checks the original file
for changes, replaces it atomically and requests a reimport. A PNG stores
its shapes in a private `blAr` chunk. A GLB stores its parts in
`extras.blockloomModel`. Web Studio imports those same files and keeps the
editable data beside the rendered pixels and mesh in its Library. Both
editors load the Lily Pad Launch example from `physics::sample::lily_pad`.

**Save and use** captures the project, scene, actor and original look when
the tool opens. After the file is saved, `use_asset.rs` checks that target
on the command worker before assigning it. Undo restores the actor's old
look and leaves the saved file in Assets.

Assets, Run log, Problems, Profiler, Git and Cutscenes each open as independent dockable
panels, defaulting to the bottom dock and movable to any dock edge, split or
separate window. `src/backend.rs` tags diagnostic and version-control replies
with `ProblemsSource::{Checks, Git}` so Problems auto-refresh and threaded Git
commands coexist without dropping each other's responses.
`src/assets.rs` requests listings on navigation and refresh. Search
waits for 180 ms of idle time and uses the backend's project-wide
file search. The list renders visible rows only. The plugin manager
in `src/plugins.rs` previews package changes before submitting them.
Its engine panel distinguishes an installed player from a build kit.
An exact match can play after package review. A missing or mismatched
package takes the ordinary runtime build path.
Both views match command replies by request ID so closing and reopening
a view cannot apply an older result to the new view.

`src/assets/references.rs` gives plugin forms a searchable, read-only
file list alongside the form. The tray and the embedded list use the
same drag payload. Asset fields in `src/plugins/picker.rs` check the
source listing, project and requested file type, then check that the
file still exists before submitting a project-relative path to the form.
Saving follows the same validation and undo path as a picker selection.

`src/cutscenes.rs` is the [Cutscenes](../cinematics.md) timeline.
`cutscenes/model.rs` says what a press, drag or added mark does and
`cutscenes/fields.rs` what the fields read and write, both without GPUI, over
the reel edits in `blockloom-core`. A drag is worked out from the reel as it
was at the press and saved on release with one `set_cutscene`. The panel
tells the world what to show with `show_cutscene`; a playing preview runs on
the world's clock and the panel's own, so it is sent once and not per frame.
Hiding the panel gives the scene view back.

Graph previews can add a bounded placement report under the source and
generator in `src/plugins/preview.rs`. Invalid or missing optional counts
leave the picture and its provenance intact. Paired graph forms and write
reviews use direct scrolling. Replacing their contents while a request is
pending can clamp the scroll position while a wheel animation is running.

`src/problems.rs` debounces checks and discards superseded replies.
`src/profiler.rs` samples runtime status while visible and keeps a
rolling window of 30 samples. Pausing the profiler leaves playback running.

`src/build_game.rs` uses the backend's build jobs. Platform probes run on
a separate worker because checking the toolchains can take several seconds.
The dialog matches replies by request token and polls one job at a time.
A cancellation requested before startup waits for the job ID. A desktop whose
export platform isn't here gets **Download and build**, which is one job.

`src/sidebar.rs` caches actor names, component search terms and tree order.
Only the visible range gets row elements. Actor switches reuse the palette
and canvas and reset the view. `src/dialogs.rs` handles actor and Data
actions with Blockstitch controls. `src/shortcuts.rs` reads saved keymap
overrides for supported actions. See the [GPUI guide](../../blockloom-gpui/README.md)
and [Game view study](gpui-game-view.md) for interaction and runtime details.

`blockloom-node-canvas/` is the generic typed node canvas from study 048. It
has no GPUI dependency. It owns the viewport, placement, culling, hit tests,
the pending link and the keyboard cursor. A `CanvasDocument` owns the graph,
validation and undo; `GraphDocument` edits a plugin `GraphDef` with its layout
saved beside it. Its tests check culling and hits against brute force on 4,096
cards and keep a single edit under one 60 Hz frame in release.
In GPUI, `graph_canvas.rs` paints its culled `Frame` and passes keys and the
pointer through; a plugin panel's `graph` item (`plugins/graphs.rs`) puts one
over a resource field and writes the graph into the resource form once edits
settle, so serializing a 4,096-card graph never lands in the edit's frame.

The material panel edits its shader graph on this canvas. The old material
board, with its list view and click-to-link, was removed once the canvas
could do everything it did, plus zoom, drag links and undo.
`scene_tools/graph/document.rs` is the `CanvasDocument` over `ShaderGraph`:
card ids stay stable while removal reindexes nodes, positions stay out of the
saved graph, and edits reuse the same connect and remove checks the board
used, so the saved graph and WESL are what the board wrote. Graphs stay
capped at 128 nodes. `scene_tools/graph/canvas.rs` mounts it in the panel.
The side panel's colour values, Use as output, Remove node and the node list
all run as canvas edits, and each change is copied back into the draft, so
Apply writes exactly what the document holds. Moving cards does not dirty the
draft. The colour fields are rebuilt only when they no longer show the
selected node, so typing keeps focus and undo still shows the old value.
Added cards read the output and the base colour and are relinked on the
canvas. The world generation board (`node_canvas.rs` on its branch) should
become a read-only adapter onto this canvas once both merge.

### Continuous portal tests

On a disposable 3D project, start the native editor with
`BLOCKLOOM_PORTAL_LAB=1`. Stop playback, select **Hall** in the Doorways
sample and expand **Room**. **Preview conversion** starts a local draft.
For an empty doorway choose **Draft a pair** and pick another Room as B.
The controls use metres for the shared size and the two offsets. Enter
world XYZ angles in degrees to turn each opening about its fitted center.
Leave a real gap in each wall and add solid colliders for the jambs.

The panel resolves both openings through `Doorway3::new`. It shows the
effective size, center, outward normal and up vector at each end. If a
legacy opening shrinks or slides, the panel shows how much its size or
offset changed. The pilot requires the requested
size and offsets to fit both faces. It supports one pair per scene for
native single-player tests with a matching editor and runtime. This
geometry preview does not certify a player build or wall clearance.

Leave **Move openings** off for a static pair. Turning it on reveals a
shared period from 0.5 to 120 seconds and two world-space velocity
vectors per opening. Each linear velocity has a maximum magnitude of
16 m/s. Each angular velocity gives a rotation axis and signed rates in
degrees per second, with a maximum magnitude of 180 degrees per second.
A zero vector keeps that part of the motion fixed.

Both openings follow the same back-and-forth cycle, starting at the
authored poses with the specified velocities. **Cycle preview** samples
the runtime's `Doorway3::sample` at quarter cycles. At 25% and 75% the
openings reverse direction. At 50% they pass their starting poses in
reverse. Leave space for the full sweep. This motion moves the openings
only. Room actors and their walls stay in place. Turn **Move openings**
off and apply to clear the motion while keeping the pair.

**Apply pair** sends one `set_actor_component` for the source Room. The
backend compares the draft revision, selection and folder ownership under
the project lock, then checks every scene with `validate_continuous_portals`
before recording undo. Edits, undo, reload and Play expire the draft even
before idle save. Selecting the receiver shows both ends read-only.
**Remove pair** clears the two-way link. Use it before moving, resizing,
duplicating or deleting either room or switching this scene to 2D.
Undo restores the previous Room.
Without the opt-in, normal projects retain their existing doorway controls.

To try a round trip in Doorways, set **Turn A** to 37 degrees on X,
keep the other five angles at zero and apply the pair. Press Play.
Tap D to send the crate into the shaft. When it comes to rest, tap A
to retract the teal paddle. Let it finish, then tap S to return the crate.
The crate should arrive back in the hall with its original orientation.

### Authoring a curtain

With the same native opt-in, stop Play and select a 3D actor with no
physics, parent or scale change. Choose **Add component**, then **Curtain**.
The top centre of the sheet follows the actor's rest placement. Use
**Top edge** to hang it or **Free all** to release every point. Drag
across empty lattice points to set pins. Start on a pin to erase. The
arrow keys move the cursor and Space toggles its pin.

Choose World or a pin actor in the same scene. Use an animated actor for
a prescribed rail or a dynamic body that should feel the load. After a
custom pin layout, changing the grid requires choosing a new layout or
returning to the original resolution. **Apply curtain** commits the whole
draft in one undo step. **Edit curtain** reopens it. **Remove** restores
the original Look during Play. A new selection, edit or Play session
invalidates a pending draft.

For the playable controls, see [authored fabric](physics.md#authored-fabric-studies-451-and-455).

### Finite materials

The [Finite materials panel](../../blockloom-gpui/README.md#finite-materials)
in `blockloom-gpui/src/living/materials.rs` edits the optional
`LivingSpec.materials` in the existing Living world draft. No field is
allocated on opening the panel. The example adds missing controls to its
region and preserves existing values, including case variants. The clipboard
carries only a versioned `FieldSpec`. Region values, saved inventories and
running actors stay in the original world.

Storage cells, ordered connections, actor bindings and terrain supports
use the living form's own editors. A connection displays cell names and
stores zero-based indices. Removing an unused cell adjusts later indices.
Renames update support, watch and binding references within the field.
Actor choices show names and save ids, including the plain actor id list
in `terrain_supports`.
The list shows 32 items per page. A fresh CPU `Stepper` previews 60
intervals using initial control values for up to 256 cells and 768 links.
A change clears the preview. During Play, the existing living watch supplies
the last host report, including material totals and pending work.

A field holds edits to the living document until Apply or Drop changes,
including changes to the clock and control region.
`set_living_world` receives the project path, expected living document and
replacement. The backend compares the path and old value under its project
lock. It refuses changes during Play when either version has materials,
checks enabled recipes against the current project's actors and clock,
and passes the document through the living validator before the usual
project undo, auto-save and runtime sync. Other living clients can keep
using the existing one-argument command. The editor never advances or
replaces a saved field on Apply.

#### Native editor check

Run the focused checks from the repository root. The last command needs
a built editor and runtime, Xvfb, xdotool, DBus, AT-SPI and Python with
dbus and Pillow. It runs in a private X11 session and prints the capture
directory. The test changes the bank, heater and clock through the UI,
checks two previews, refuses a capacity below the wet threshold, and
undoes and redoes the whole field. With Play enabled, it checks the
live wet onset and each inventory in the compressed save on both sides
of a process restart. A later capacity change must refuse that save and
leave its bytes intact. The output includes screenshots, accessibility
trees, both snapshots and hashes of the binaries and evidence.

```sh
cargo test --locked -p blockloom-app --test matter_editor
cargo test --locked -p blockloom --bin blockloom living::
cargo build --locked -p blockloom -p blockloom-runtime
BLOCKLOOM_TEST_PLAY=1 python3 blockloom-gpui/tests/finite_materials.py target/debug/blockloom
```

The Linux check used a private 1280 x 900 Xvfb display with
`VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json` (Lavapipe).
The bank first became wet at tick 32 in the original two-vessel preview.
The test then set capacity to 2,500 instead of 2,000, turned on the
heater and chose a 100 ms tick. The bank first became wet at tick 28
in both the new preview and Play.

| Editor process | First tick seen | Saved tick | Left | Right | Bank | Heat supplied | Heat removed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| New project | 4 | 32 | 6,160 | 3,226 | 614 | 1,600 | 0 |
| Reopened project | 34 | 40 | 5,200 | 3,994 | 806 | 2,000 | 0 |

The pause tick varies with UI timing. The test independently calculates
the expected transfers up to each observed tick, then checks the live rows
and the compressed save. Both retained 10,000 water tokens, the wet
crossing at tick 28 and topology revision 1. A subsequent edit to capacity
2,400 blocked adoption of the saved world. The last compressed copy stayed
byte-identical and Undo restored the recipe. This check covers desktop
authoring and persistence. See [material qualification](material-validation.md)
for the separate performance work.

### Checkpoint rooms

New project offers Checkpoint bridge and Checkpoint supply in 2D.
Checkpoints edits viewing, importing, travel and archive access in
offline builds. In these two rooms the input script page can create, attach or detach
`assets/scripts/controls.rs`. Detach preserves the file. Use Code to edit
the Controls actor's [key handlers](blocks-and-scripts.md#checkpoint-commands).

An ordinary project can opt in under **Project settings > Checkpoints**.
Start with Empty 2D, delete Player and Ground and save. The sole owner must
stop Play and apply this change alone. The backend checks the current
revision, permissions, index and scene against the exact saved project. It
publishes the reader guard in the index, keeps the scene bytes and clears
edit undo. Reopening an ordinary project never enables the feature.

In the opted-in scene, Add actor, Inspector and Code remain available.
Use square and ball shapes with transform, visibility, layer, size and color.
The Events palette offers single-key handlers including a dialogue choice
based on an imported observation. Inspector edits compare the selected
actor and recipe in the UI with the worker's full project again at use.
The backend can save an unfinished strand for editing. Play and Build
require a complete program and at least one shape.

Play checks the current saved owner and revision, then launches the local
runtime in a separate window. Stop closes its input pipe. Losing the
owner, changing the revision or changing a required permission ends
the preview. The editor never installs a checkpoint room in the ordinary
world host. Build only offers the host desktop and packages the saved
recipe. The shell uses `create-checkpoint-project` for the two fixed rooms,
`enable-checkpoint-scene` with the current absolute path and projectId for
an existing scene, and `set-checkpoint-room` for permissions.

### Simulation graph

**Tools > Simulation graph** opens `blockloom-gpui/src/simulation.rs` while
Play is stopped. It uses the same `GraphCanvas` as the material editor.
Its `Document` adapts the optional project-wide `simulation::Graph` in
core. Node IDs identify resource versions. Ports carry points or scalar
grids. Feedback enters a delay at **Next** and reads the last accepted
step at **Previous**. Before the first step, the delay uses its own
initializer. The editor rejects cross-type links and cycles within a
step. Missing links can stay in the draft with ID zero while the creator
rewires the board. The core validator checks exact dimensions, reachability
and budgets before Apply becomes available.

The board keeps 64 edits including layout, presets, output selection and
execution choices. Each edit, undo or redo advances a local revision.
The panel runs one CPU preview job at a time, drops stale results by
revision and releases replaced images. The checked plan supplies the
preview, dispatch and byte counts and read-only WGSL for each node.
Clicking a preview tracks one cell or a stable particle slot across
steps. An edit clears the selection before the next preview.
The preview never advances the game or grants GPU execution. Play reports
the device outcome in the Run log. With a graph attached, gameplay scene
luminance reads zero and exposure uses manual EV so the visual output
cannot drive sensors.

Apply and removal go through the ordered editor worker. The backend
rechecks the graph, project path, active scene, stopped state and original
graph before replacing it in one project undo step. A stale dialog keeps
its error and draft. Existing projects omit this field until Apply.
The shell's `check-simulation preset=Ink` returns the same plan, per-node
source and up to 16 words from the CPU's first step. Without arguments
it checks the current project. `set-simulation` takes `path`, `scene`,
`expected` and `simulation`, using JSON null for an absent graph.
The hosted Loom copy has no simulation evaluator. It drops a graph only
when the author allows hiding and leaves the source project intact.
Standalone Web builds can still use the CPU fallback.
See the [editor guide](../../blockloom-gpui/README.md#simulation-graph)
for an example with a second grid and feedback.

### Multiplayer simulation profiles

Open **Project settings > Multiplayer** with Ctrl+, and choose a **Simulation
profile**. Existing projects use **Server authoritative**. The LAN switch,
guest limit, port, announcement and touch menu settings keep their existing
meanings. The project omits `multiplayer.cohort` in this mode.

For a two-player integer arena, stop playback and start with one empty 2D
scene at 60 Hz. In a new starter project, remove Player and Ground. Keep
game systems, shared stores, plugins, Workbench and other simulations out
of this project. The editor checks the active actor list and other pages'
pending changes before Apply. The backend checks the full project and
rejects folders containing `plugins.lock` before recording one undo step.

- **Confirmed arena** displays the state after each confirmed tick.
- **Rollback arena** also previews the local player's movement. The client
  replays pending moves after a correction. Scores and effects wait for
  confirmation.

Set **Stars to win** from 1 to 20. In **Cooperative play**, players take
turns collecting stars toward a shared score. **Gate step (ticks)** sets
how long each gate stays at a track cell, from 1 to 600 ticks. **Star seed**
sets the sequence of star locations. Use a decimal integer from 0 to
18446744073709551615.

Edit **Arena layout** directly, one line per row. Use 5 to 13 rows of equal
width, each 5 to 21 cells long. Place one `1` and one `2` for the players,
at least two `*` for possible stars, `#` for walls and `.` for floor.
Give each moving gate a single horizontal track of two or more adjacent
cells, using `=` for one track and `~` for the other.

**Cooperative relay** loads a map with pressure pads and barriers. Hold a
`+` pad to open every `|` barrier for the other player. Both players see
the pads occupied at the start of the tick. Keep at least one pad reachable
when the barriers are closed. Test the timing with both players after
editing. **Star ferry** loads the competitive map. These presets change
only the map and cooperative switch. **Restore layout** resets both to
their values when the dialog opened.

Switching between arena profiles keeps the board and seed. Apply rejects
a stale draft if the saved arena changed. Applying **Server authoritative**
removes the arena and leaves LAN off unless you enable it. The other LAN
preferences survive the change.

The Code tab shows the map with every possible star location. **Edit arena**
opens the Multiplayer page directly. A wide dialog shows the draft map as
you type. Save the project and press **Play** on Linux x64 for a temporary
local match. `arena.rs` starts the adjacent player as an external host.
Closing the control pipe on Stop, checkout or project close ends both
windows. A late exit from a different preview cannot stop the current one.

The [arena player](../multiplayer-arenas.md) also accepts separate host
and join commands for persistent sessions. It has its own seats and
integer gate rules. Ordinary Game view playback, Build, Publish, LAN
announcements and guest setup are unavailable for an arena.

### Multiplayer blocks

**Project > Multiplayer** opens `multiplayer.rs`. While stopped, the panel
reads motors from the frontend's active actors and checks player action
copies. `add_guest_player` and `add_guest_actions` apply undoable edits
through `multiplayer::players`. During Play the panel manages the session.
It tracks `LanSessionStatus`, previews the invite endpoint on paste and sends
join or leave through the running game's bridge. Closing the panel keeps the
session alive. A stopped run drops its private invite. The Android player
offers the same controls through its [touch menu](../multiplayer-lan.md).

The browser lists **Multiplayer** under Events, after Input. This is
the native Players section with LAN verbs omitted. The join and leave
hats take a player number or a blank field for any guest. The same section
contains player count, player connected and player key down. The number
slot accepts a reporter, and the key menu offers the arrows and Space.
The GPUI catalog in `blockloom-gpui/src/palette.json` defines labels,
slots, units, toggles and flat rows. Shared control, collection and operator layouts come from Blockstitch.
`node blockloom-gpui/check-blockwork-parity.mjs /path/to/Blockwork`
checks the shared catalog and equivalent host layouts. Engine-specific
units and supported arguments remain local to each host.

`src/palette/guide.txt` gives each catalog entry a description, extra
search terms and optional comma-separated aliases. Names and aliases
rank ahead of description text. Verb and plugin schemas supply their own
guidance. Both editors enable wrapping for previews and placed rows.
Zoom leaves line breaks alone. Activating a palette entry can extend the
only visible stack when its end accepts a connection. A yes/no block can
fill a single empty condition. If placement is ambiguous, the canvas
finds room for a separate block. Dragging still selects an explicit target.

`src/palette/guide.rs` also builds the condition menu from the available
boolean operators. It uses each operator's palette defaults, inserts the
verb selector and keeps package reporters in editor argument order until
the usual command conversion. `src/palette/inputs.rs` builds one set of
choices for drafts, placed instructions and nested reporter arguments.
It refreshes on selection and project changes. Native asset discovery
reads the resource index, rig and assigned screens off the UI thread.
Studio reads its local project library. Menus preserve free typing and
value drops. Pass the current choice index through the hit target so a
checkmark follows the saved value while keyboard focus moves. The kit in
`src/frame_controls.rs` opts form controls into the same dropdown style.
Studio keeps its native select elements and styles the popup in browsers
that support customizable selects. The `palette::audit` tests check visible
fields, dropdown values, reporter arity, default values and 2D restrictions.

### Android exports

App settings checks the SDK, NDK, JDK, both Rust targets, bundletool and the
release player archive. Project settings owns the application ID, version and
release key selection. `build_game.rs` handles key creation, the AAB options
and installing splits on a selected device. It also opens the phone listing,
captures foreground screenshots and checks store assets. The same shell operations are
listed in [Android and Google Play](../android-play.md).

## Hub coordination

`blockloom-core/src/hub.rs` holds the Hub's say over the editor. The running
installation comes from `BLOCKLOOM_INSTALLATION` (set by the Hub) or the
manifest beside the executable; a project's binding is `.blockloom/hub.json`.
`open_project` refuses a mismatch with a `wrong-editor:` error unless
`other_editor=true`. Closing paths return a `save-failed:` error instead of
dropping unsaved work unless `discard=true`. The project list
(`library::list`) never prunes: missing folders come back with
`available: false`, and `locate_project`/`forget_project` recover them. The Hub
reads and writes the same `projects.json`.

The editor's Dashboard re-reads the library on a timer and on window
activation (`refresh_library`). `ProjectEntryDto` carries
`installation_label` and `wrong_editor` so a card names the editor and flags a
mismatch. `open_project`'s `other_editor` copies the project file to
`.blockloom/backups/` first and `rebind` makes the running editor the
project's. The Hub's service has `backups` and `restore-backup`; `focus`
reports `acknowledged`; polling goes through `HubService::poll`, which never
sets busy. The editor/Hub file formats are pinned by
`blockloom-core/tests/fixtures/hub-contract/`, read by both
`blockloom-core/tests/hub_contract.rs` and `blockloom-hub-state/tests/contract.rs`.

`blockloom-hub-state` is the whole Hub service: the project list,
who holds a project, binding, snapshots, focus, starting or reusing editors,
and installing, downloading and building them (`manage.rs`: the operation
lock, release and dev installs, `tools.rs` the shared tool cache,
`fetch.rs` bounded HTTPS downloads that resume and retry plus safe zip/tar
extraction, `toolchain.rs` Android Rust targets, Java and the Android SDK/NDK
from their official sources, `github.rs` private catalogs through `gh`,
`run.rs` cancellable builds and copies, `stage.rs` the one-rename swap into
a slot). The Hub window runs it as `blockloom-hub --hubctl <command>`, so it
needs no Python; `just hub` and `scripts/hub.py` forward to
`blockloom-hubctl`, and the Python left beside it (`hub_install.py`,
`hub_download.py`, `hub_process.py`) only serves `just replace` and release
packaging. A cancel is the file named by `BLOCKLOOM_HUB_CANCEL_FILE`. Open and New
project reuse an idle editor: the editor's `hub_poll` (every 1.5 s, GUI-only)
publishes `<data dir>/blockloom/editors/<pid>.json`, the Hub drops
`<pid>.request.json` beside it and waits for `<pid>.reply.json`, and a new
process starts only when nothing idle answers.

## Crash reports

`blockloom-core/src/crash.rs`. The editor (`blockloom-gpui` main) and the
runtime it starts (`Launch::Editor` and the Linux child Game view) install a
panic hook; built games never do. The first panic in a process writes a
`Report` to `<data dir>/blockloom/crashes/<unix>-<pid>.json`: the message,
`file:line`, thread, a forced backtrace, the version, OS and arch, and the
last 200 lines `crash::note` saw (`AppState::push_log` notes every line but
`say`), with the home folder's path replaced by `~` and each field capped
under what the site takes. Nothing is sent from the hook.

Sending is opt-in. `crash-reports.json` in the data dir holds `send`
(off by default), which App settings' Crash reports switch flips through
`set_crash_reports`. When the Dashboard opens it asks `crash_reports`: with
`send` on it calls `send_crash_reports` straight away, otherwise a notice
offers Send, Always send, Don't send (`discard_crash_reports`) and the
privacy policy. `crash::send` posts the file as JSON to
`crash::DEFAULT_URL` (community.blockworked.com's `/api/v1/crash-reports`,
or `BLOCKLOOM_CRASH_URL`) and deletes it once the site has it; a failure
keeps it for next time. The site's side lives in blockworked.com's community
Worker (`src/crash-reports.ts`): no account or address is stored, a network
hash rate-limits 20 an hour, copies group by a signature of where and what
(numbers left out), staff read them at support.blockworked.com/crashes, and
they expire after 90 days. Native crashes (a signal, not a panic) write
nothing yet.

## AI and MCP

The editor has no model client, provider keys or account bridge for inference.
`blockloom-app/src/mcp` hosts an opt-in MCP server, and
`blockloom-app/src/bin/mcp.rs` builds the `blockloom-mcp` stdio bridge AI
clients launch. The AI toolbar button opens `blockloom-gpui/src/mcp_ui.rs`:
the enable switch, access level (read, edit or full local access), connected
clients, quick connect and a copyable JSON config. `Host::request` answers the
worker's `_gpui_mcp` command; `Host::status` returns clients, quick-connect
state and studio info.

Settings persist in `<data dir>/mcp-server.json`, disabled by default with
edit access. While enabled the host listens on
`<data dir>/mcp/<studio_id>.sock` on Linux and macOS. On Windows
(`mcp/transport.rs`) it listens on an ephemeral 127.0.0.1 port instead and
publishes `<data dir>/mcp/<studio_id>.port`, JSON with the port and a random
per-listen token; a TCP connection's first line must be
`{"op":"auth","token"}` or it is refused and closed.
`BLOCKLOOM_MCP_TRANSPORT=tcp` selects the TCP path elsewhere, which is how
`tests/mcp_tcp.rs` covers it from Linux. The bridge speaks newline JSON
`hello`/`info`/`call`/`ping`, discovers every endpoint file, sends each editor
the client name and version and routes every tool call by `studio_id`.
`list_studios` runs in the bridge; `call_tool` checks the access level and runs
every other tool in `blockloom-app/src/mcp/tools.rs` against the live
`Backend`. `run_commands` wraps its batch in `commands::begin_batch` /
`end_batch`, which open a `Tracker` group so every edit in it joins one undo
step; on a failure the group is rolled back (`atomic`, the default) and the
redo stack it cleared is put back. An undo, redo or reload mid-batch breaks
the group, and the reply says so instead of merging steps. Quick connect (`quick.rs`) merges the `blockloom` entry into Claude
Code, Codex CLI, Cursor, Claude Desktop or VS Code configs and only removes
its own entry. Tools cover project inspection, script/text reads and exact
multi-edits, an allowlisted blockloom-shell authoring batch (`run_commands`),
Play controls, input, live play state (`get_play_state`, from the last
`RuntimeMessage::Status`), game-view screenshots (`capture_screenshot`, one
`GET /frame.jpg` from the preview sidecar, scaled and returned under
`tools::IMAGE_KEY`, which the bridge sends as an MCP image block), tests,
console and the built-in skills under `mcp/skills`.
Publishing, account changes, builds, Android tools, plugins, crash reports and
destructive project commands stay outside the tool catalog.

The earlier collectible preview dialog and offline Codex probe are gone.
`blockloom-core/src/agent.rs` remains the shared staged collectible recipe for
the web Studio connected-agent experiment.

## Room layout

Projects and Tools use the same Rules, Rooms and Review panel as the
`layout_status`, `layout_analyze`, `layout_preview`, `layout_cancel` and
`layout_apply` dispatch commands. The worker checks a detached copy. The
preview binds the proposed bytes and destination to the current editor,
project, source inventory, generation and saved revision. Editing the draft
or closing the dialog discards its token. Apply rechecks the owner and
snapshot. An old token cannot accept a later preview.

The backend stages one local project on the destination filesystem and
reopens the checked scene before publishing it to a new folder. Regeneration
keeps the original and allocates a separate game ID for player saves. The
copy has a single history step for the layout and its authoring record in
`.blockloom/layout.json`. Undo retains immutable prefab files for redo.
The layout history step journals the previous documents under the local
editor data directory. Its durable revision marks completion. On opening
the project here after interruption, the editor checks every affected
file against the journal before restoring an incomplete step. A foreign
edit or a live owner blocks recovery. Normal undo history remains
session-local and ordinary saves retain their existing behavior.

See [Room layouts](../room-layouts.md) for scope and reproduction.

## Skill Lab

Tools > Skill Lab and the command palette open a native GPUI dialog for
the selected worker. The private backend channel takes a single-owner
snapshot and edits the NPC alone or with its two stations in one undo step.
Before application it checks
the complete snapshot, selection, revision and saved file digests. This
operation is not an agent or multiplayer command. A local receipt binds
the previous actors to the saved result for rollback across Studio restarts.

The Studio adapter in `blockloom-gpui/src/skill_lab/engine.rs` projects
selected stock scenes into disposable native Play tests. Both this adapter
and the separate workshop example use `blockloom-core/editor/skill.rs` for
finite choices, offline fitting and paired admission. The example owns its
parcel and switch content. Studio binds real station actors and compiles
a service effect and a test strand. For workers with existing code,
`engine/routines.rs` checks a closed set of literal message handlers and
start timers. It appends dispatch, receipt, cancellation and test strands
only to the selected worker. The player only runs ordinary blocks.
See [Skill Lab](../skill-lab.md) for scope and reproduction.

## Optical finishes

Material has a New finish page and one page per saved slot. Apply commits
the draft as a component edit. Material asset can copy just the finish list
from a saved surface, replacing the destination list while keeping its maps
and PBR controls. Use Game for a lit preview. Graph preview is unlit.
A CPU strip on each finish page samples the tint for a smooth plane at
a 30 degree view angle with the lamp moving horizontally. The slot
buttons read unique material names from bounded project glTF/GLB files.
Reimport rereads the linked material, retains local overrides and submits
one normal undoable component edit to the selected actor.

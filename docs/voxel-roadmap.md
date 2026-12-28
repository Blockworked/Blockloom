# VOXEL verification

Use the same signed world for edits, nearby physics, distant terrain, saves
and multiplayer. Keep test saves and the project library separate from the
creator's own files. Test the installed package and each shipping target
independently. A linked Rust test establishes only the behavior it runs.

## What to try

Start with [Signed dock](../plugins/voxel/samples/signed-dock/README.md).
Each row describes a separate check. Keep the same plugin package, player
and project settings when comparing a run with its control.

| Area | Exercise | Evidence |
| --- | --- | --- |
| Installed project | Open a sealed project, edit it and reopen the exported game | [Player identity](#installed-player), [reload](#restoring-a-moving-structure-and-an-active-spill) |
| Support | Cut near a walking player, then take away the floor | [Camera and capsule](#first-and-third-person-on-the-signed-dock), [Skyvault](#skyvault-floor) |
| Block definitions | Author a corner, turn a ramp and pick through the empty space | [Shape panel](#block-shapes-panel), [surface queries](#surface-queries), [mesh costs](#cubes-and-data-defined-mesh-cost) |
| Board game | Choose a priced route over a cubic world, cut a tile and replay | [Hex crossing](#hex-crossing) |
| Game rules | Spend a building material or mine a tagged pillar | [Two games](#two-games-with-project-rules), [edit checks](#transaction-checks) |
| Materials | Chip a repeating pattern, insert a part and back away | [Tiles and arrays](#tiled-textures-and-seeded-variation), [painted posts](#square-and-triangular-art) |
| Distance | Fly past the tree and gate, remove them, return and reopen | [Handoffs](#visible-handoffs-in-the-exported-dock), [ranges](#stream-ranges), [moving bodies](#moving-bodies-at-distance) |
| Authoring | Compare the generated gate with a rotated selection | [Graph stamps](#generated-and-hand-placed-gates), [GPUI](#capturing-and-placing-stamps-in-gpui) |
| Simulation | Cut a bridge, move a light and spill water across an unloaded boundary | [Navigation](#navigation-after-a-cut), [light](#relighting), [water](#water-at-a-missing-page) |
| Assemblies | Ride an editable deck, stall the motor and remove the obstruction | [Moving solids](#moving-custom-solids), [powered lift](#a-powered-lift-with-an-editable-deck) |
| Walking | Stop a sliding foot, remove the floor and change the pilot | [Two runners](#two-runners-and-four-sliders) |
| Multiplayer | Race two clients for one cell, replace the driver and restart | [LAN](#linux-export-and-rejoin), [dedicated server](#dedicated-linux-host) |

The installed runs below used Linux x64. Separate native player processes
on one machine test a loopback game. They do not measure packet loss or
travel time across a physical network.

## Ground snap

Run the focused controller checks from the workspace root.

```sh
cargo test --locked -p blockloom-core --lib -- physics::controller:: physics::motor::
cargo test --locked -p blockloom-runtime --lib -- controller_tests:: streaming_safety_tests:: deck_ride_tests::
```

On Linux at 60 Hz with a reach of 0.30 and no support, the original native
3D sweep moved down 0.30272502 units on the first tick. The corrected move
descends 0.002725 units under gravity, within 0.00001. The last move retains
the ordinary request and reports its resolved velocity. A lower step and a
30 degree slope both catch the capsule within 0.005 units of the target.
A 60 degree slope or unavailable supplemental sweep leaves it airborne.
The fixture starts grounded, so a successful descent produces no landing
event. The core fixture checks recovery, a wall hit, tilted up, invalid
normals and a consumed pending move.

These cases exercise fixed physics. Measure rendered eye movement separately
from the capsule and controller velocity.

### First and third person on the signed dock

The [support route](../plugins/voxel/samples/signed-dock/README.md#check-support-during-edits)
records capsule position, interpolated height, eye height, velocity and
cell revision separately. Linux GPUI and the exported player used
VOXEL `5802e75d7618` and player `ffbe554aebf6` (SHA-256 prefixes).
The four checks used both cameras and a fresh start for each run.

Nearby cuts during standing and walking kept every sample grounded.
Within each interval, capsule height varied by at most 0.00084 units.
Drawn height and eye height each varied by at most 0.00078. The wall
stopped the capsule near z = -4.42 and the ceiling limited the jump to
about y = 6.92. A single hole caught the rim at y = 5.794. Once X made
room for the capsule, losing the last support produced a first observed
drop of 0.002725 and a landing near y = 2.080, both from rest and at
5 units per second. The first airborne sample came three trace ticks
after the edit revision in all eight falls. Use the fixed tests below
to check the exact step of collider replacement.

The table gives p95 / p99 in milliseconds on a private 60 Hz Vulkan
display. Each entry is the median of three 6.25 second approaches
aligned to the first step. Each edited approach includes four standing
cuts, four undos and four walking cuts. The control keeps the movement
and key timing. This window ends before testing the falls.

| Mode | Frame, control | Frame, edits | Fixed, control | Fixed, edits |
| --- | ---: | ---: | ---: | ---: |
| First, Play | 17.60 / 18.32 | 18.00 / 21.05 | 1.05 / 1.40 | 1.27 / 1.70 |
| First, export | 19.15 / 26.29 | 18.78 / 26.14 | 1.26 / 2.59 | 1.01 / 1.41 |
| Third, Play | 17.74 / 18.53 | 17.99 / 20.81 | 1.20 / 1.60 | 1.04 / 1.37 |
| Third, export | 18.25 / 24.52 | 18.53 / 23.41 | 0.99 / 1.58 | 1.17 / 1.40 |

All 12 seam cuts in Play took over 20 ms. The mean for nearby terrain
work on those frames was 4.25 ms, including 0.36 ms inside the mesher.
Neither of the next two frames reached 20 ms in Play. The exported
game had more variable frame times even on the control.

#### Updating only the affected visibility tiles

Repeating all 24 runs with adapter `1d8307237586` and player
`3dee3e89f74e` kept the same radii and timing window. Each seam
cut refreshed two 16-cell visibility tiles. The other three cuts
refreshed one each. In Play the seam frames averaged 1.99 ms of
nearby work, including 0.49 ms for visibility and 0.37 ms for meshing.
Across all 72 edits and undos per target, frames over 20 ms dropped
from 19 to zero in Play and from 18 to six in the export.

| Mode | Frame, control | Frame, edits | Fixed, control | Fixed, edits |
| --- | ---: | ---: | ---: | ---: |
| First, Play | 17.82 / 21.34 | 17.79 / 18.88 | 1.27 / 2.10 | 1.11 / 1.65 |
| First, export | 18.45 / 23.83 | 18.70 / 22.61 | 1.07 / 1.34 | 1.06 / 1.33 |
| Third, Play | 18.05 / 19.45 | 17.90 / 18.66 | 1.36 / 1.92 | 1.15 / 1.58 |
| Third, export | 19.13 / 25.11 | 19.32 / 24.76 | 1.31 / 2.05 | 1.28 / 1.54 |

The export still has variable tails. Third person edit p99 rose from
23.41 to 24.76 ms while the control rose from 24.52 to 25.11 ms.
One first person Play run tapped jump too briefly to reach the ceiling
after the timed approach. The table includes that approach.
Four independent runs holding jump for 335 ms passed the complete
route in both cameras and players. All eight falls started with a
0.002725 drop and landed near y = 2.08.

### Skyvault floor

Two private copies of the same Skyvault scene compared the 675 terrain
edits with solid VOXEL collision against the project's 184 invisible
boxes with terrain collision disabled. GPUI and the Linux export used
adapter `03e6539e759f` and player `f4501be8b30e`. Each walked from
z = 80.5 through 64 to below 59, jumped in place, then walked back past
65. Every moving sample was grounded with zero vertical velocity.
Capsule height ranged from 11.9772 to 11.9950 on terrain and 12.0000
to 12.0139 on boxes. Each stationary jump passed y = 13. The original
project's eleven files matched their starting hashes.

## Streamed collision

```sh
cargo test --locked -p blockloom-voxel --lib -- coverage:: collision_safety_tests::
cargo test --locked -p blockloom-runtime --lib -- plugins::voxel_tests:: collider_receipts_require
```

The headless native dock spans x = -26 through 15. The player stands at
x = -0.5, so the swept capsule also needs the adjacent positive section.
Edits at -24, -7, 6 and 0 away from the feet cover another tile, the same
tile, the next section and its edge. Both standing and walking keep support.
The tests use the installed Rapier shape and a fixed-step readback. They
exercise a multi-material group, removal of its last solid, scene reset,
out-of-order replies and page eviction.

The walking comparison at 30, 60 and 120 Hz opens two holes on opposite
sides of the player, undoes both and reapplies both. Each step must keep
moving, stay grounded and remain within 0.002 of y = 1.98 and the matching
step on an untouched dock. The largest height differences from that control
were 0.00085, 0.00030 and 0.00077 respectively, rounded up.

A separate case removes the cell underfoot at 30, 60 and 120 Hz, starting
from the same supported pose. Both still and moving controllers lose support
on the first tick with confirmed removal. At 120 Hz the stationary request
is 0.00068125 units, below the default 0.001 minimum move. The motor keeps
its gravity velocity and descends the following tick. This test deliberately
isolates support loss from the height at which an earlier free fall settled.
In a separate 120 Hz drop from y = 3 the controller came to rest at y = 2.02581,
about 0.046 higher than the 60 Hz case.

## Protecting player data

```sh
BLOCKLOOM_REQUIRE_WASM=1 cargo test --locked -p blockloom-voxel --lib --test live_world --test voxel -- blockworld checkpoint persistent_ rejected_disk_save runtime_saves saved_edits
```

The disk-store test starts with a saved wood cell. It tries truncated
JSON, an unknown checkpoint version and an incompatible seed, once
at startup and once during play. After rejection the test edits the
live world, saves to a second slot and stops. The first slot must still
match its input bytes. The original compatible save must reopen.
Other cases check malformed records after a sentinel cell, the converted
world's preset, seed and extent, and the older nonpersistent edit list.

## Installed player

```sh
python3 scripts/test-package-release.py
cargo test --locked -p blockloom-app --lib -- project_runtime:: engine_kit:: runtime_builds::
```

To stage a local test player with the exact sealed adapter, point
`BLOCKLOOM_STOCK_TEST_DIR` at a fresh directory under an existing parent.
Run `cargo test --locked -p blockloom-app --lib stage_development_player_for_installed_smoke -- --ignored`.
The developer build runs Cargo. Put the matching editor, shell, runtime
and plugin worker in the generated `editor/` folder and use the generated
`adapter/` package. Run this copy in a clean profile with the checkout,
kit compiler and Rust tools unavailable. The release packager links the
player from its kit instead. Treat a catalog install, trust review, native
Play, standalone Build and other targets as separate checks.

## Data-defined solids

See [Signed dock](../plugins/voxel/samples/signed-dock/README.md) for
reproduction and the two authored models.

```sh
BLOCKLOOM_REQUIRE_WASM=1 cargo test --locked -p blockloom-voxel --test solid_models
cargo test --locked -p blockloom-voxel --lib -- solid:: ray:: shape:: registry:: grid:: mesher::
cargo test --locked -p blockloom-runtime --lib -- installed_solid_colliders
```

The native fixed test casts through the installed Rapier terrain at 30
and 60 Hz. Three downward casts hit the corner at heights 2, 1.25 and 2.
Two hit the wedge at 1.25 and 1.75 with the slope normal. Forcing a full
cube raises the center to 2. Clearing the override restores the recess.
The edited cell at y = 1 awaits a new collider. The same tile's unedited
floor at y = 0 still answers ready. The capsule remains grounded.

The converter test changes the first ID from 40 to 100 and reverses
the facing property. East and north retain their geometry. A removed
state, invalid overlap, changed revision, changed geometry or renumbering
of a checkpoint binding leaves the saved bytes intact. A second host
runs the actual wasm32 guest through asset load, edit and checkpoint
reload and compares responses and the stored JSON with native.

In a Linux development staging run, a sealed local path dependency and
an exact player ran from a private profile with no Rust tools on PATH.
GPUI Play displayed both shapes during a 2.96 unit walk. A fresh copy
used L to remove the upper left beacon. G created a 16-cell deck. M moved
and turned it, then returned it to (7, 1, 6). The Linux build packed the
three assets and copied the verified player unchanged. A separate launch
displayed the edited beacon and repeated M using the existing assembly.
The sorted grid JSON matched across both processes. This exercised a
local development package, without catalog installation, release signing
or a platform other than Linux. The portable guest test does not run
the browser renderer.

## Block shapes panel

```sh
cargo test --locked -p blockloom --bin blockloom -- plugins::solids::
cargo test --locked -p blockloom-app --lib -- a_stale_asset adapter_check::
```

In the isolated Linux 0.10.0 development package, a third-person Signed
dock copy used the Block shapes panel both docked and detached. Next state
showed the west-facing collision triangles. Pick distinguished the recess
from the outer walls. Increasing the third box's upper X bound to 3/8
changed only that bound and the model revision. Undo and Save recovered
the original bytes. Redo and Save restored revision 2. New block added a
west-facing box at material 48 without changing either file reference.

With the editor closed, the exported game drew the wider corner and wedge.
The sorted JSON of both the grid and the solid dictionary matched the
Play save after walking and closing the standalone window. On this private
Wayland display the standalone player logged an unsupported cursor warp.
The walk used keyboard input. Audio and pointer capture were not qualified.
Before the trial, changing a coordinate in box 3 to 0.333 prevented Play
and Build, named the box and suggested the 0.125 step. No output directory
was created and saved files compared equal. Restoring the file passed.

### Convex posts

The [post fixture](../plugins/voxel/samples/signed-dock/README.md#shape-a-post)
uses a six-sided outline in one cubic cell. A ray and a native capsule
sweep both missed the empty corner at the signed seam and hit the center.
The native and portable modules converted a project to `.blockworld`,
assembled the post with one 12-vertex dynamic hull, turned it, restored
it, docked it facing east and wrote identical checkpoints. A changed
height with the old revision failed on reload without rewriting the file.
The earlier Linux adapter `5a2eefe8e0ff` refused the new extrusion on export.

In GPUI the detached panel showed the center of mass in Collision and
the occupied faces in Pick. Beveling the first corner and lowering the
top by 1/8 changed only `basalt_post.blockdef`. One save advanced revision
1 to 2. The Linux export included the exact file and its fresh checkpoint
held seven corners, a top of 3584/4096 and revision 2. With the old save,
the player asked for matching definitions and preserved every byte on
exit. Undoing both changes and saving restored the original bytes. Play
resumed the cut wall. A new Hex post draft offered the free material 65
and turned west without changing the saved block set.

## Hex crossing

The [finite board](../plugins/voxel/samples/hex-crossing/README.md) uses
one bevelled model, a project script and the cubic world below the stones.
It tests whether a game needs new world coordinates just to route a piece
in six directions. The radius-four mask has 60 playable cells. The pure
rules tests check 4,575 projection cases over three transforms, all
start and goal pairs, blocked edges, a hole, revision changes and distinct
equal-cost paths.

In a 960 by 720 Linux build, dragging a selection changed the preview
from three points to one. Releasing above the rock, leaving the board or
closing help over a held pointer could not spend an old offer. In GPUI
Play at 656 by 583, the next preview went around a two-point tile. The
same save reopened at the flag in the standalone game. The five moves
cost 1, 3, 3, 2 and 1. A copy with the wrong board version and one with
a forged zero price both kept their original bytes after attempted edits.
The exported gamepad test compares the entire journal using alternating
7, 39, 18 and 25 ms input frames in a headless runtime. This is a local
game with one player and a fixed camera.

## Surface queries

```sh
cargo test --locked -p blockloom-voxel --lib -- ray:: pick::
BLOCKLOOM_REQUIRE_WASM=1 cargo test --locked -p blockloom-voxel --test solid_models --test voxel -- solid_world_matches_portable rays_measure a_scene_tool the_package_schema the_sealed_package
cargo test --locked -p blockloom-runtime --lib -- installed_solid_colliders
```

The same five native probes above compare the collision-qualified
`surface_pick` against the installed height and normal, including both
model overrides. Before writeback, the changed corner returns
`not_ready` while the wedge remains pickable. Other fixtures target six
outer faces, the empty half of a slab, a rotated assembly behind an
occluder, a lamp beside pocket water, flow and source levels, a missing
page and a missing upper fluid neighbor. At x = -16777216 and +16777216
an eighth-cell offset still chooses the expected surface. The native
and portable guests compare JSON through the module boundary. See
[Picking a VOXEL surface](voxel-picks.md) for the result fields.

### Two cuts from one aim

Use [Signed dock with `--display`](../plugins/voxel/samples/signed-dock/README.md#wait-for-a-published-surface).
In Linux x64 Play and an export, I reported `hit`. K issued two cuts
against the saved aim. The next tick showed `accepted / not_ready`.
Only the orange corner disappeared. I then found the teal wedge.
Testing a single request after a long pause also confirmed the need
to keep aiming while the renderer obtains its upload receipt.

An immediate read after each command originally showed the previous
status twice. The script now yields and reads attempts 1 and 0. A
separate regression interleaves another actor's undo and checks that
the older receipts expire after 32 further attempts.

The installed development package included surface rules. VOXEL
hashed to `5802e75d7618` and the player to `ffbe554aebf6` (SHA-256
prefixes). The shell had no compiler and reused the installed runtime.
The export reopened the edited world with only the wedge. A separate
empty profile reproduced the complete Play saves for the cut, undo
and redo (`b6e1c9cad9b28a29`, `64627fca8d50a8a2`, `b6e1c9cad9b28a29`).

## Transaction checks

```sh
cargo test --locked -p blockloom-voxel --lib -- edit:: coverage:: pick::
BLOCKLOOM_REQUIRE_WASM=1 cargo test --locked -p blockloom-voxel --test solid_models
cargo test --locked -p blockloom-voxel --test voxel -- a_surface_reporter
```

Use [edit receipts](voxel-edits.md) with the Signed dock project. The
streamed test reduces 31 final cell changes across x = 0 to two queued
tile updates and one edit event. Eviction blocks undo until the missing
page is back. Further checks cover a full queue, a forged subcell, an
inventory and a cell overwritten twice outside the history.

On Linux, a sealed 0.10.0 development package with hash prefix
`c4f9a6a05887` used installed player `b690bd3eba33` for GPUI and export.
In first person at far radius 6, K opened two holes. J installed a lamp
and 96 wet subcells. U then Y reproduced the checkpoint byte for byte.
A ray placed and drained source 1. Interact placed the east corner, C
reduced its 296 occupied subcells to 295, and U recovered material 43
without a carving. Reopening Play, breaking that corner and undoing
restored the chipped checkpoint exactly. L removed one light. A second
source received ID 2. The standalone game resumed that save on the
same profile. Its grid matched after moving the deck.

One 26 second windowed export capture at 960 by 720, Vulkan, RTX 5080
Laptop GPU, VSync on, recorded 18.21 ms p95 and 19.10 ms p99 wall time.
Fixed steps measured 1.23 ms p95 and 1.74 ms p99. This was a smoke test
with an idle interval, camera movement and a jump. Use matched routes
and a control before changing any distance defaults.

### Two games with project rules

Run the [builder and quarry](../plugins/voxel/samples/shape-games)
with the same VOXEL package. The rule tests in `edit::tests::rules`
check rejection, costs, output slots and history. The `games` cases
of `solid_models` exercise the actual sample data in native and Wasmi
modules. A package missing the new reporters or tool command fails
sample setup before creating the project.

On Linux x64 the installed shell had neither Cargo nor an engine
checkout available. Both builds reused adapter `70bfc93b7e74` and
player `8148e7fb894a`. GPUI Play and independent fresh exports agreed
byte for byte at all eleven checkpoints. The table shows SHA-256
prefixes. Each export also opened its GPUI save on the original test
profile, showed the final edit and closed without changing the file.

| Game | Result | Saved cells | Checkpoint |
| --- | --- | ---: | --- |
| Builder | Fit the board, then refuse a second use of the supply | 955 | `2e50c912712b` |
| Builder | Fit the pitched roof or undo the notch | 956 | `2afa65f6ad93` |
| Builder | Cut the board to 127 subcells or redo the cut | 956 | `25bc1b445801` |
| Quarry | Clear the tray or undo the whole harvest | 4 | `dcc29637e105` |
| Quarry | Trade the bit and ore for two bars, try again or redo | 6 | `70f35df65191` |

Neither the wrong grade nor a blocked second output created a quarry
save. The player saw the refusal, then the reason on pressing I.
The tests used fixed rays. Aiming through the camera is a separate
input check.

### Reload after a stroke and during a spill

```sh
cargo test --locked -p blockloom-voxel --test live_world -- session::
```

The native plugin test uses a fresh disk store, two signed pages and
two scheduled cells per tick. A brush builds a shelf and a channel.
A carved socket holds a lamp and 96 wet subcells. Across x = 0 the
lamp brightens the same 51 square units of exposed floor. A second
stroke cuts the bridge and adds a source. It produces one region
change. A drain using the wrong source ID leaves the bridge broken.

Fresh modules rebuild from disk before the first water tick, during
flow and after the drain and repair. Each checkpoint, mesh buffer,
part and pocket matches the incremental world, as does the walking
route. Only the run-local mesh and contents revision counters are
excluded. The first 24 simulation checkpoints match tick by tick.
At tick 60 the channel is dry and the separate pocket still holds
96 wet subcells. This exercises native module storage and mesh
publication. Physics installation and render uploads have separate
checks.

## Saving a deck in motion

The Signed dock M block uses a four-second kinematic round trip. A script
that sets a velocity and later clears it with a Wait loses its stop command
when the player exits. The trip command saves the origin, rotation, offset,
turn, duration and elapsed simulation time together with the body.

```sh
cargo test --locked -p blockloom-voxel --test assemblies -- bounded_trip
```

At 30, 60 and 120 Hz the native tests restore both legs in fresh modules,
check the pose each second and compare the final checkpoint to the start.
They also reject inconsistent clocks, a second trip and docking in motion.
A direct velocity or placement command can override a trip.

On Linux the local package `c61cf6fe795d` and exported player
`40bd9e9ea019` shared one private save profile. After L, J and G, the
deck started at (7, 1, 6). GPUI Stop saved M at 1.05 seconds in v7.
The exported game resumed, returned and reached a periodic save. All
20,717 bytes matched the parked v5 save, including the lamp, 96 wet
subcells and edited beacon. This check exercises a periodic save.

## Water at a missing page

```sh
cargo test --locked -p blockloom-voxel --lib -- ticks:: source_edit_undo_reload
cargo test --locked -p blockloom-voxel --test assemblies -- split_carries_rich_payload
```

The seam fixture keeps the page at x = -1 and evicts its neighbor at x = 0.
At one scheduled update per step, a different column of sand can fall
while a source waits. Reload the deadline, return the page and compare
the whole channel to a fully loaded control. Separate tests cover a drop
visible only through the missing page, a vertical fall through y = 0,
a drained source and 100 wet subcells in two joined pockets.

The transaction test places a source beside that seam, undoes both pending
updates, redoes the edit and reloads with the neighbor missing. The first
flow into x = 0 has level 1. Draining the original ID works once, and every
cell in the 64 by 16 floor is dry within 256 single-update steps. A split
test rejects two saved deadlines for the same pocket, then checks both
halves of a valid deck keep the deadlines assigned to their own cells.

## Closing the standalone window

The native runtime test in `plugins/voxel_tests.rs` closes a paused
game before the first periodic save. It checks storage from the same
frame, including the moving assembly. It exercises the real VOXEL hook.

In a fresh signed dock on Linux x64, GPUI Stop saved a trip 1.1 seconds
out at z = 7.1. The export used the same prelinked player (SHA-256 prefix
`e42aa10ed263`, adapter `7417ed6ac1d9`). A short profile exit saved the
return leg at z = 7.2, velocity -1. After reopening and closing the
window at home, the parked checkpoint again matched all 20,717 bytes.
Starting a new trip and closing the window during the return leg saved
z = 6.68333 and velocity -1 before the first 300-step autosave.
This covers normal exits. A crash can still lose unsaved steps.

## Restoring a moving structure and an active spill

Run the `malformed_inventory_and_member_payloads` test in `assemblies`,
`a_streamed_checkpoint_binds` in `live_world` and `water_flows_between`
in `subvoxels`. The first test tries 22 bad restores with different
cargo ashore to catch a partial write. A color-only change still loads.
The second starts with an empty preset, regenerates flat land with
seed 17, rejects a mismatched seed and checks the new host identity.
The third compares a second native module with the uninterrupted
spill after each of 40 fixed steps and after another 600. It also checks
that invalid outlets or a pool using stone for its water leave both
channels intact. The fully drained fixture saves as version 3 again.

## Moving custom solids

`assembly::transfer_tests` moves a corner, a wedge, a forced cube and
paint through a shifted grid with negative addresses. The five-cell
structure grows at the low end, rotates, reloads, splits, docks and lifts
again. Separate cases check missing pages, invalid mesh data, a full
transfer budget, fluid at the destination, a missing facing, a distant
anchor and an old undo stamp. A 41 by 41 footprint with 16 occupied cells
adds exactly 16 journal entries per transfer. A suspended 97-step deadline
resumes at step 107 after ten steps aboard.

Run `guarded_dock` in the assemblies integration tests for stale poses,
revisions and generations. The runtime test `moving_solid_picks_require`
checks actual Rapier ray heights and the collision-qualified pick at
30 Hz on finite terrain and 60 Hz on streamed terrain. It expects
`not_ready` just after lifting, turning, growth and docking, then checks
the installed pose, material owner and heights within 0.0001 m.

## Editing the moving deck

The two `member_` cases in `edit/tests.rs` cover a stale pick after 1 mm
of travel, a chip on an authored corner, low-side growth and history
mixed with terrain edits. Undo while moving restores the original pivot,
seven pears and delays of 20 and 31. A socket added later protects its
cell. Splitting invalidates the older stroke. The package integration
case `assembly_reporter_and_local_stroke` checks label lookup and the
surface-bound stroke through a native module.

In a fresh Signed dock copy on isolated Linux, the sealed adapter
`57531c2b89e3` selected player `b382e8802966` in GPUI Play and export.
Run L, G, T, U, Y at home. T changed the deck from 4 by 1 by 4 to
4 by 2 by 4. Undo and redo restored the two grids. Only the member
revision differed after replay. Stop Play during M. At z = 7.06667,
the parked grid was still aboard, with a lamp, 96 units of water and
states 40 and 47. The standalone resumed and parked with all 20,795
bytes identical to the pre-trip save. R then O put the lamp at
(6, 2, 6) and states 43 and 46 at (6, 2, 5) and (7, 2, 5). G then M
moved deck 2. Fire on the moving member removed a deck cell, U restored
it and normal window close preserved the grid. The single-draw deck
showed a whole-body gold tint with the lamp aboard.

## Reopening after docking

Run the `retired_deck_identity`, `a_powered_hinge` and `broken_fragments`
cases in the assemblies integration suite. They remove the highest ID
and reload before creating the next object. A stale dock and a stale
joint removal must leave their successors alone. The deck case checks
startup, explicit slot load and state restore. Invalid counters and
exhausted fragment IDs must leave the checkpoint unchanged.

## Dynamic ramps and open pockets

Run `rigid::` in the VOXEL library, `compound_hulls` in the plugin API
and runtime, and `dynamic_deck_keeps` in the runtime. The mask test
reconstructs 258 patterns and checks every occupied eighth appears once.
A 16-cube-wide solid merges to one box. The same volume filled with corner
blocks exceeds the budget and leaves the save untouched. The transfer
test reads the packed hull back as the host does, lifts and docks, then
fractures and reloads a painted block beside the corner and east slope.
A separate signed case covers wet cells, open water and inventory.

The linked native 60 Hz fixture keeps gravity off while measuring a free
dynamic body through the Rapier query pipeline. Before the packed writer
included hulls, the pick hit the ramp at 2.75 m while physics hit the deck
at 2 m. Both now hit at 2.75 m. A local stroke adds an embedded lamp,
96 units of water and a passable cell. Physics sees the cut floor at
2.25 m, lamp and rim at 3 m, and wood below the passable block at 2 m.
The water-enabled pick reports fluid. Undo restores the 2 m deck. The
Bevy entity and Rapier body handle stay the same throughout.

## Moving materials

Run the VOXEL `rigid::surface` tests, the plugin API `material_ranges`
test and the native `mixed_body_draws` test. The signed dock's T stroke
previously turned the whole deck gold. Two carved lamps at x = 31 and 32
now share one emissive group. Stone, boards and water each have a separate
group. Both texture paths produce identical positions, UVs, indices and
collider boxes, including after a checkpoint round trip. A model can put
atlas triangles over a cube using the same PNG as the repeating faces.
The model uses its own sampler and the body keeps one box.

The portable comparison makes the two roof states emissive. The packed
moving mesh carries all three material groups, ten boxes and a slope hull.

## Replicated sections

Run the VOXEL `sync` and `edit_terrain` integration tests. The corrupt
second section originally left stone at (-1, 2, 3) after rejection.
The test now checks an unchanged guest checkpoint, then retries the
valid update. Other cases check a bad generation, duplicate IDs,
missing pages, paint versions, expired revisions and a restored
stream with two remote edits. The empty cell in the island remains
empty without loading the remote page. These are local plugin checks.

Run the native `lan::native::regions` cases for multi-frame staging.
The test sends over a MiB of data, replaces it with one short record
and tests every partial set. A mixed-plugin case checks that the guest
receives the original section revision through the transport.
The network library tests change the first region on every frame of a
four-frame join, interrupt the next transfer on a new scene and remove
5,000 long keys in one update.

The native headless loopback case `lan_guests_get_the_hosts_voxel_edits`
checks a carved island on join, an edit after admission, drawn glowing
faces and material agreement on a three-cell grid over all 24 heights.
Both host actions run through the effect path and fail on a rejected edit.

## Moving guests

Run the `motion` cases of the VOXEL sync suite. The host lifts a wet lamp
and a turned corner across the x = 0 seam, travels for 60 fixed ticks
and docks. One guest joins during travel. The ten updates each contain
one pose record and yield one pose effect without resending the grid.
The tests compare visible payloads, reserve retired IDs and check
both halves of a split. A chest aboard the bar holds seven pears only
on the host. Corrupt pose, clock, shape or terrain data leaves both
grids unchanged. These cases use linked modules in one process.

## Playable LAN clients

Run the native client fixtures on loopback.

```sh
cargo test --locked -p blockloom-runtime --lib -- plugins::voxel_tests::lan:: --test-threads 1
```

Two guest seats send Interact to the host's block scripts. Both ask for
(0, 1, 1) and a different light beside it. The result at x = -1 through
1 is either [7, 41, 0] or [0, 47, 7]. The host sees one undo entry and
an occupied slot on the losing attempt. Both clients see the same three
cells and return to all air after undo.

The streamed case checks a second guest joining a turning deck in flight,
a stable body through pose changes, rejected guest writes, an edit ashore,
docking, removal and rejoin. The guest grid and assembly records then
match the host checkpoint. After a disconnect the guest's own plugin
world starts with the original corner and no light over the dock.
These are headless games with separate worlds and a native LAN connection.

### Linux export and rejoin

On Linux x86-64, GPUI hosted a fresh `--lan --far 6` signed dock on
loopback. Two separate exported games used private profiles and the
same local development package. The VOXEL hash starts with
`f2bf97696c82` and the prelinked and exported players both hash to
`69022df59e31` (SHA-256 prefixes). The editor profile had no compiler.

Both Interact orders produced the expected shape and light after a
host undo between trials. Each camera followed its own player. The
second guest jumped onto the deck and rode it past the first guest.
Across 28 host status samples over 11.68 seconds the rider stayed at
y = 3.11236 to five decimal places. Its z went from 4.376 to 7.145
and back to 4.373. This sampled the host's capsule. It does not
measure frame-by-frame camera jitter on either guest.

The first guest left and a fresh process took its seat after docking.
The new view showed the winning west corner and left light, the deck
and the other two players. The host checkpoint had part 1 and 96 wet
subcells at (6, 2, 5). Neither guest had a local save during the session.
After the host closed LAN, both players returned to the unedited world
and wrote identical 19,897-byte checkpoints. In a separate run, stopping
GPUI during the turn and starting the export on the same profile
restored the parked 20,795-byte checkpoint byte for byte.

These checks used one machine and a staged development package. Test
latency on a real network and distribution separately.

### Dedicated Linux host

Use [the guest lift controls](../plugins/voxel/samples/signed-dock/README.md#give-guests-the-lift-controls)
and the [server commands](multiplayer-lan.md#host-an-exported-game-without-a-window).
The first Linux export exposed an engine link missing from windowless
startup. The staged player `bf5df61d32df` linked VOXEL `fa788f0ca76e`
without building a view. The export used the installed runtime with no
compiler. The server had no display or desktop session. A missing pack,
an absent data directory, a second writer, conflicting launch modes and
a wildcard bind each failed before issuing an invite.

Two graphical players joined the loopback host. Player 2 won the shared
placement with [7, 41, 0] at x = -1 through 1. Player 3's attempt kept
those cells. The first driver edited a board, removed the stop and reached
45° on the lift. Kicking that driver while holding power returned the
deck to level. Player 3 mounted and drove it. A third process reclaimed
Player 2, saw the driver and the winning placement and could neither
rebuild the machine nor take over its occupied seat.

The driver reversed and dismounted before `stop`. A fresh host loaded
the same profile with `--game game`, served two new clients and shut down
on Ctrl+C. `check_lift.py --resume-from` matched every field except three
components of the dynamic deck's rotation after the solver resumed. The
quaternion distance was 4.66 × 10⁻¹⁰. SHA-256 prefixes were `e1f84633ce48`
and `1b5fb107a994` for the whole saves and `a40cef69f190` for the shared
payload excluding that quaternion. Both checkpoints had one unpowered
hinge, two retired leases, the edited corner, no stop and a socket gap
under 0.0001 m.

The repeat used player `61cfc17e930a`, VOXEL `5a2eefe8e0ff` and game
`1cb8059205f1`. Player 3 won the other placement with [0, 47, 7].
Player 2 drove into the stop at 14.72°, edited the deck and cleared
the stop while driving. The deck reached 45°. Removing that guest cut
power and the solver returned to 0°. Player 3 took the seat, kept it
when a replacement guest joined, reached 45° and reversed to level.
The two leases stayed retired across restart. The host's parked saves
were `a55ffbeb568e` and `515aec22eea0`, with the same `9847efedfc71`
payload and a quaternion distance of 1.32 × 10⁻⁸.

Both clients stayed connected while the deck settled. The earlier
server sent a new pose revision on every 10 Hz publication even at rest.
Here the host held revision 130 from tick 6,432 through 7,038 and
revision 7 of the next generation from tick 856 through 1,101.
Only the solver clock is ignored. A change of 0.000001 m or a change
in velocity still publishes a pose.

The exported controller fixture passed with two Bevy gamepads in
separate guest worlds. It checked the right shoulder binding, competing
seat requests, blocked travel, deck edit, stop removal, reversal, exit,
a new driver and power loss after releasing the trigger. It reuses the
pack's bindings and scripts with a native test build. Physical controllers
and their drivers were outside that test.

## Tiled textures and seeded variation

Use the signed dock [wall instructions](../plugins/voxel/samples/signed-dock/README.md#compare-texture-sampling).
The Linux x64 development export with VOXEL `851659a7a3f2` used player
`bfdc95bbd10d` for all four runs. Captures were at 960 by 720 under
Vulkan with the same first-person camera, lighting and display settings.
For the control, the same artwork ran in the earlier `69022df59e31`
player without mipmaps. The view crosses x = 0.

Mean absolute RGB change per consecutive frame on the 64 by 64 checker
is in 8-bit channel values. The face-on window covered pixels [408,552)
by [294,306) at 2.10 to 2.95 seconds into the retreat. The oblique
window covered [512,569) by [281,298) at 0.12 to 1.22 seconds. Each
window stayed within the gray art. Capture intervals averaged 16.7 to
21.7 ms, so use these as motion checks, not a frame time benchmark.

| Material | Face-on control | Face-on filtered | Oblique control | Oblique filtered |
| --- | ---: | ---: | ---: | ---: |
| Tile | 17.92 | 3.58 | 8.81 | 0.24 |
| Array | 18.99 | 3.19 | 8.55 | 0.26 |

The close fine-checker contrast stayed at 73.33 levels of standard
deviation on both paths. H changed the empty recess by 103.5 levels
and left the matching insert pixel-identical. On the seeded walls U
and Y each reproduced the entire original or cut frame byte for byte.
The CPU checks cover all 16 choices, every face, a slope, a cut and a
part. The Vulkan readback tests reload a same-size green texture as a
checker in layer one beside a green guard layer. This caught the
level-zero-only refresh that striped the array and left stale mips.
The stock sampler keeps nearest magnification. The pinned wgpu requires
linear magnification for hardware anisotropy.

### Square and triangular art

Follow [the inlay comparison](../plugins/voxel/samples/signed-dock/README.md#compare-square-and-triangular-art).
On Linux x64, five fresh exports used adapter `3d7ef3ae71ae` and player
`59eac0f2f16c` outside a checkout without Cargo on the path. Each kept
all four PNGs and three block files byte for byte. Lighting, camera,
geometry and collision were unchanged. The tests of face lengths cover
all turns of the slope and prism at 0.75, 1 and 2 metres per cell.

Each cap uses 216 painted areas and each rectangular band 576. The source
test compares colors at subpixel probes with the nearest PNG texel. Of
eight widths, 144 and 288 were the first square and triangular bakes to
stay below 2% on both faces. The sizes below count one texture, excluding
allocator padding and any stack layers. The two PNG counts are cap and wall.

| Art | Width | Cap mismatch | Wall mismatch | PNG bytes | RGBA8 bytes | With mips |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| Square | 144 | 0.00% | 1.07% | 537, 457 | 82,944 | 110,568 |
| Square | 288 | 0.00% | 0.80% | 1,428, 1,194 | 331,776 | 442,344 |
| Triangle | 144 | 2.52% | 2.16% | 1,043, 771 | 82,944 | 110,568 |
| Triangle | 288 | 1.36% | 1.37% | 2,358, 2,042 | 331,776 | 442,344 |

The independent camera projection checked 174,192 interior pixels per
Z capture at 960 by 720 on Vulkan, RTX 5080 Laptop. It tests gold against
stone after shading. Within 0.025 cell of the shared edge, all 1,847
samples matched the baked colors in each export. Labeling the triangle
view as square gave 140 edge errors. At 288 pixels, switching between
arrays and tiles changed at most three screen pixels by one channel level
in the fixed views. Undo, redo and the reopened triangle array game each
restored the matching RGB frame exactly.

| Art | Width | Path | Z mismatch to paint | Captures during F | Mean change | p95 |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| Triangle | 288 | Array | 0.94% | 919 | 2.29 | 4.15 |
| Triangle | 288 | Tile | 0.94% | 911 | 2.26 | 3.83 |
| Square | 288 | Array | 0.67% | 909 | 2.73 | 6.20 |
| Square | 288 | Tile | 0.67% | 934 | 2.74 | 4.60 |
| Square | 144 | Array | 0.61% | 906 | 2.69 | 5.80 |

Mean and p95 are changes in 8-bit RGB levels in the patch [474,492)
by [354,360) over the two touching caps. Sample at 30 Hz for 2.5 seconds
starting 2.55 and 7.35 seconds after F. This includes intended motion.
The nearest desktop capture was up to 40 ms from its target. These
numbers cannot isolate shimmer or measure GPU time.

GPUI Play and the exported array game had the same full checkpoint
after the edit (`5dcbb0298c6a`). Only `settings.texture_arrays` differed
in the tile save. Across all five games the grid and solid recipes
matched before and after undo (`49297acda123`) and after the cut and
redo (`6778550e007c`). Use ordinary opaque art for these patterns.
There is no triangle-specific renderer or change to cell addressing.

## Visible handoffs in the exported dock

Use the [signed dock survey](../plugins/voxel/samples/signed-dock/README.md#check-the-distant-view)
with a first-person camera and six distant sections. The fixed and visual
clocks, visible draws and render-only copies come from the mesh trace.
The separate screen recorder observed the 960 by 720 game area on a
private Linux Wayland display. The test counted beacon pixels in the
top 350 rows with red above 199, green 152 to 181 and blue 82 to 115.
The lower orange corner stays outside this region.

In the earlier `bfdc95bbd10d` export the beacon disappeared in one of
1,123 samples. The three successive counts were 486, zero and 460.
The images show that the arch and its ground vanished while the tree
and cave remained. With the sealed development VOXEL `e52530672be3`
and matching `1e8982874d6c` export all 1,357 samples contained at
least 49 beacon pixels. Sampling intervals reached 32.71 ms, so these
are observations of the display, not an exhaustive readback.

In the 1,661-frame trace the first update had no visible terrain.
The next 366 showed the near arch, three its temporary copy, 888 the
far arch, two its temporary copy and 401 the near arch. The camera
passed z = 32 in each direction. All 20 groups completed within four
updates with no bypasses, cancellations or timeouts. The peak held
geometry was 29,416 bytes. The distant queue peaked at 13 and ended
empty. At most nine simulation pages were resident. The motor landed
at y = 2.08010 with 20 installed colliders and none pending.

The scripted flight temporarily disables ground movement. It checks
visual coverage and landing. The separate controller fixtures exercise
unsupported motion during streaming.

The untraced runs used the same 960 by 720 dock, Vulkan, 4x MSAA,
VSync and an RTX 5080 Laptop GPU. After three seconds of warmup,
press F one second into a 24-second profile. Each build rendered
4,320 measured frames over three runs, in old/new, new/old, old/new
order. These are medians of the individual run percentiles in ms.

| Measurement | Earlier p95 | Handoff p95 | Earlier p99 | Handoff p99 |
| --- | ---: | ---: | ---: | ---: |
| Frame | 18.23 | 18.18 | 24.48 | 19.76 |
| Main thread | 3.09 | 2.95 | 7.28 | 4.50 |
| Fixed step | 1.11 | 1.13 | 1.63 | 1.48 |
| GPU | 0.36 | 0.35 | 0.39 | 0.38 |

Frame p99 ranged from 19.68 to 25.61 before and 19.05 to 24.71 after.
Other builds were running on this machine. The ranges overlap. Keep
the existing distance presets.

P removed the tree and opened a five by five hole. V reached camera
y = 121.70 and showed the hole between the cave and the path. Nine
groups switched within six updates. A fresh process repeated F with
the tree still absent at both distances. All 20 handoffs completed.
The 19,959-byte checkpoint after each flight had the same SHA-256
prefix, `21a8b0bb6b7c`.

## Stream ranges

The `full_detail_scales` fixture keeps one loaded simulation page at
voxel size 0.5 with a negative world origin. Under a stationary camera,
three full and three reduced sections change to one full and five
reduced. With distant reach off, two requested detail sections stay.
Automatic detail at reach 256 draws all seven other sections at reduced
resolution. None add a collider. A sweep still waits for its own page.

The `extra_sweep_pages` regression checks both sides of a seam, then
moves back inside the original section. With the old selection cache a
second page remained loaded. The new selector releases it even with the
viewer still in the original section. `an_impossible_sweep` checks the
one-page limit, the reason for refusal and the original ready floor.

## Moving bodies at distance

The earlier Linux signed dock export showed the deck without its
floor for 613 frames on F and 433 on V at near-only range. The first
visibility change brought it back one frame early on descent. At that
point three of the nine sections had published meshes and the deck's
own section was still queued. A hidden member now waits for that section
when returning through the simulation boundary.

The two new 960 by 720 exports use the same local development package
`e4d2a2c270eb` and Linux player `209385677322`. Run the sample's
`check_survey.py --deck` with G, T, F and V as described in the
[signed dock guide](../plugins/voxel/samples/signed-dock/README.md).
The check includes temporary handoff covers in the camera's draw list.
The private display also showed an empty sky looking down at near-only
range and a dock without a floating deck at maximum range.

Each trace recorded 2,943 frames with at most nine resident pages.
No frame in either flight showed a deck without its dock. Beyond z = 100
the deck stayed hidden for 243 frames at near-only range and 244 at
maximum range. Above y = 100 both recorded 151 hidden frames. All saved
fields except the distance settings matched the earlier player's result,
including the parked assembly, part 1 and its 96 wet subcells.

The linked native fixture turns and moves the hidden deck to y = 110,
then x = 110, then back. All four downward rays hit the same entity,
member, Rapier body and collider. The separate plugin test checks cargo
and motion across 30 hidden ticks.

## Navigation after a cut

The original `navigate to` fallback advanced from x = -0.5 to 1.5 in
one call over a removed cell at x = 0. The fixed-step native bridge
fixture now issues that command at 60 Hz on a one-cell-wide path in
both finite and streamed worlds. Six steps wait at the lip. Undo
restores the cell, the next step waits for collision and the walker
then reaches 5.5. This checks an actor driven by navigation. The separate
controller tests cover falls and swept support.

The planner also checks a sideways displacement beside a blocked
corner, two page unload and reload cycles and a half-scale shifted
route over a slab, slope and carved hole. Clearance and steps still
use cells. The ground height samples the centre of a standing cell.

### The lower bank and the change event

Use the [signed dock](../plugins/voxel/samples/signed-dock/README.md)
with `--bridge --camera first --far 6`. The first staged player found
a partial path down the bank after K. A plain actor steers in the
horizontal plane, so the courier floated off the bridge as far as
z = -2.5. The isolated test reproduced a step with `reached: false`.
The walk service now waits for a complete route. The lower-level search
still exposes partial routes.

With local Linux package `dbd4e148efa1`, H then K in GPUI Play held
the courier at (-2.56667, 3.5, -4.5) through 11 samples over 3.57 s.
After U it reached (5.5, 3.5, -4.5). Another cut persisted into the
standalone player `f740cf94c423`. H there left it at the start. The
20,249-byte checkpoint matched before and after standalone exit.
A fresh standalone run produced the same cut, flashed teal on both
removal and restoration, crossed after U and wrote the original
20,243-byte intact checkpoint.

The native test also cuts both sides of a tile boundary, undoes and
redoes before the next fixed step. The two reported bounds carry the
final revision and installed collider ticks. The level navigation mesh
keeps its original change tick. A separate native and portable plugin
test checks the same walk, cut and undo responses without fixed readback.

## Skylight

The paired release test runs the original all-direct queue and the
column boundary queue in alternating order. Each pair must return
identical effects in order, including mesh bytes. The field tests
cover 4,096 small worlds, a signed checkerboard of shadows from above
the field, glass, a lamp in a carved wall and edits high over a graph.
The delayed redraw tests also compare the final scene with a fresh mesh.

```sh
cargo test --locked -p blockloom-voxel --lib -- light:: lighting_tests::
cargo test --locked -p blockloom-voxel --release --lib -- light::trials:: --include-ignored --test-threads 1 --nocapture
cargo test --locked -p blockloom-voxel --release --test lighting_cost -- --ignored --nocapture
```

Linux, Core Ultra 9 275HX, median of three runs. Times are milliseconds
for calls that computed light. Field includes setup, gather, initialization,
queue construction and propagation. Flush also includes meshing and effect
production. Each pair of numbers gives the old and new queues in that order.

| Work per run | Median sky seeds | Field p95 | Flush p95 | Flush p99 |
| --- | ---: | ---: | ---: | ---: |
| 96 seam edits | 157824 / 8830 | 2.482 / 1.559 | 3.284 / 2.378 | 3.392 / 2.444 |
| 385 calls at height 416 | 158966 / 988 | 5.503 / 3.763 | 6.849 / 5.126 | 8.673 / 6.960 |
| 385 calls at height 768 | 158966 / 988 | 5.363 / 3.846 | 6.734 / 5.292 | 8.802 / 7.058 |

The separate native boundary test recorded loading p95 of 10.27 / 7.27
and 10.22 / 7.14 ms for the two heights. For the portable comparison set
`VOXEL_REFERENCE_WASM` and `VOXEL_CANDIDATE_WASM` to the two release
module files. In the local wasmi host 64 roof edits matched exactly,
with p95 of 66.42 / 44.73 ms. These measurements cover plugin calls.
Use a player trace to measure rendered frames.

## Relighting

Run `cargo test --locked -p blockloom-voxel --lib -- relight::`.
One block at (-2, 32776, 8) in a 65,536-cell-tall world queued
49,296 tiles with the section queue. Two tiles have faces below it.
Both now redraw in two updates with three pages still resident. Their
collider revisions and readiness stay fixed. Other tests cover a
full page budget, repeated source changes, eviction, signed extremes,
paint with GPU quads, and the patch cast by a falling glass filter.

Use [the signed dock](../plugins/voxel/samples/signed-dock/README.md#light-the-seam)
with `--lighting --bridge --camera first --far 6`. Linux development
packages `dbd4e148efa1` and `2d30d32d2a8f` used exported players
`f740cf94c423` and `b81d28184542`. Both used the same skylight
calculation. The second used the tile queue. GPUI Play saved the lamp
at (-1, 1, 2) with part 1 and 96 wet subcells. Undo removed it. Each
export ran two cycles of placement, undo, redo and undo at each site.

| Placement | Queue | Samples with split lighting | Fields | Total near work | Peak near work |
| --- | --- | ---: | ---: | ---: | ---: |
| I, x = -1 | Section | 0 / 1252 | 176 | 1186 ms | 8.01 ms |
| I, x = -1 | Tile | 0 / 1366 | 48 | 106 ms | 8.94 ms |
| J, x = -2 | Section | 784 / 1330 | 168 | 1153 ms | 4.27 ms |
| J, x = -2 | Tile | 0 / 1373 | 48 | 87 ms | 4.87 ms |

Near work sums `near_ms` over 880 updates starting at the first
edit. The tile queue did more work in the busiest update. Its
largest deferred count was four. The old J run left one patch dark
or bright for 0.927 to 0.955 seconds on each toggle. The longest
interval between captures with the new queue was 13.69 ms. These
are sampled display checks at 960 by 720 on the RTX 5080 Laptop
GPU, with nine resident pages. The camera height varied by less
than 0.00011 units. After undo the grid contents matched. The next
part ID advanced to keep retired IDs unavailable.

## Colored sunlight through glass

Run the two halves of study 335 with release builds. The unit trial
compares traversal with an independent ray from each cell. For the
second test, build the plugin library at `5a8a7769` and again with path
reuse. Set `VOXEL_REFERENCE_LIB` and `VOXEL_CANDIDATE_LIB` to those local
libraries. The test loads both in process and checks every returned byte.

```sh
cargo test --locked -p blockloom-voxel --release --lib -- light::sun:: --include-ignored --test-threads 1 --nocapture
cargo build --locked -p blockloom-voxel --release --lib
cargo test --locked -p blockloom-voxel --release --test lighting_cost -- native_glass_gallery --ignored --nocapture
```

Linux, Core Ultra 9 275HX, median of three runs of 60 alternating pairs
after warmup. Times in ms show original / reused path. The instrumented
trial sweeps five directions over two signed sections, then toggles one
stone. The native libraries use a striped glass gallery and include
plugin dispatch and mesh serialization without ray counters.

| Work | Tint p50 | Total p50 | Total p95 |
| --- | ---: | ---: | ---: |
| Open floor | 5.33 / 3.76 | 8.86 / 7.26 | 9.46 / 7.37 |
| Low ceiling | 5.45 / 3.75 | 9.12 / 7.39 | 9.72 / 7.51 |
| Five glass layers | 15.19 / 8.02 | 26.58 / 19.37 | 27.79 / 20.64 |
| Open floor edit | 0.45 / 0.29 | 1.52 / 1.36 | 1.54 / 1.38 |
| Low ceiling edit | 0.45 / 0.28 | 1.54 / 1.37 | 1.55 / 1.38 |
| Glass gallery edit | 1.52 / 0.71 | 2.92 / 2.11 | 2.96 / 2.15 |
| Native world start | | 24.06 / 20.78 | 26.15 / 22.64 |
| Native edit | | 2.83 / 2.51 | 2.88 / 2.56 |

The five-layer rebuild rejected 59,843 cells and traced 18,765 rays
with a median 1,108,244 grid reads on each side. The first vertical
rebuild took 28.64 / 20.57 ms. Each section built one path with 1,368
bytes of temporary storage. No eligible rays meant no path allocation.
The tests cover signed world limits, edits at 39 cells, a filter at
64, a miss at 65, exact and near corner ties and palette overflow.
Skipping the first tied crossing changes the measured color. All
traversal counts, tint tables and mesh effects matched with it intact.

## Falling sand at a world edge

Fill from (-120000, 4, 1) to (0, 4, 1) over a stone floor in a
32 by 8 by 32 empty world. One cell changes. The old scheduler
counted 1,080,027 candidates, skipped the scan and left a suspended
block. Rapier rays still hit its top at 5 after 12 fixed steps, while
the single-cell control settled at 2. The clipped scan visits 18 cells.
Both fills now schedule step 2 and descend one cell every two steps.
The linked runtime compares both collider heights on every update,
then checks the surface pick and readiness, in finite and streamed modes.

```sh
cargo test --locked -p blockloom-voxel --release --lib -- ticks::clipped:: --include-ignored --nocapture --test-threads 1
cargo test --locked -p blockloom-runtime --release --lib -- clipped_sand_brush
```

Plugin checks include reversed corners, reopening after step 1,
signed edges, wet pockets, the last slot in the queue and unrequested
pages at the endless boundary. A disjoint brush produced 120,000 outside
entries in an enabled edit journal and now produces zero. The adjacent
in-world sand still wakes. A genuinely oversized in-world scan still
schedules nothing through this legacy path.

Linux, Core Ultra 9 275HX, median of five runs. Each compares 60 pairs
of 512 scheduling calls in alternating order. Interior p95 was 474 ns
before and 473 ns after. Edge p95 was 326 and 316 ns. The clipped
case went from 4 ns for skipped work to 314 ns to schedule three
cells. The oversized guard took 6 ns. Full plugin Fill including
mesh effects took 0.240 ms p95 for one cell and 0.243 ms for the
clipped equivalent, measured separately from the scheduling loop.

## Protecting water during distant edits

The legacy set, fill, sphere and break operations refuse a whole-cell
edit that could spill pocket water. The sphere guard covers every
corner of its bounding box. A single-cell check now looks up that
key. Larger boxes search the ordered interval and check all three
coordinates. The first wet cell in x, y, z order still wins.
No water index needs updating after a transfer, a flow step or a restore.

```sh
cargo test --locked -p blockloom-voxel --release --lib -- grid::wet:: --include-ignored --test-threads 1 --nocapture
cargo test --locked -p blockloom-voxel --test subvoxels -- water_in_a_carved_channel
```

For study 370, compare the scan in `8fdc8f87` with the new check.
The trial prints first, p50 and p95 times in ns. Four alternating
release runs per build on Linux, Core Ultra 9 275HX, used both x and z
insertion orders and 30 timed pairs after warmup. These are medians
of the eight runs for a distant point with lighting off. Full edits
include building mesh effects inside the plugin.

| Carved cells | Wet | Full edit p50 in ms, before / after | Full edit p95 in ms, before / after |
| ---: | ---: | ---: | ---: |
| 0 | 0% | 0.338 / 0.323 | 0.518 / 0.502 |
| 1,000 | 1% | 0.637 / 0.623 | 0.822 / 0.811 |
| 10,000 | 1% | 0.757 / 0.712 | 0.948 / 0.901 |
| 100,000 | 0% | 1.856 / 0.800 | 2.161 / 0.976 |
| 100,000 | 1% | 1.829 / 0.799 | 2.116 / 0.983 |
| 100,000 | 100% | 2.210 / 0.793 | 2.493 / 0.975 |

With 100,000 cells and 1% wet, the point check alone took 948,864 /
313 ns p95. A first-key hit took 6.90 / 7.34 ns p50. A thin stripe
spanning the whole x range still visited most entries and took 0.427 /
0.445 ms p95. Tests compare exact hits with the scan across signed
seams, reversed bounds, flow, eviction, section replacement and reload.
Rejected edits leave the saved state unchanged.

## Inspecting a block

Run `cargo test --locked -p blockloom-voxel --test voxel -- inspection::`.
Compare the prior break, saved records and events after removing an
untouched twin. Each legacy getter creates one record. Repeated inspection
creates none. The native and portable modules return the same snapshots
and saves before and after adding a label and six ropes. The unit test
in `entities` also reads a new cell at the 16,384 record limit.

With the signed dock scanner on Linux, GPUI Play lit just the marker
and saved zero records on the first scan. Stocking and scanning lit
both and saved one locker. After clearing the lights and exporting,
the installed player and the export shared the same hash prefix
`9d7625a72f3f`. Scanning and clearing in the export reproduced both
Play saves byte for byte (20,410 and 20,376 bytes respectively).

The locker replacement regression starts with stacks of four and two.
With a one-slot replacement of the same kind, direct set used to keep
both in memory and then fail to reload. A batch could lose both.
Direct and batch edits now preserve them through reload. The assembly
test also changes the locker on board, checks the save, reverses the
change and docks. A new design added after saving cannot make an
oversized stack in an older save valid.

## Material names

Run `cargo test --locked -p blockloom-voxel --test solid_models -- warn_on_material`.
The graph emits `STONE`. An adjacent edit uses that spelling and a
second edit uses the custom ID. With pink `STONE` at ID 9 alongside
built-in `stone` at ID 1, the named edit, numeric edit and graph cell
read 1, 9 and 1. Redefining ID 1 in place gives 1, 1 and 1. Only the
first project should show a warning. Check the spelling and both IDs
in Block shapes. The registry tests also cover typed defaults, invalid
properties, reversed order, distinct Unicode names and implicit levels.

Confirmed in the installed Linux GPUI editor. Both projects saved and
passed Problems. Only ID 9 showed the warning in Block shapes. In Play,
an input action recorded all three IDs in a marker. The two sequences
matched the native test, including after the warning was added. The
graph files were identical and both used generator `14b38104645bb108`.

## Generated gates and trees

Use [the grove](../plugins/voxel/samples/signed-dock/README.md#generate-a-grove-and-two-gates)
and run `cargo test --locked -p blockloom-voxel --test edit_terrain -- grove::`.
For seed 7, compare 256 heights, 256 top materials and three 256-cell
slices with a fresh game. The second seed changes the heights. The edit
test combines the gate cap, tree and pit in one stroke. It checks Undo,
Redo, a refused edit after eviction and restore in a fresh plugin instance.
Reordering the block set and changing a color keep the old gate usable.
Reassigning a wedge's numeric ID refuses the save without replacing land.

The installed Linux GPUI editor and packaged game used generator
`783397d8d912843e`. The Z -7 preview matched both roof slopes (47, 45),
the corner (43), the doorway (0) and both biomes (3, 4). In Play, L and
P removed the cap and tree, two Undos restored them and two Redos removed
them again. After the F flight the hole and cut stayed visible. The
standalone game reopened those edits and closed with the same 3,868
bytes in its version 5 save, including 127 air overrides on three pages.

### Saved graphs and unsaved edits

Three files named `hills.blockgen` live in Beach, Meadow and Twin. The
project uses Beach. Twin is a byte copy of Meadow. For seed 7, sample
X and Z from -4 through 3 and a slice at Z 0 from Y 8 through 15.

| Selection | Generator | Heights | Top |
| --- | --- | --- | --- |
| World default or saved Beach | `d26527ac60758874` | 10 to 13 | sand (4) |
| Meadow or Twin | `39a1936240aab20c` | 18 to 21 | grass (3) |
| Meadow with base 25, draft or pasted | `2f0c7f6927b09ebd` | 23 to 26 | grass (3) |

In the original editor, selecting Beach after changing Meadow still
drew grass. Opening the other graph also let Undo put a Meadow value
under Beach. In the updated Linux editor with packaged player
`f8f0da0e7200`, detach World generation, change Meadow's base from 20
to 25 and click Set values without pressing Enter. Blank and explicit
Beach previews both drew sand. Preview this draft drew grass and
identified Meadow. Pasting the same text into Graph allowed inspection
only. Removing Twin between selection and Run cleared the old picture.

Opening Beach while the edit was pending was refused. Undo restored
Meadow's 20. Adding one newline to Meadow on disk blocked Save draft.
After restoring the original bytes and repeating the edit, only
Meadow's base changed, even with Beach selected in the File picker.
The queries left all seven assets and the save directory unchanged.
Play still used Beach. The 64 heights, 64 surface materials and all
64 slice cells agreed with the preview and the earlier installed game.

The first enlarged slice blurred the one-cell sand layer. With player
`c851bf2abe9f` and the matching editor, the picture requests nearest
sampling. In the same 753-pixel-wide view, a vertical sample 82 pixels
from the left (rows 8 through 669) went from 188 colors to five. The
two boundary pixels still blend. All 64 centers matched the three
materials in Play and all 192 readings matched the earlier run.

## Selection stamps

[Signed dock with `--stamps`](../plugins/voxel/samples/signed-dock/README.md#place-an-arch)
turns a five by five arch from Z to X. The destination spans X = -3
through 1 and includes six existing stone cells and two lamps. The
[capture and placement blocks](voxel-stamps.md) preserve the corner and
wedge states, a stair override, nine explicit clears and two untouched
cells. A default state still records all its property values.

On Linux x64, GPUI used the installed stock package `be432acb7f94`
and player `a1df0c6bdddc` with no compiler on the path. Build Game
reported `compiled: false` and copied the original stamp bytes. Play
and a fresh standalone profile both drew six crossed frames for
strict placement. Attempting that placement produced no checkpoint.
In replace mode the marks changed to slashes. Live capture and the
asset each placed the same arch with one open doorway. The exported
game also reopened the editor's placed checkpoint.

The checkpoint checker compared 25 source and 25 destination cells
after each accepted edit and history change. The table gives SHA-256
prefixes for the entire JSON file. Both runs gave the same values.

| Check | Prefix |
| --- | --- |
| Undo to original | `7970f13eaecf` |
| Add obstruction after preview, attempt placement | `373242ed86b3` |
| Place from capture, place from file or redo | `b25354cd6833` |
| Close standalone after redo | `b25354cd6833` |

Native host tests also changed the file after preview, removed it
before restart and compared the restored world. A separate seam test
compared dirty pages, navigation regions and turned states with an
equivalent hand-authored stroke after renumbering the corner block.
The native and Wasmi hosts returned matching reports, outline mesh,
commit, stale refusal and undo for a smaller signed arch. This tests
the plugin boundary. The visual checks used the native Linux builds.

### Capturing and placing stamps in GPUI

On Linux x64, the installed stock editor (`028408de140d`, adapter
`d5bd144d4530`, player `ee704e0adb20`) captured the signed dock arch
from X = -10. The Voxel stamps panel showed 14 blocks, nine clear
cells and two untouched corners. Moving focus out of an unchanged
coordinate preserved the review. Create file wrote a new
`selection.blockstamp` whose parsed contents matched `arch.blockstamp`.

After reopening, a quarter turn at [-1, 1, 0] in strict mode marked
six occupied cells and offered no Apply action. Replace marked those
same six cells. Changing the rotation dismissed the review. Previewing
the original turn and applying appended 20 edits, including six clears.
Save, undo and redo through the attached shell restored exactly 36, 16
and 36 lines. The editor also refused a changed input, a changed file,
a stale review after a project edit and an attempt to overwrite the file.

Reopened Play and a standalone export with a fresh save directory
showed the two inward slopes and open passage. The export reused the
sealed player without compiling. Both passed the 50-cell check in
`check_arch.py` and saved identical checkpoints (`09b5a72d178d`).
The SHA-256 prefix of the sorted, compact JSON grid was
`4411204d5d94d539` in both and in the independent in-game placement
above. The project edits account for a different whole-save hash.

## A powered lift with an editable deck

Use the [Signed dock lift](../plugins/voxel/samples/signed-dock/README.md#ride-the-lift).
Its chassis and deck start as 32 terrain cells. G promotes the deck to
dynamic, marks two face sockets and creates a limited hinge. The motor,
brake and driver seat are separate project actions.

Two native regressions failed before the runtime fix. One submitted a
joint while its promoted members were waiting for mesh sync. The other
attached a hinge to bodies already touching. Old contact data held the
second deck at 0.16 degrees. Both now pass, along with the long-idle
start, reverse, removal of a separate stop, rider jump and walk-off,
blocked dismount, split, stale input and restart cases. The runtime
suite ran 28 joint tests. The assembly, sync and plugin checks also
covered rotating the centre offset before inheriting point velocity,
a stale endpoint with a missing partner and refusing a bearing edit.

On Linux x64, stock GPUI Play and a fresh export used adapter
`4c46c13d952d` and player `a0110d58a578`. Setup reused the installed
player and export reported `compiled: false`. The checks below compare
each complete saved file across the two runs. The socket gap rounded
to 0.0000 m at every stop. The board edit advanced the deck revision
from 2 to 3 and kept the incarnation, hinge and driver binding.

| Action | Deck angle | Checkpoint SHA-256 prefix |
| --- | ---: | --- |
| Raise to the stop and try to remove the pin | 14.72° | `71b10fe72bb5` |
| Fit the corner board at the stop | 14.72° | `99f8abfb8e0a` |
| Clear the stop without issuing a new motor command | 45.00° | `abf044c0779c` |

The export named the protected pin and refused the cut. Its final file
still matched after closing. In a second check, GPUI mounted the driver,
raised the deck and reported `blocked` at the limit. A checkpoint taken
during that drive (`2957cdb54dfb`) recorded 30.85°, a nonzero angular
velocity, the motor off and the next lease set to 2. The exported game
opened a copy, settled to level and reported no pilot. A new pilot
could drive and dismount. The next checkpoint reserved lease 3.
These steps exercised a local driver. The LAN ferry test above uses
its own controls.

## Two runners and four sliders

The [walking workshop](../plugins/voxel/samples/signed-dock/README.md#walk-on-two-runners)
has a wooden chassis, two carriages and two feet. A foot is one dynamic
body with two rails, posts and a crossbar. The rails alternate so either
foot can carry the load. Four limited sliders move the carriages along
the chassis and the feet up and down. The game requests positions.
Rapier determines where the five bodies land.

The project reads the last solved positions and impulses. It waits
for both feet to plant, lifts the first, advances it, transfers weight
and brings the second forward. A landing needs three consecutive
loaded readings. Each swing needs a supporting surface
with the same identity and revision. Neither a speculative contact nor
a wall with a horizontal normal qualifies. The game stops sending power
on release, a lost stance, a stall or a missing pilot. The seat also
cuts all four motors after twelve ticks without input.

The sample builds the bodies first, then reads their IDs to join them
and finally reads the joint IDs to bind the seat. A setup with all
three steps in one tick produced five bodies and zero joints in Play.
The long carriage travels 0.9 units either way. Restricting the rear
guide to 0.025 units each way keeps the unpowered chassis over the foot.
With two long guides the feet stayed at the stop but the chassis slid
back 0.875 units. With the short guide in GPUI Play, it moved 0.014.

In the Linux build, removing two trenches under the rear foot during
a swing stopped the drive. A one-cell trench could leave a turned rail
on the adjacent cell. Repair raises the rear foot while the front foot
bears weight, checks the difference in height and then fills the floor.
The rear foot settled at y = 1.000. After repair the chassis advanced
1.583 units, then reversed 1.237. The position checks use saved poses
after coasting with all four motors off.

The same Linux player reopened the editor's blocked save with the first
lease retired. The driver could only move after mounting again. Clearing
the wall and stepping forward moved the chassis 1.27 units from its
spawn. The VOXEL package and player hashes began with `e0f17831ac00`
and `b15beba1a9ce` in both exports.

The [guest controller test](../plugins/voxel/samples/signed-dock/README.md#share-the-walker)
runs a dedicated host and two guest worlds in one headless process.
A second mount failed while the first guest held the seat. A wall stalled
the machine without a timeout. After clearing the wall, the host kicked
the moving pilot and parked all four drives. Both guests saw five
members after rejoin. A fresh lease went to the other actor, who reversed,
released the controls and dismounted. Three runs passed with separate
saves. Each guest has its own Bevy gamepad, including the idle returning
guest. Without that idle pad, the test could sample one controller twice.

### Native measurements

Use the focused 3D runtime fixture at 60 Hz. The test drives the plugin
directly and reads back the installed bodies after physics.

```sh
cargo test --locked -p blockloom-runtime --lib -- plugin_joints::voxel_integration_tests::stepper:: --include-ignored --nocapture --test-threads=1
```

With input every two, three and four ticks, three forward steps moved
the chassis from x = 5.500 to 7.365, 7.369 and 7.389. Two reverse
steps returned it to 6.185, 6.178 and 6.189 respectively. The test
projects the five members' mass centres into the supporting foot's
11 by 7 footprint, weighted by their installed masses. The minimum
margin was 2.498 world units on the flat run. All six mid-step releases
allowed a fresh start.

The stop at x = 11 held both leading toes within 0.02 of the wall
and limited chassis drift to 0.1 after five seconds without power.
Removing it allowed a step to x = 6.111. Separate checks landed a foot
on a 0.125 rise and tracked a contact in the local frame of a turning
platform. Editing that platform
invalidated the point. Removing the entire floor invalidated support
before the next solve and the chassis dropped by more than one unit in
32 ticks. Splitting a foot revoked the lease and disconnected the seat.
The three surviving motors stayed off across restore.

For the cost comparison, use the same command with a release build
and `--config 'profile.release.package.blockloom-runtime.opt-level=0'`
and `--config 'profile.release.package.blockloom-core.opt-level=0'`
before the test separator. After a warmup, record 12 walking cycles.
Replay the same positions and yaw with five kinematic bodies and no
joints. The update timer excludes pilot commands, pose requests and
trace capture. Each edit sample includes a material change on the
chassis and two updates to reach the next collider sync. Physics covers
the last sync through writeback. All times are headless milliseconds.

| Case | Samples | Physics p50 / p95 / p99 | Update p50 / p95 / p99 |
| --- | ---: | ---: | ---: |
| Walk | 2,202 | 0.426 / 0.669 / 0.763 | 1.338 / 1.906 / 2.100 |
| Replay | 2,202 | 0.176 / 0.204 / 0.225 | 0.667 / 0.760 / 0.866 |
| Walk edit | 128 | 0.217 / 0.259 / 0.294 | 2.827 / 3.203 / 3.356 |
| Replay edit | 128 | 0.190 / 0.216 / 0.224 | 2.321 / 2.488 / 2.578 |

Other builds were running. The replay skips roll, pitch and all contact
decisions. These measurements estimate the cost of this rig in one
simulation. They do not establish a frame rate or a crowd size.

## Generated and hand-placed gates

Follow the [two-wall check](../plugins/voxel/samples/signed-dock/README.md#compare-a-generated-gate-with-a-hand-placement).
One `.blockstamp` supplies both gates. A 90° turn remaps the two
corner states to 41 and 43 and the slopes to 47 and 45. All 91 cells
of the slice matched native Play in the module test. The 23 claims
from the higher priority plan include nine air cells. The wall still
owns both ends of the top row. Reversing priority blocked all 23,
including the nine clears. A cropped preview counted just the claims
inside the slice.

The signed boundary test uses 256 seeds, four turns and three orders
for eight clipped pages. Across 8,192 distinct plan IDs the 1, 2 and
5 weight variants won 1,019, 2,111 and 5,062 times. Reordering the list
and moving the files kept their keys and results. Tests also restored
a world before its first visit, including an unselected variant, and
refused corrupt or incomplete pins without replacing live state.
The native and Wasmi hosts agreed on the preview, the cut and restored
checkpoint. This exercises the plugin's portable entry point only.

On Linux x64 GPUI and an independent export of the seed 7 fixture
used generator `63d5ce3383b7fee0`. The captured preview had 69,632
samples over two pages. Running the form twice in a detached window
and scrolling back to the image showed the source, turn and counts
both times. The first installed check used player `f1b569e16c2f`.
The export reported `compiled: false`. Checkpoints matched byte for
byte at placement and after cutting the left gate.

| Stage | Saved overrides | Checkpoint SHA-256 prefix |
| --- | ---: | --- |
| Undo the placement | 0 | `fee575ff5f51` |
| Place the right gate | 22 | `e250253bedf5` |
| Cut the left corner | 23 | `1cfd2f6bc8cd` |

The export returned from the flight with both changes. The cut also
survived an interrupted editor process. In a copy of the export, removing
the middle column of clears left the resumed game untouched. A new
profile showed a pillar of dirt in both openings after placement,
generator `450398158a73523b`. Moving the wall in the graph refused
the old slot and left its hash unchanged.

After adding the upload budget to preview, the sealed plugin
`9eed35498caa` reported one candidate and 23 cell visits. Player
`d735f400c6f0` reopened the cut in GPUI and the five-asset export
with no compilation. Both kept checkpoint `1cfd2f6bc8cd`. Changing
only the wall anchor from x = 5 to x = 6 in a copy displayed the slot
name, both generator revisions and the instruction to restore the
matching recipe or choose another slot in the standalone window.
Closing it preserved the same bytes.

### Cost of a generated stamp

```sh
cargo test --release --locked -p blockloom-voxel --lib -- stamp_page_cost --ignored --nocapture --test-threads=1
```

On an Intel Core Ultra 9 275HX running Linux, two warm-up seeds preceded
30 measured seeds. The order of each pair alternated. Each row reports
the median cold compile from in-memory text and the median and p95 of
per-seed median times over seven warm 32³ pages. Every pair checked
identical blocks, chest owners and sample counts. The 128 plans come
from eight rules of 16 anchors. The 256-cell example has two end blocks
and a centre clear. The test also checked both ends on separate pages
and rejected a 257-cell asset before generation.

| Span | Plans | Source | Input bytes | Compile ms | Compile heap bytes | Warm p50 µs | Warm p95 µs |
| ---: | ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 5 | 1 | Boxes | 908 | 0.46 | 1,264,830 | 502 | 602 |
| 5 | 1 | Stamp | 1,951 | 0.17 | 322,311 | 496 | 570 |
| 5 | 128 | Boxes | 6,725 | 19.39 | 45,154,404 | 545 | 572 |
| 5 | 128 | Stamp | 3,673 | 1.48 | 2,988,068 | 526 | 545 |
| 256 | 1 | Boxes | 440 | 0.22 | 373,166 | 518 | 526 |
| 256 | 1 | Stamp | 549 | 0.22 | 265,765 | 518 | 526 |
| 256 | 128 | Boxes | 2,981 | 3.34 | 7,236,892 | 616 | 651 |
| 256 | 128 | Stamp | 2,271 | 1.44 | 2,930,692 | 527 | 636 |

Heap counts are cumulative requested bytes including reallocations.
Both routes requested 1,075,520 bytes per warm page with one plan
and 1,100,608 with 128. Each request generated only its own page
with 34,816 samples. There are no runs to decode on the warm path.
The gate visits 23 stored offsets per plan and the sparse span visits
three. All four stamp p95 times were within 10% of equivalent boxes
in this run and the initial paired pass. The machine was shared.
This measures graph pages, separate from meshing and display.

## Cubes and data-defined mesh cost

```sh
python3 plugins/voxel/tools/mesh_cost.py /tmp/voxel.csv --cpu 6 --samples 90
```

Run with Python 3.12 or newer and Cargo dependencies cached locally.
Choose an available CPU on Linux or omit `--cpu`. The tool uses
`git archive` in a temporary folder and the current lockfile to build
three release binaries. It interleaves workers in seeded random order.
Here `7253a164` is the research snapshot and `29751795` is the last
commit before `solid_v1`. The measured source at `8b2ab23d`
uses the same slab and south ramp as those controls,
then replaces both with inline definitions.
The new and pre-solid builds produced identical buffer fingerprints
for indices, positions, normals, colors and UVs on an untimed pass.
The older research control matched triangle counts and bytes but
had different fingerprints. These are untextured CPU meshes.

On a shared Intel Core Ultra 9 275HX with Linux and Rust 1.100.0,
five warm-ups preceded 90 rounds. Each cell below is the p95 in
milliseconds across round medians. Each median covers seven 32³
mesh builds or five seam edit pairs. A pair removes and replaces one
ramp at x = -1, rebuilding both sides of the seam after each edit.
The mix includes 655 or 8,192 shaped cells in a full volume.

| Scene | Research | Pre-solid | Current aliases | Inline | Triangles |
| --- | ---: | ---: | ---: | ---: | ---: |
| Dense | 0.808 | 0.216 | 0.220 | | 12 |
| Uneven surface | 1.039 | 0.651 | 0.654 | | 6,246 |
| Two materials | 0.814 | 0.216 | 0.219 | | 132 |
| 2% shapes | 2.921 | 1.960 | 1.200 | 1.230 | 9,645 |
| 25% shapes | 13.709 | 12.696 | 10.164 | 10.769 | 88,834 |
| Seam pair | 7.271 | 4.375 | 2.904 | 2.883 | 34,857 |

On CPU 6 the largest clean-cube p95 increase was 1.6% against pre-solid.
A second run on CPU 5 over 180 rounds measured dense at 216 vs 220 µs,
uneven at 664 vs 646 µs and two materials at 230 vs 224 µs.
No clean scene exceeded the proposed 5% threshold in either run.
The second inline 2% p95 was 1.581 ms against 2.553 ms pre-solid.
These results exclude frame presentation, collision and serialization.

| Scene | Pre-solid requests | Current requests | Pre-solid bytes | Current bytes | Mesh bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Dense | 34 | 34 | 178,880 | 178,880 | 1,104 |
| Uneven surface | 70 | 70 | 1,944,896 | 1,944,896 | 574,632 |
| Two materials | 48 | 48 | 214,336 | 214,336 | 12,144 |
| 2% shapes | 1,559 | 1,568 | 2,748,268 | 2,836,028 | 888,180 |
| 25% shapes | 30,068 | 30,080 | 30,028,016 | 30,224,560 | 8,336,328 |
| Seam pair | 23,427 | 23,463 | 11,830,204 | 12,157,644 | 3,288,724 |

The meter counts cumulative requested bytes, including reallocations.
Inline and aliases had equal counts. The 2% case used 3.2% more
heap traffic than pre-solid. Clean scenes used 67,648 bytes more
than the older research snapshot and the same as pre-solid.
The CSV retains each round and output fingerprint.

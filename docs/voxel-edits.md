# Voxel edit receipts

Use **pick surface** as the input to **edit surface** in a running cubic
world. Choose remove or chip for the hit itself. Choose place or source for
the cell across an outer face. To drain a source, include water in the pick.
Removing a part leaves the surrounding host in place. Read **last voxel edit
receipt** after yielding for a tick. Use [my voxel edit result](voxel-picks.md#read-a-pick-in-a-block-script)
to separate this actor's attempts. The [pick fields](voxel-picks.md)
distinguish the placement cell from the point on the surface.

The **apply voxel edits** block takes a JSON list. This stroke cuts a pocket,
fits a lamp and adds a measured volume of water in one step. It uses the
[Signed dock](../plugins/voxel/samples/signed-dock) definitions.

```json
[
  {"op":"place","cell":[-2,1,2],"material":"stone"},
  {"op":"chip","cell":[-2,1,2],"region":[[1,2,1],[7,8,7]]},
  {"op":"embed","cell":[-2,1,2],"region":[[3,2,3],[5,8,5]],"material":"lamp"},
  {"op":"pour","cell":[-2,1,2],"sub":[1,2,1],"material":"water","amount":96}
]
```

Each operation uses a signed `cell` in X, Y, Z order. A stroke has one
coordinate system, either terrain or a single assembly. A material can be a name, a state such as
`corner[facing=west]`, or a numeric ID in this world's palette.

| Operation | Additional fields | Behavior |
| --- | --- | --- |
| `place` | `material` | Requires air. |
| `set`, `remove` | `material` for set | Replace a block or clear it. Remove parts and water first. |
| `shape` | `shape` | Stock shape, `force_cube` or `default` to use the authored model. |
| `box` | `end`, `material` | Both corners are inclusive. |
| `sphere` | `radius`, `material` | Integer radius centered at the cell. Use air to remove. |
| `stamp` | `blocks` | List of `[[dx,dy,dz],material]` pairs with unique offsets. |
| `chip`, `fill` | `region` | Cut or refill an eighth-cell box. Slopes need an explicit reshape first. |
| `embed`, `unembed` | `region` and `material` to embed, `part` ID to unembed | Attach or remove one part. |
| `source`, `drain` | Level zero `material` to place, `source` ID to drain a tracked source | Each new source gets a unique ID. A legacy source has no ID. |
| `pour`, `scoop` | `sub` and, for pour, `material` and `amount` | Add a volume in eighth-cell cubes or empty a connected pocket within the cell. |

A `region` is `[low,high]`, in eighths from 0 to 8 with the upper corner
excluded. A `sub` address is in 0 through 7. The operations run in order on
temporary cells. A refused step leaves the world, IDs, tick queue and edit
history untouched. Only the final change to each cell is published.

For a reusable selection with a pivot, explicit openings, rotation and
conflict checks, use [voxel stamps](voxel-stamps.md). The `stamp`
operation above applies a list of offsets directly in a stroke.

## Project tools and costs

Use **edit surface with rule** to check a block's current tags and state
before changing it. Give the block a [surface pick](voxel-picks.md) and a
[version 1 rule](voxel-surface-rule.schema.json) as JSON. In the
[quarry](../plugins/voxel/samples/shape-games), one drill bit buys two bars.

```json
{
  "version": 1,
  "when": {"type": "ore", "tags": ["mineral", "hard"], "state": {"grade": "high"}},
  "action": "remove",
  "inputs": [{"cell": [-3, 1, 1], "material": "bit"}],
  "outputs": [
    {"cell": [1, 1, 1], "material": "bar"},
    {"cell": [2, 1, 1], "material": "bar"}
  ]
}
```

The host repeats the pick and reads the registry entry at the hit.
Supply a block type, one or more tags, or both. All tests must match.
Type and tag names ignore case. State keys and values match exactly.
Omit `state` to match every variant. Write a block name or a named
state such as `awning[facing=west]` wherever a material is required.

| Action | Hit | Change |
| --- | --- | --- |
| `remove` | Intact block | Clear the hit cell. |
| `chip` | Carvable solid | Cut one eighth-cell cube at the hit. |
| `place` | Outer cell boundary | Set the adjacent empty cell to the rule's `material`. |

Only `place` takes a top-level `material`. Inputs consume the named
intact block. A carving, shape override, paint, fluid or stored entity
prevents consumption. Outputs require empty cells. Every slot uses
absolute signed coordinates. Keep the hit, placement and all slots
distinct. Each change must take effect. A blocked second output leaves
the first slot, the ore and the drill bit untouched. One undo restores
the whole exchange, including generated blocks.

Keep the rule within 8192 UTF-8 bytes and 16 inputs and outputs combined.
Use loaded cubic terrain. Parts, moving grids and water have their own
edit operations. The schema checks the document shape. The module also
checks the combined budget, unique cells, live registry, occupancy and
the normal stroke limits. There are no callbacks, files or random draws.

The host's game scripts choose the tool, enforce permissions and supply
the rule. Accept a player's action and compute its ray on the host.
Never take a cost list or a success claim from a guest. These examples
use visible supply cells. A separate inventory would need its own
atomic exchange before charging a player.

## Module calls

- `surface_edit` takes `pick` (the object or its reporter text), `action`
  and, for placement, `material`. It repeats the ray and checks identity,
  state and revision. A moving hit must also match the current pose.
  For a project rule, pass `pick` and `rule` alone, with an optional
  calling `actor`. A rule can be a JSON object or its text.
- `edit_batch` takes `ops` as an array or its JSON text. Optional `expected`
  for terrain accepts `generation`, `revision` and an optional fixed physics
  `epoch`. For a local stroke pass `assembly` and the required `expected`
  object from that body's `version`.
- `member_edit` takes a fresh assembly `pick` and `ops` in that body's local
  coordinates. The **edit assembly at surface** block accepts both as text.
- `edit_history` takes `direction` set to `undo` or `redo`. An optional
  `edit` ID guards the top of the stack. Undo and redo require the cells
  to be loaded and unchanged. Simulation can make an undo stale.
- `last_edit` returns `receipt` and the same summary as JSON text in
  `value`. It omits the mesh effects, payloads and tick schedule.
- `edit_info` returns a flat summary in `value`. With no arguments it
  reads the global result. With the calling actor's ID in `actor`, pass
  `back` from 0 through 31 to select a recent attempt by that actor.
  The ID is a lookup key. The game host still decides who can edit.

An `accepted` terrain receipt includes the edit ID, changed cell count, inclusive
bounds, affected cell tiles, generation, revisions and next undo and redo
IDs. The full module response also contains `changes` in coordinate order,
with the before and after payloads, and `ticks` with old and new due times.
Use the single `voxel_edit` event (edit ID, direction, revision, count) to
react. The project decides inventory, permissions, drops and audio.

A `no_change` creates no step. Check `status` for `stale`, `unloaded`,
`outside`, `occupied`, `empty`, `missing`, `not_ready`, `no_placement_face`,
`busy`, `bearing` or `rejected`. Read `reason` for the next action. The edit admits up
to 2048 visits in a span of 256 cells per axis, with up to 64 mesh tiles
including their boundary work. A streamed edit can merge with already
queued tiles. New partial updates have a 256-tile queue budget.

An accepted edit commits cell data. In streamed worlds, check `tile_status`
at each relevant cell for collision readiness and relighting. A pending
mesh may still be on screen. History holds up to 32 steps or 4096 changed
cells in this run. A checkpoint saves results, including assigned source
IDs and the high water mark in version 6. Restoring starts fresh history.

For a lit world, `tile_status.light` gives the generation, base cell
and width of the lighting tile. `published` and `queued` each give
the cell `revision` and light `sequence`, or null. The sequence can
advance when the sun changes without a cell edit. Compare values in
the same generation. `relight` is true while this tile has deferred
color work. A mesh rebuild also samples current lighting. Publication
means VOXEL emitted the mesh. Use the renderer trace for display time.

`tile_status.display` requests a separate upload receipt for the same
tile. Compare its `revision` to `collision.submitted`. A ready upload
can precede `collision.installed` or follow it. Check `display.fixed`
and `display.status` together, or use the
[published surface picker](voxel-picks.md#require-a-published-surface).
The tile's top-level `ready` remains the collision check at that cell.

## Material reactions

A native desktop host can change a supported cube in place or move it by
one horizontal cell when its material changes. This uses VOXEL's terrain
owner and the same transfer path as a deck. Leave the finite water and
heat in the calling field. A changed palette ID carries neither water
nor heat. Existing water levels, eighth-cell pockets, tick queues and
actor moisture retain their own units.

### Creator blocks

[Material Lock](../plugins/voxel/samples/material-lock/README.md) builds a
playable gate and a test that sweeps Walker through the opened passage.

Under **Voxels**, use **probe** and **voxel change status** as reporters,
and **apply voxel change** as a statement. Store the probe in a text
variable. It preserves the exact tick and tile revision integers. Use
`here` to change the material in place or `+x`, `-x`, `+z` or `-z` to move
one cell at the same height.

For a project with a living-world material cell called `bank`, a dirt
cube at `(-1, 1, 4)` and support under both sites, use this block sequence.

```text
WHEN STARTED
wait until (wet of @bank) = 1
set receipt to (probe dirt at -1 1 4 as grass +x)
if (voxel change status receipt) = ready
    apply voxel change receipt
    wait 0.1 seconds
    set outcome to (voxel change status receipt)
```

The probe and statement belong in the same script step. While the status
is `not_ready` after applying, yield and check the same receipt again.
Use the new support only at `installed`. On `stale` or `unloaded`, check
the current terrain and probe again. A refusal such as `occupied` leaves
the site intact. A block reacts to an accepted field reading. A refused
reaction leaves that reading intact. After a reload, use **is dirt at
-1 1 4 now grass +x** to check the installed sites again.

### Native host

1. Run the field on a trial copy for the accepted tick. Query
   `material_probe` with signed cell coordinates and numeric palette IDs.
   For example, `{"from":[-1,1,4],"to":[0,1,4],"before":2,"after":3}`
   moves dirt one cell onto clear ground and changes it to grass. Use
   the same coordinates twice for an in-place change.
2. On `ready`, pass the entire returned `cut` to `material_transition` in
   that fixed step. Use a host action inside the physics query scope.
   On `accepted`, keep the trial field, deliver all effects and retain
   `publication`. The grid has changed. Repeating a cut while its
   publication is current returns `duplicate` with no effects. Never
   apply the field twice.
   A refused transition leaves the grid unchanged. Read `reason`, keep
   the previous field and probe again before retrying.
3. Poll `material_installed` with the entire publication. Wait through
   `not_ready`. Only `installed` confirms the collider groups at the
   reported fixed tick. Inspect `tile_status.display` separately for a
   renderer upload. If the receipt becomes `stale`, reread the owner and
   the current support before reacting again.

The Rust entry points are `World::material_probe`, `material_transition`
and `material_installed` with the types in `blockloom_voxel::material`.
An engine plugin can call them from `WorldDriver::step` and return the
submission's effects from `WorldDriver::effects`.
The read set includes the installation session, run epoch, generation, grid revision, fixed
tick and every affected tile's installed revision. Keep the integers
lossless. Serialize reactions and consume each publication before the
next change. The last receipt is transient. A VOXEL checkpoint preserves
the resulting blocks and clears the receipt on restore. Use
`material_present` to read the installed result again and a
[shared save](architecture/materials.md#shared-saves) to capture both
owners together. The terrain action alone offers no script undo or
network replay.

Use unshifted, solid cubic terrain in 3D with ordinary CPU meshing
and no active reference-frame crossings. Both materials must be plain,
fixed colliders of equal density. Load the two sites, their neighbors, the mesh halo
and solid columns down to `anchor_y`, at a depth of 1 through 64 cells.
Paint, shape overrides, embedded parts, fluid, inventories and scheduled
work exclude a site. A move requires clear tops, an empty destination
and an instantaneous check against live
queryable solids inset by 0.0005 cell on each face. Treat the move as an
authored change to static terrain. It models neither a falling body nor
a continuous push.

Run `cargo test --locked -p blockloom-runtime --lib voxel_tests::material`
for the linked fixture. It checks the water path through the first 32
accepted intervals, a walker falling after the seam changes, both Rapier
colliders, the Bevy mesh colors and independent actor moisture. It saves
a common record to a scratch disk store, reopens the project in a new app
and pumps the bank below its wet threshold.

## React to local terrain changes

Use **when voxel regions change** for changes to loaded terrain, including
block ticks and moving blocks between terrain and a deck. Use **voxel
changes after** to read batches as JSON. Start at zero, then store the
returned `sequence` for the next call. An edit can touch several tiles.
Edits to the same tile before publication can share one report.

The module operation `regions` accepts `after` and an optional
`generation` from a previous result. It returns the current generation,
sequence, number of pending tiles, `reset` and up to 16 recent batches.
If the world changes or the reader falls behind, `reset` tells it to
refresh its local view from current cells. Start again on a new run.
An unloaded tile leaves the queue. Check residency before using an old
result. The host publishes events. A guest cannot use them to admit edits.

The `voxel_regions` event carries the sequence, generation and batch.
Each batch records the physics epoch and up to 32 regions. Each region
gives its signed 16-cell tile, inclusive cell `bounds`, world `min` and
exclusive `max`, and the latest cell `revision` for that region. Native
solid worlds with fixed readback wait for matching collision. Their
`installed` field gives the shape revision and fixed tick. An
`installed` value of `null` means only mesh publication was checked.
Use `tile_status` for later lighting or collision work.

## Editing a moving assembly

Use **assembly ID named** to find an existing member by its exact label.
Zero means the label is missing or ambiguous. Use **pick surface** on the
deck to target one cell with **edit surface** or a group with **edit
assembly at surface**. A terrain pick cannot start a local stroke.

Use coordinates from the start of the stroke. Placing at a negative edge
grows the grid and moves the pivot within it. The deck stays on course.
The `shift` in the receipt maps old coordinates into the new grid. Each
change pairs `cell` with `result_cell`. A member receipt gives `assembly`,
`version`, the member's `revision` and the separate `world_revision`.
The event appends the assembly ID as a fifth argument.

A stroke can add a lamp, cut a pocket and pour water aboard. Whole water
sources require terrain. Leave at least one solid and keep each dimension
within 128 cells and the total within the project's cell budget.
Seat and socket cells are protected. The entire mesh must validate before
any cells change. Undo and redo keep the current pose, velocity and trip
while restoring the grid, inventory, tick delays and pivot. Splitting,
docking or an outside shape change invalidates earlier steps for that body.

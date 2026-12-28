# Picking a VOXEL surface

Use **pick surface** in the Voxels palette to get a JSON string. Plugins
can call `surface_pick` to read the same object directly. Keep the original
`voxel_distance`, `break_voxel` and `place_voxel` blocks for games that
target the bounding cell of a named shape.

Use a world origin, any nonzero direction and a positive reach in metres.
The reach limit is 1024 cells. For example, aim down over the corner in
[Signed dock](../plugins/voxel/samples/signed-dock/README.md).

```json
{"x":-0.5,"y":4,"z":-0.5,"dx":0,"dy":-1,"dz":0,"reach":6,"fluids":true,"collision":false}
```

Check `status` before using a hit.

| Result | Meaning |
| --- | --- |
| `hit` | The first occupied surface meets every requested check. |
| `empty` | The ray crossed no target within reach. |
| `unloaded` | A page needed for the ray is unavailable. Try again after streaming. |
| `not_ready` | Physics or a requested upload is still pending, unavailable or stale. Wait or use a supported target. |
| `missing` | A requested assembly no longer exists. |
| `occluded` | The nearest surface belongs to a different subject than the requested assembly. |

`point`, `normal` and `distance` are in world space. `cell`, `section`,
`tile`, `subcell`, `local_normal`, `placement_face` and `placement_cell`
use the subject's grid. Each section spans 32 cells and each tile spans 16.
Negative addresses round down. `cell_point` measures from the cell's low
corner in cell units. A ray starting inside a solid can have no normal.
Slopes and recessed surfaces have no adjacent placement cell. Inspect
`space`, `assembly` and `pose` before using a local coordinate. An optional
`assembly` ID restricts the result while retaining nearer occluders.

`kind` distinguishes a solid, an embedded part and fluid. `material` and
`block` identify the hit. `host_material` identifies the surrounding block.
An embedded part carries a stable `part` ID. With fluids enabled, a level
of zero identifies a source. Held pocket water has no level. With fluids
disabled, a ray can pass through water to the surface beneath it.
`shape` describes the realized cell, including overrides. `model` describes
the host's authored binding, if present.

`version` identifies the data generation, revision, contents and assembly
incarnation. The optional `collision` input checks the cells the ray
crossed up to the hit. Removing a wall cannot expose the next block
until physics has removed the wall too. An edit beside the ray can keep
its old support. A moving surface or an assembly with a hole along the
ray also needs the same incarnation, shape revision and fixed pose.
An unconfirmed crossing returns `not_ready` with the blocking cell or
assembly, including when no visible solid remains.
It stays unready for players without this readback. Physical installation does not establish
GPU visibility. The `request` object lets the caller repeat the query.
The gameplay surface query requires a cubic world. Smooth worlds keep
their existing density ray.

## Read a pick in a block script

Store the JSON text from the picker. Pass it to **surface details of**
and use **field of record** to read `status` and `hit`. The reporter
describes the stored result without casting another ray. Use the
original text with **edit surface** for a fresh check.

On a hit, read `kind`, `block`, `shape`, `space`, `distance` and
the signed cell coordinates `x`, `y`, `z`. If `placement` is true,
`place_x`, `place_y`, `place_z` give the adjacent cell. Unavailable
coordinates read as zero. `fixed` describes physics readiness and
`display` gives the requested upload status, or empty text. Identifiers
such as `assembly` and `revision` use decimal text to keep every digit.
An unreadable pick returns `invalid`.

The game runs plugin commands after the script yields. Wait a tick
before reading **my voxel edit result**. Use 0 for this actor's latest
attempt, 1 for the previous one and so on. Two commands on one tick
still give two results. The record contains `status`, `reason` (up to
1024 characters), `changed`, `revision`, `edit`, `undo` and `redo`.
Absent identifiers are empty text.

The world retains the latest 32 script attempts across actors for
this run. An unavailable result has status `none`. Attempts include
refusals, undo, redo and stamp placement. Coordinate scripts on the
same actor if they share a tool. **Last voxel edit receipt** still
returns the latest JSON summary across the whole world.

## Require a published surface

On a native player with solid CPU terrain, run **pick published surface**
each frame while aiming. Pass the result to **edit surface** only when
`status` is `hit`. The first request can return `not_ready` while the
renderer checks the group. Repeating the request also keeps the upload
receipt active. From a plugin, use the same `surface_pick` ray with
`"display":true`. This requires both the fixed collider and a render
upload even if `collision` is false.

The check covers the crossed terrain tiles, including any emptied
tile in front of the target, and intersected assembly bounds up to
the hit. An assembly must also have its matching fixed pose. The edit
repeats the same checks before changing anything. A stale surface
cannot expose a block behind it for a second edit.

`display.groups` counts the checked groups. `display.fixed` reports
whether all of their colliders match. Check `display.status` and
`display.group` to locate a pending upload. A ready frame confirms
that the renderer processed the group and its material buffers.
An off-camera, occluded or out-of-frame surface can still be uploaded.
Use camera or pixel checks for visibility. Display checks do not grant
edit permission. Headless hosts, previews and players without a render
readback can use the original picker.

The scene paint and ball tools require a free adjacent cell. Erase and
shape target the first occupied cell. A moving body cannot produce an
edit in the static grid. A partially occupied destination stays intact.

Use the returned object or its JSON text in a [surface edit](voxel-edits.md).
A tracked whole source carries `fluid.source_id`. A pocket or an older
untracked source has no ID.

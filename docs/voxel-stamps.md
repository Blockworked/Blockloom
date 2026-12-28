# Voxel stamps

Copy a selection of cubic terrain and place it as one undoable stroke.
The [arch example](../plugins/voxel/samples/signed-dock/README.md#place-an-arch)
includes a saved file and a matching live selection.

## In the editor

Stop Play and open **Plugins**, **Panels**, **Voxel stamps**. The panel
reads the project terrain, including its generator, world file and saved
edit list. A player checkpoint can contain different terrain. Use a fresh
save slot to try the new starting world.

1. In **Capture a selection**, give the file a name without a path or
   extension. Set **From** to the lower corner, **To** to the upper
   corner and **Pivot** to the point to turn around. Use whole numbers.
2. Turn on **Opening** to mark a box of empty cells to clear. Both ends
   are inclusive. Add individual world coordinates to **Leave** to skip
   occupied cells. Keep the opening and skipped cells separate.
3. Choose **Preview**. Green cells place blocks, blue cells clear
   openings and gray cells stay untouched. The picture shows every
   slice along the shortest axis, starting at the lowest coordinate.
   **Create file** writes a new `assets/stamps/<name>.blockstamp`.
   Choose another name to keep an earlier version.
4. In **Place a stamp**, choose the file, destination pivot, turns and
   mode. Preview again. Red crosses block placement. Orange slashes in
   replace mode mark occupied cells that will change. Review the
   number of changed cells and choose **Apply**. A blocked placement
   or a world that already matches has no Apply button.
5. The editor appends the changed cells to **World** in a single undo
   step. Undo and Redo affect this placement. The stamp file stays
   available for reuse. Changes to that file affect future placements.

The editor checks the inputs and repeats the preview before applying.
If the terrain or file changes, preview again. The edit list holds
4,096 entries. Each line can use up to 120 characters. An
`override X Y Z material [shape]` line preserves an explicit material
or air, even on a page whose generator already returns that value.
An edit that only reshapes an inherited block can use a `shape` line.

The shell uses `plugin-call` with `com.blockworked.voxel/capture_selection`
or `com.blockworked.voxel/plan_stamp`. Inspect the answer, then pass its
`review` object as `expected` to `plugin-apply-output` with the same
command and arguments. A preview alone writes nothing.

## Choose the cells

Pass JSON text to **capture voxel stamp**. Both corners are inclusive.
Give all coordinates in signed world cells, including the pivot and any
marks. Use integer X, Y, Z coordinates.

```json
{
  "from": [-2, 1, 0],
  "to": [0, 2, 0],
  "pivot": [-1, 1, 0],
  "clear": [[-1, 1, 0]],
  "leave": [[0, 2, 0]]
}
```

| Source | Result at the destination |
| --- | --- |
| Block | Place its state and shape override. |
| Empty cell marked `clear` | Remove the block here. |
| Other empty cell, or any cell marked `leave` | Keep what is there. |

The pivot can be empty. Mark a cell once at most. Empty the source
opening before marking it to clear. Leave out cells with entities,
scheduled ticks, water, sources, chips, embedded parts, tint or
density data. The first format accepts ordinary blocks and authored
solids. It excludes mesh models and moving assemblies.

## Preview and commit

1. Supply the captured text or a project file such as
   `assets/stamps/arch.blockstamp` to **preview stamp**. Set the
   destination pivot and the number of quarter turns from 0 through 3.
   One turn maps an offset `[x,y,z]` to `[z,y,-x]`. South turns east.
2. Choose **strict** to block the whole placement if any occupied
   cell would change. **Replace** allows ordinary replacements and
   clears. Both modes protect the extra cell data listed above.
3. Store the preview text in a variable. Use **stamp details** on
   that variable. Read `status`, `reason` or `summary` with a record
   field. The counts are `place`, `clear`, `leave`, `changed`,
   `destructive` and `conflicts`. The `writes` list includes target
   coordinates, action, state name, override and change flags.
4. Pass the variable to **outline stamp**. Frames mark proposed
   cells. A minus marks a clear, a slash marks a replacement and a
   cross marks a conflict. Unmarked cells have no outline. Empty text
   hides it. The outline has no body or collider.
5. If the status is `ready`, pass the same variable to **place
   previewed stamp**. Read the [last voxel edit receipt](voxel-edits.md).
   A successful placement adds one undo entry. A refusal or
   `no_change` adds none. Capture and preview leave history untouched.

Keep the original preview until the placement finishes. Calling preview
again in the place block would approve the new inputs without showing
them first. A changed world revision, new world generation, new
coverage epoch or missing destination page requires another preview.
The host re-reads the asset, repeats the rotation and eligibility checks,
then compares the intent and the complete plan. An asset edit only
affects future placements. Restoring the world needs the matching
block definitions, even after the stamp file is removed.

## Asset format

[arch.blockstamp](../plugins/voxel/samples/signed-dock/arch.blockstamp)
uses version 1. The file is a JSON object with these fields.

| Field | Meaning |
| --- | --- |
| `size` | Positive cell counts along X, Y and Z. |
| `pivot` | Local pivot measured from the lower corner. |
| `palette.states` | Local slot number to block name, properties and model. |
| `palette.solids` | Solid IDs, revisions and exact geometry. Box coordinates are eighths. |
| `place` | Entries with a local `at`, palette `slot` and optional stock `shape`. |
| `clear` | Local cells to empty. Unlisted cells are untouched. |

Slot numbers are local to the file. A registry can assign new numeric
IDs if the named states and solid recipes still match. An authored
solid needs a declared `facing_property` and a matching turned state.
Stock stair and ramp overrides turn with the selection. For other
stateful blocks or directional textures with no declared transform,
use zero turns.

Keep a selection within 1,024 cells, 256 cells per axis, 128 KiB of
stamp text and the [stroke limits](voxel-edits.md). An unloaded write
target cancels the entire operation. Run it on the authority.

## Generate a copy

A [structure piece](voxel-worldgen.md#selection-stamps) can use the same
file, pivot and quarter turns as a manual placement. Give each facing a
named state in the block set. A per-cell shape override works for manual
edits only. The generator refuses it before sampling. Use a structure
when empty cells must stay open. A prop can only fill space.

A saved game keeps its original generated stamps even when you edit
the source file. Manual placements still use the file you choose now.
Start a separate save slot to try a changed generator.

## Module calls

| Operation | Inputs | Output |
| --- | --- | --- |
| `capture_stamp` | `selection` as text or an object | `stamp` and its JSON text in `value`, or a refusal. |
| `preview_stamp` | `stamp`, `x`, `y`, `z`, optional `turns` and `mode` | Report with writes, destructive targets, counts, version guard and serialized `value`. |
| `stamp_info` | `preview` from the report | Rechecked details in `value`. |
| `show_stamp` | `preview`, or empty text to hide | Visual mesh effects. |
| `place_stamp` | `preview` from the report | Edit receipt, plus normal effects on acceptance. |

The preview is a short-lived check on a proposed edit. Game code
controls who may edit the world.

# Two games on one VOXEL package

Build a small shelter or work a seam of ore. Both games use plain
block definitions, world data and block scripts. They share the same
installed player and sealed VOXEL package. No game code runs inside
the plugin.

## Make fresh copies

Run from this folder with the shell beside the installed editor.
Use the matching adapter folder containing `plugin.json` and
`engine/Cargo.toml`. Keep this sample beside `stock_project.py` and
`saved_cells.py`.

```sh
export BLOCKLOOM_SHELL=/path/to/blockloom-shell
python3 setup.py /tmp/games --game builder --package /path/to/adapter
python3 setup.py /tmp/games --game quarry --package /path/to/adapter
```

Each command requests its own runtime and prints the result. Open
the new folder in the matching editor. Use a fresh name with
`--name` for another run or `--camera first` to aim in first person.
The default camera is third person. Wait for the floor to load.

Both games support WASD, Fire and Interact. The letter keys below
also offer fixed tool rays so you can compare the exact same blocks
between Play and a build. Wait for each result before the next action.
I shows the reason for the last refusal. U undoes one accepted tool
action and Y redoes it, including supplies and products. History lasts
for this run. Reopening restores the changed world.

## Builder

The two wooden supply blocks beside the path pay for separate jobs.
Interact fits a quarter board to a joist. Fire cuts a notch in a
board. The roof has a fixed pitch.

| Key | Expected result | Save check |
| --- | --- | --- |
| K | Fit the left board and use the left supply. | `floor` |
| L | The right joist still has a gap. The floor supply is gone. | `floor` |
| G | Fit the west-facing wedge and use the right supply. | `roof` |
| H | Cut one of the board's 128 occupied subcells. | `chip` |
| U | Restore the analytic quarter board. | `roof` |
| Y | Cut the same subcell. | `chip` |

Try L before K on another copy. Only one joist can use that block.
The [board](builder/assets/blocks/board.blockdef) and
[awning](builder/assets/blocks/awning.blockdef) have distinct solid IDs.
Change the socket tags or state names in [the tools](builder/tools.json)
to change which surfaces accept a placement.

## Quarry

The [graph](quarry/assets/worlds/columns.blockgen) generates the
orange and blue ore columns. Both use [one definition](quarry/assets/blocks/ore.blockdef)
with different grades. Fire drills and Interact unpacks the tray.
The cyan bit sits to the left. The tray has two dark squares on
the right, one covered by a wooden crate.

| Key | Expected result | Save check |
| --- | --- | --- |
| L | The blue vein has the wrong grade. Keep the bit. | |
| K | The second tray slot is occupied. Neither slot changes. | |
| B | Clear the crate from the tray. | `clear` |
| K | Consume the bit, cut the orange vein and put two gold bars on the tray. | `mined` |
| J | The other orange vein stays intact. There is no bit left. | `mined` |
| U | Restore the bit and the generated ore with the tray clear. | `clear` |
| Y | Repeat the whole harvest. | `mined` |

Change the grade in [the drill rule](quarry/tools.json) to switch
which vein can be mined. See [project tools and costs](../../../../docs/voxel-edits.md#project-tools-and-costs)
for the schema and the host's responsibilities.

## Compare saves

Close Play and open an export of the same project on that profile.
Look for the notch or both bars. Repeat the actions in a clean profile
for an independent comparison. Checkpoints are the game's
`com.blockworked.voxel/voxel/builder.json` and `quarry.json` files.
Use the save check from the table for the last completed step.

```sh
python3 check.py chip /path/to/builder.json
python3 check.py mined /path/to/quarry.json --compare /path/to/export/quarry.json
```

The checker compares every explicit terrain change and carved mask
with the shipped sample data. The optional second file must match
byte for byte. Use unmodified copies for these checks.

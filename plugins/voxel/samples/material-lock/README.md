# Material Lock

1. Press **V** to transfer water between the blue gauges. Press **E**
   to cut the bank on the left. An orange plug moves onto the gold
   square, clearing a channel that lets the bank soak.
   Leave the socket to the right of the orange gate clear.
   At 500 water tokens the bank yields. The gate moves right and turns
   green. The thin cyan gauge fills when the new collider is in place.
2. Press **H** to heat the bank. The red gauge fills at 1,250.
3. Look right and press **B** to pump water from the right vessel into
   the beam. Pressing B early spends nothing. Try it again when the gate
   is open and the bank is hot.
4. Once the beam tips, follow the wooden path with **W** through the
   gate to the gold marker.
5. Press **K** to save the yard. Wait for **K Saved** and a new tick
   number. On **K Retry save**, wait for motion or edits to settle and
   press **K** again. Stop Play, reopen the project and press Play. The
   water, heat, terrain and beam continue from the saved tick. Walker
   starts at the entrance. To play from the start, stop Play, choose a
   new **Shared save slot** such as `round-two` under **Finite materials**,
   then apply the edit.

Use a matching desktop shell and sealed VOXEL adapter. From the source
checkout, `just voxel-plugin` prepares the adapter under `target/plugins`.
Run the following from the repository root with a fresh output folder.

```sh
yard="$(mktemp -d)"
python3 -B plugins/voxel/samples/material-lock/setup.py "$yard" \
  --shell "$PWD/target/debug/blockloom-shell" \
  --package "$PWD/target/plugins/com.blockworked.voxel" | tee "$yard/setup.json"
project="$yard/Material Lock"
```

The script creates, saves and reopens an editable project. Add `--no-build`
to stop before building the player. Open the printed folder in the editor
and build the project runtime if needed. Press Play or run the test
**Open the lock and load the beam**. To run it headless, use the binary
from `runtime.binary` in the script output.

```sh
runtime="$(python3 -c 'import json, sys
print(json.load(sys.stdin)["runtime"]["binary"])' < "$yard/setup.json")"
"$runtime" --test "$project" --name "Open the lock and load the beam"
python3 -B plugins/voxel/samples/material-lock/check.py "$project" \
  --shell "$PWD/target/debug/blockloom-shell" --runtime "$runtime"
```

The test sweeps Walker into the closed gate, opens the valve and checks
both cells and the collider receipt. It tries to load the beam before the
channel opens, while the bank is cold and during the phase change. It
casts a short ray at the tip before and after loading, checks cooling,
the source store and water totals, reapplies the cut receipt and repeats
the load to check neither duplicates effects, then sweeps Walker through
the opening.

### Check editor Play

On Linux, use the linked project above, Xvfb, xdotool, AT-SPI and
Python's D-Bus and Pillow packages. This test plays a copy in a clean
profile. It uses F5 and the game's V, E, H, B and K keys across two
editor launches. It checks the four saves against a rational replay.
The original project keeps its own save slot.

```sh
python3 -B blockloom-gpui/tests/material_lock.py target/debug/blockloom \
  --project "$project" --out "$yard/editor-test"
```

### Check a Linux build

Use **Build** in the editor or run these commands after creating the
project above. Keep the shell, editor and runtime at the same revision.
The game executable needs the adjacent `game` folder.

```sh
printf 'open-project path="%s"\nbuild-game path="%s"\nclose-project\n' \
  "$project" "$yard/export" | target/debug/blockloom-shell --no-state
exe="$yard/export/Material Lock (Linux x64)/Material Lock"
python3 -B scripts/smoke-material-lock.py "$exe" "$yard/process-test" --adapter 'RTX 5080'
cargo run --locked --release -p blockloom-core --example material_bench -- \
  inspect "$yard/process-test"/*.world
```

For another GPU, change the adapter name. The display check needs a
desktop player with GPU timestamps, KWin, Xwayland, python-xlib,
ImageMagick and Tesseract with English text data.

This uses a new save folder and a private display. It saves the open
channel, heats the bank without saving again and kills only that test
process. A second process must find the cold, wet bank. It rejects an
early load, heats, tips the beam and saves during motion. A third process
checks the same load receipt and the landed beam before walking Walker
through the opening. The test reads the completion caption from a screen
capture. Keep the four world files, process logs, profile reports and
screenshots together. This checks an interruption after a completed
write. It does not test loss of power during a disk write.

To check the four copies again, run
`python3 -B scripts/material_lock_oracle.py "$yard/process-test"`.
It uses rational arithmetic and the recorded command times from the
first open-channel save onward. It checks the inventories, load receipt,
topology and transition history at the observed ticks. It also tests
four wrong readings, including one drop moved to the wrong tank with
no change in the total. Terrain movement before the first save is
covered by the playmode test.

For first-load diagnostics on Linux, run ten pairs from one cold save.
Each pair uses a private copy of the player with alternating executable
cache hints. Keep the output outside the export on the same disk.
The summary checks each timing record against its process report and
replays the actual saves. These are ranges over ten loads per condition.

```sh
python3 -B scripts/smoke-material-lock.py "$exe" "$yard/loads" \
  --adapter 'RTX 5080' --stage-pairs 10
python3 -B scripts/summarize-materials.py transfers "$yard/loads"
```

To test a player upgrade, build another export from the same project.
Use a new output folder and the original `cold-data` directory. The
script copies the real save and journal, skips the first interrupted
session and exercises the new player through landing and the goal.

```sh
python3 -B scripts/smoke-material-lock.py "$updated_exe" "$yard/upgrade" \
  --adapter 'RTX 5080' --resume-cold "$yard/loads/cold-data" --stage-pairs 10
cmp "$yard/loads/cold.world" "$yard/upgrade/cold.world"
python3 -B scripts/summarize-materials.py transfers "$yard/upgrade"
```

`check.py` also checks 20 broken versions in temporary folders. It syncs
each copy offline. Every change must fail at its own milestone. A missing
inlet must fail admission. A pump enabled before the gate opens, a pump
connected to the left vessel and extra starting water must fail stock or
gate checks. A switched-off pump, too little ballast or an extra support
must keep the beam level.

Edit Walker's blocks and the Living world settings to change the puzzle.
The two main links move up to 120 water tokens each per 50 ms interval.
Each vessel holds up to 10,000 tokens, the bank holds 2,000 and the
apron holds 1,500. The total stays at 10,000. At 500 tokens the wet
bank supports 200 units of lintel load plus its water. Wet strength
falls to 650 so the load exceeds it. This triggers a supported,
equal-density terrain change from
`(-1,1,6)` to `(0,1,6)`. The [terrain receipt](../../../../docs/voxel-edits.md)
stays in a text variable for this session. Both `cut` and `spill` start
at 1. The [terrain sites](../../../../docs/architecture/materials.md#terrain-sites)
on `apron` and `bank` require the excavated plug and the wet gate in
their respective sockets. The valve checks run every interval. Moving
either cube back closes that valve. Once the collider is installed
the spillway can move up to 12 tokens per interval while the bank is
overloaded. Loading needs the installed change and both wet and hot flags.

H supplies 50 energy tokens per interval from an external heater.
The bank absorbs 250 latent tokens above 1,000 before it becomes hot.
The gauge reads stored energy. Loading cuts the heater and the bath
removes up to 25 tokens per interval until empty.

The cistern starts empty. B transfers 3,200 drops, each weighing
10,000 grams, to the beam at zero inlet speed. On a level beam this
moves the center of mass from z = 12 m to 14 1/3 m, past the support edge
at 13 m. The ground stores retain 6,800 drops. The beam reports the mass
of the same 3,200 drops counted by the cistern. The
[shared save](../../../../docs/architecture/materials.md#shared-saves)
stores the water with the installed geometry. A reload checks the
current sites and the existing tank before resuming the puzzle.

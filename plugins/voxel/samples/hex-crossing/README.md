# Hex crossing

Guide the orange courier around the ridge to the flag. A turn buys up to
three points of movement. A larger diamond costs more to enter. Green
tiles are one point away, blue tiles cost two or three and gray tiles are
out of range. An orange trail shows the exact route before you commit.

The water, shore and rock column use ordinary cubic VOXEL terrain. The
stones are instances of one model. The project script owns movement on
one horizontal plane. Use this example for a finite board game. For a
solid six-sided block with collision and normal digging, use a
[convex post](../../../../docs/voxel-roadmap.md#convex-posts).

## Create a fresh project

Use Python 3, the installed shell and its matching sealed VOXEL package.
The editor needs its Rust script tools and a system linker. Run from
this folder with a new name or an empty parent directory.

```sh
python3 setup.py /tmp/my-tests --shell /path/to/blockloom-shell --package /path/to/adapter
```

Open the printed folder in the matching editor. The Courier actor has
one editable Rust script assembled from [board.rs](board.rs), the
authored transform and [play.rs](play.rs). The generator copies the
unoccupied props while its new scene is closed, then reopens and saves
the project. It refuses to replace an existing project.

## Play and edit

Click a tile or drag across several to preview a route. Release and
press Space to take it. The orange barrier blocks one edge. The high
stone column occupies a permanent hole. The purple ridge blocks
crossings in both directions.

| Action | Keyboard | Gamepad |
| --- | --- | --- |
| Select west or east | A or D | D-pad left or right |
| Select northwest or northeast | W or E | Left or right shoulder |
| Select southwest or southeast | Z or X | Left or right trigger |
| Confirm | Space | South |
| Cycle entry cost from one to three | P | East |
| Cut a tile | T | Right stick press |
| Restore the first cut in coordinate order | U | Left stick press |
| Open or close the barrier | G | West |
| Open or close help | H | North |

Try E and Space. The first move costs one. Select the next tile with D,
cut it with T, then press Space. The old route must fail. Restore it
with U and press P to put its price back at two. Toggle the gate twice
with G. Space still cannot spend the old offer. Press A to return the
cursor to the courier.

Stop Play, build a desktop game and launch it under the same save
profile. On reopening, the cursor starts on the courier. Try
`D D Space`, `D D Space`, `E E Space`, `E Space`. You should reach the
flag with ten points spent. Reopen in the editor to check the same
total. To check the project and a matching desktop build, run

```sh
python3 ../signed-dock/check_export.py "$project" "$build_directory" --player "$installed_player"
```

## Rules and save checks

The radius-four board has 61 axial addresses including one fixed hole.
The inverse transform accounts for scale and rotation. The nearest
center wins before the game checks the mask. Ties within 0.00001 in
squared radius units go to the smaller signed coordinate pair. A
blocked or missing winner gives no pick. Input over the column and
input captured by help cannot choose a tile.

The range search orders paths by price, then by their complete coordinate
sequence. Every accepted edit and move increments the board revision.
A move records the revision, cost and every traversed tile. Replay checks
each edge and its price before moving the courier. It never substitutes
a new path to an old destination. The Courier actor saves up to 256
operations in its `Crossing` variable under `crossing/1`. An invalid
journal stops play without replacing the save.

Run the graph, projection and replay tests from the workspace root.
The optional native controller check needs an exported game, an empty
data directory and the runtime built with the matching VOXEL source.

```sh
cargo test --locked -p blockloom-voxel --test hex_board
BLOCKLOOM_DATA_DIR="$(mktemp -d)" BLOCKLOOM_CROSSING_GAME="$build_directory/game" \
  cargo test --locked -p blockloom-runtime --lib -- --ignored exported_crossing_accepts_one_move_per_pad_press
```

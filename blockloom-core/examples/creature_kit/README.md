# Creature kit

Start in [Studio](STUDIO.md) to make an editable family. The
[automation guide](RUNS.md) covers the layered keywing and crawler.
See the [latest measurements](RESULTS.md) and [the 515 trial](interop/README.md).

## Original controls and batch commands

These controls stay available as simpler fallbacks. Use the matching
player from this branch.

```sh
just prepare-patched-deps
cargo build --locked -p blockloom-core --example creature_kit
kit=target/debug/examples/creature_kit
PLAYER=target/debug/blockloom-runtime
work=$(mktemp -d)
```

## Primitive scarlet keywing

Start with an authored profile. No seed means no random choices. The bird
closes its jaws around a handle and pulls a key through a gate. Hold Space
through the first 1.2 seconds to suppress detection. It comes back empty.
The crest rises and changes colour during a call. The receiver listens to
the broadcast. There is no sound file.

```sh
"$kit" bird smooth "$work/reference"
"$kit" bird cubic "$work/grid" span=7 bill=11 badge=twin
"$kit" bird paper "$work/card"
"$PLAYER" --play "$work/reference/game.pack"
"$kit" bird smooth "$work/choice" 1 from="$work/reference/recipe.json" badge=lock only=span,bill,cadence
"$kit" compare "$work/reference" "$work/choice"
"$PLAYER" --test "$work/choice/game.pack"
"$kit" undo "$work/choice" "$work/previous"
"$kit" bird smooth "$work/narrow" blocked
```

The final command deliberately fails. Read rejected.txt. Seed 1 works in
all three profiles. Seed 4 has a load too large for the normal port.
Append `far` for the distant camera. Use `bird voxel` to see the native
assembly limitation. Cubic is the kit's own solid lattice profile rendered
and collided with stock boxes. It does not install or emulate VOXEL.

The profile names map to independent charts. Smooth uses spheres with
a rectangular grip and optional bar. Cubic uses filled rectangular runs of
eighth-metre cells in each part's local frame. Paper uses 2D circles,
ribbons, a bib and layered tail with 2D colliders. The hinge samples a
rotated centreline into fixed-size pieces. Their interpolated centres move
linearly between keys. The common grip uses eighth-metres in 3D and 12.5
pixels per unit on paper. A load of 5 spans five units.

| Field | Allowed values |
| --- | --- |
| span | 5 to 9 |
| bill | 9 to 13 |
| cadence | 15 to 35 tenths of a flap per second at full effort |
| badge | sun, bar, twin |
| load | 4 to 9 |

Pass `field=value` to set and protect a trait, `field=lock` to pin its current
value and `field=unlock` to release it. A seed changes unlocked traits in
`only=` or all unlocked traits if omitted. The JSON is editable. Work from
a copy, keeping the previous recipe and project intact.

## Reviewing a revision

Use new folders. The kit prints a digest covering recipe, bindings, base
and game. After reviewing that preview, substitute its actual digest below.
The choice to reject is separate from the choice to accept.

```sh
"$kit" accept "$work/choice" DIGEST "$work/accepted"
project="$work/accepted/Scarlet keywing"
"$PLAYER" --test "$project"
"$kit" reimport "$project" "$work/reloaded"
"$kit" export "$project" "$PLAYER" "$work/export"
"$kit" reject "$work/previous"
```

Open project.blockloom. Parts have Place, Look, Rigidbody, Collider and
ordinary blocks. Adjust a trajectory by editing its local X/Y/Z lists.
The lists are baked at 60 Hz. Keep the same number of keys for linked
parts. The Key actor alone sets and clears its parent. Its lists are test
expectations and do not move it. Changing an accepted scene does not update
the source recipe. Reimport reads that scene without rerolling. Direct
shape or behavior edits need a new clearance and gameplay review.

Acceptance stages a new project, reloads and checks the scene and physics,
rechecks the draft and its direct source, then renames the complete project
inside a freshly reserved parent. It never updates a project in place.
Use trusted local files. Review hashes are change detectors, not signatures.
Undo copies the preceding unchanged kit draft or saved project into a new
draft. Keep the original paths for undo, including the absolute source
path in base.json. Opening a saved project and running the pack require no
history files. An older game still reads its original baked actors.

## Checks

```sh
cargo test --locked -p blockloom-core --example creature_kit --test golden
cargo test --locked -p blockloom-core --lib creature_motion
"$kit" bird sweep 12 "$PLAYER" > "$work/key.csv"
python3 -B blockloom-core/examples/creature_kit/qualify.py "$kit" "$PLAYER" "$work/checks" --export
```

Use Python 3 with NumPy. The harness includes expected failures. Check
the exit status. For a fresh clearance check on an open-route preview
or export, run the auditor before accepting it. Then run the native test.
The auditor assumes the example movement blocks and stage conventions.
It cannot certify rewritten scripts.

```sh
examples=blockloom-core/examples/creature_kit
python3 "$examples/audit.py" "$work/choice/game.pack"
"$PLAYER" --test "$work/choice/game.pack"
python3 "$examples/scene_probe.py" "$work/reference/game.pack" "$work/glb"
for stage in single first second; do
    "$PLAYER" --play "$work/glb/$stage.pack"
done
```

The GLB controls test the stock loader, separate from the kit. To check
the call, record the first eight seconds of each seed 1 Play window at
960 by 720 and 30 fps with and without the `far` argument. Pass the
recordings to `python3 "$examples/check_cue.py" FILE...` with ffmpeg
installed. The mask assumes the original stage, colours and camera.

[Evidence and scope](EVIDENCE.md) explains the measured costs, test matrix
and unsupported operations.

## Tide pools

Run from the repository root. Use new directories for every review and save.
The authoring tool works offline. The emitted projects need only the normal
native player. Use the path to your matching runtime for PLAYER.

```sh
just prepare-patched-deps
cargo build --locked -p blockloom-core --example creature_kit
kit=target/debug/examples/creature_kit
PLAYER=target/debug/blockloom-runtime
"$kit" review /tmp/controls
"$PLAYER" --play /tmp/controls/game.pack
"$kit" review /tmp/new-pair 2
"$kit" review /tmp/edited 2 /tmp/controls/recipe.json crawler.mark=lock wader.lift=350
"$kit" review /tmp/bad - - wader.lift=40
"$kit" dam /tmp/closed
"$PLAYER" --test /tmp/closed/game.pack
"$kit" sweep 24 "$PLAYER" > tide.csv
cargo test --locked -p blockloom-core --example creature_kit
```

Both creatures walk automatically. Hold Space to pause and Left to walk
backward. In the dam scene they stop at their last safe pose. Press G to
lower the barriers. Its automated test leaves them closed.

With no seed you get the hand-built controls. Use `-` instead of a seed
to keep all authored values, or instead of a source file to start from
the controls. Edit the JSON or pass `family.trait=value` to pin an edit,
`=lock` to protect the current value and `=unlock` to allow a new draw.
Traits are hip height, width, length and lift in mm (`hip`, `width`,
`length`, `lift`), `period` in 60 Hz ticks, and `mark` (bars, pearl or
ladder). Invalid routes leave the recipe and rejected.txt in the draft.
Read the first unsafe tick and part per creature, adjust the recipe and
review to another directory. A review never replaces existing art.

After inspecting the preview run the printed `accept DRAFT DIGEST NEW_FOLDER`
with the kit executable. Open the resulting project file in Studio. The
actor parts and local X/Y/Z lists remain editable even without the recipe.
For another proposal, use the saved recipe as input. Edits made directly
to the project stay in that project. They are never inferred from a seed.
The draft hash identifies the exact reviewed bytes. Only use trusted local drafts.

Each sweep row includes a pair draw and one rig bake in generation time,
then the clearance check, then a separate native Play verdict. Rejected
walks are never launched. The four-second to eight-second routes have a
flat fixed floor, no turning, and no moving support. The stage test checks
the union bounds of each piece over every tick, requires continuous planted
support and uses a 1 mm obstacle margin with 0.01 mm floor tolerance.
Movement is authored kinematic playback, with per-tick transform checks
in test mode. There is no general runtime path planner.

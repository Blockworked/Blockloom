# Tide pools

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
"$kit" review /tmp/edited 2 /tmp/controls/recipe.json crawler.mark=lock wader.lift=300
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

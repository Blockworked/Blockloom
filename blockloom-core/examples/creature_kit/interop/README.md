# A painted foot in a living body

[Marsh shoe](marsh-shoe) is an accepted 530 project made in Studio.
It contains one centred 140 mm Support called `part/1`. Its locked cream
diamond, scale texture, editor sections, original source, GLB and pinned
edition are all here. Open a copy in Studio. The hidden template in
the 515 trial contributes only its visual. The physics body, growth,
remains, movement and two saves all belong to 515.

Watch [authoring](../evidence/studio/marsh-shoe.mp4),
[Play after reopening](../evidence/studio/marsh-shoe-play.mp4) and
[the part falling, returning and walking](../evidence/studio/mossback.mp4).
These are silent desktop recordings. The third clip shows a new 515
run. The separate native test exercises save and reload.

## Reproduction

Use a copy of the 530 worktree's prepared dependencies and a local Git
object for artificial-life `21e74c0489ae349b865fbc575c2499c6dfd17c34`.
Run from the 530 root. The staging script reads a local archive. It does
not change a checkout, install a plugin, merge, or run a generator.

```sh
src="$PWD/blockloom-core/examples/creature_kit/interop"
work="$(mktemp -d)"
python3 "$src/stage.py" /path/to/repo-containing-515 "$work/consumer"
export BLOCKLOOM_KIT_FOOT="$src/marsh-shoe"
export CARGO_TARGET_DIR="$work/consumer/target"
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
(
  cd "$work/consumer" || exit
  cargo test --locked --jobs 1 -p blockloom-runtime --lib --no-default-features \
    --features plugins,multiplayer marked_530_foot_returns_and_contributes_after_reload -- --nocapture
  cargo build --locked --jobs 1 -p blockloom-core --example view_515
  cargo build --locked --jobs 1 -p blockloom-runtime --bin blockloom-runtime \
    --no-default-features --features plugins,multiplayer
  just prune-target
)
bin="$CARGO_TARGET_DIR/debug"
python3 "$src/clip.py" "$bin/examples/view_515" "$work/shot"
python3 -B blockloom-gpui/tests/creature_shot.py "$bin/blockloom-runtime" \
  --pack "$work/shot/game.pack" --mode refit --seconds 17 --out "$work/shot"
```

The recording helper needs the same isolated X11 environment as the
Studio tests. For an interactive run use
`"$bin/blockloom-runtime" --play "$work/shot/game.pack"`. Press E once
after the models appear. The family keeps its existing mend and rot
rules. The camera watches the near leg. An ordinary rest then wander
sequence keeps the animal in frame until it has had time to regrow.
This is a 515 pack. Use its own player.

## What ran

The test run used a temporary source copy of the 515 base
`30e533cab6dd0d7c0aa77de5900981b50cc59774` with the changed core, runtime
and protocol files from the 515 revision above. The files were checked
against their Git blob IDs. The only new code in that copy was the
test include, the test file and the scene example. The reproduction
script instead takes the full pinned object when it is locally available.

| Check | Result |
| --- | --- |
| Attached at `leg.0l/foot.0` | Part 7, revision 1, speed trait 1140 |
| Hurt the leg and save | Foot absent, revision 2, speed 970 |
| Load the save into a new app | Still absent with the same revision and speed |
| Mend, salvage and mend in the living world | Part 21, revision 4, speed 1140 |
| Save, start another app, load and move for 12 s | Same foot, 5.945 m of horizontal travel and 0.640 m of motion relative to the root |
| Marked slot | One visible actor for the path while present, one intact hold, one sound individual |
| Repeated with the committed fixture without editor caches | Same values and outcome |

The test verifies the edition SHA-256, the model hash and embedded PNG,
the actor's actual visual, role and bounds, and the living slot's plan
size. The speed change includes the removed leg. The foot has an intact
joint and moves relative to the root after reload. Neither number alone
establishes how much propulsive force this one foot supplied.

| Artifact used | SHA-256 |
| --- | --- |
| 515 runtime test executable | `ee34097c80870ced332bdc9280dc21c21b47ee48ee8595d3560844a781c9cf03` |
| 515 player | `3e47fc198cd8657a6e6246ba17daa8ac49b836d01405627384a614f710f99d19` |
| 515 scene example | `59237e3680b8801ef4dbd474690076d0f2af06cc46f24355e6552b6138164196` |
| Studio-made GLB | `a6ea6efa6f271fbfc78ef1ec655aad5ef38e17b81c06917aa4e3ee19f81d9700` |

See [the integration notes](../../../../docs/creature-515-handoff.md)
for the version, body and UI boundaries. [The wardrobe](../../../src/creature/wardrobe.rs) for the agreed
seam is described in [Wearing a kit look](../../../../docs/creature-wearing.md). The
fixture predates it and uses the available fixed-size look hook. Per-individual edition selection, automatic
gene-to-look binding, live size changes and remote guest replay remain
integration work.

# Reproducing the Studio and player checks

Run from this checkout's root. These are development builds for Linux
x64. The [Studio guide](STUDIO.md) is the no-code workflow. Use a new
output directory for each experiment.

## Build and open

```sh
just prepare-patched-deps
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
cargo build --locked --jobs 1 -p blockloom-runtime --bin blockloom-runtime --no-default-features --features plugins,multiplayer
cargo build --locked --jobs 1 -p blockloom --bin blockloom
cargo build --locked --jobs 1 -p blockloom-core --example creature_kit
bin="$PWD/target/debug"
studio="$bin/blockloom"
player="$bin/blockloom-runtime"
kit="$bin/examples/creature_kit"
src="$PWD/blockloom-core/examples/creature_kit"
ui="$PWD/blockloom-gpui/tests"
work=$(mktemp -d)
"$studio"
```

In Studio choose **Creature kit** on the Projects screen. See
[the Bellroot recording](evidence/studio/bellroot.mp4). To try one
of the prepared wildlife projects, open its `project.blockloom` in
Studio and use F5. The [eight-project archive](Studio%20projects.zip)
contains just the editable data. Extract it first.

## Produce the example projects

The books contain the authored art. Leaving out the seed preserves the
hand-built control. Use `play` to produce an editable habitat. Inspect the
pack before using its printed token. Keep the artist's current project
open until ready to try a new copy.

```sh
"$kit" wildlife "$src/books/keywing-smooth.json" "$work/cliff" play
"$player" --play "$work/cliff/game.pack"
"$player" --test "$work/cliff/game.pack" --project-dir "$work/cliff" --ticks 1000
"$kit" accept "$work/cliff" DIGEST "$work/approved"
"$studio" --project "$work/approved/Keywing cliff"
"$kit" wildlife "$src/books/keywing-grid.json" "$work/grid" play
"$kit" wildlife "$src/books/keywing-paper.json" "$work/paper" play
"$kit" wildlife "$src/books/crawler.json" "$work/reef" play
"$kit" wildlife "$src/books/keywing-smooth.json" "$work/draw" play 25
"$kit" wildlife "$src/books/keywing-smooth.json" "$work/primitive" play control
"$kit" family "$src/books/bellroot.json" "$work/bellroot"
"$kit" review "$work/pair" 2
"$kit" dam "$work/dam"
```

Replace `DIGEST` with the printed value for the exact preview. Use
`--project-dir` for the shipped test pack so mesh collision and files
resolve. Admitted previews include the stock collision cook when needed.
Use `reimport PROJECT NEW_DRAFT` to read back the active saved scene.
Use `export PROJECT PLAYER NEW_DIR` to make a desktop build. A template
with a single approved visual uses `template SOURCE NEW_DRAFT`.
See [the living part trial](interop/README.md) for a separate 515 build.

`control` uses the original primitives. `bare` removes scenic artwork
and the field guide. The painted benchmark tests the same collision
parts without that scenery. `far` uses a more distant game camera.
`still`, `portrait`, `signal`, `ink`, `orbit` and `lod` are presentation
copies. The last two are 3D only. They have no gameplay verdict. Do
not accept a presentation copy as a playable family.

These deliberately fail. The first object exceeds its opening even
though the jaw fits. The second toes hit the reef. The third requests
a missing provider operation.

```sh
"$kit" wildlife "$src/books/keywing-smooth.json" "$work/blocked" play blocked
"$kit" review "$work/dragging" - - wader.lift=40
"$kit" bird voxel "$work/unsupported"
```

## Native checks and independent sweeps

The Python checks use NumPy and Pillow. Keep per-project data separate
from the normal Studio profile.

```sh
export BLOCKLOOM_DATA_DIR="$work/data" PYTHONDONTWRITEBYTECODE=1 OPENBLAS_NUM_THREADS=1
export BLOCKLOOM_KIT_PLAYER="$player"
cargo test --locked --jobs 1 -p blockloom-core --lib creature
cargo test --locked --jobs 1 -p blockloom-core --test creature_parts --example creature_kit -- --include-ignored
cargo test --locked --jobs 1 -p blockloom-app --test creature_review --test layout
cargo test --locked --jobs 1 -p blockloom -p blockloom-hub
python3 -B "$src/check_samples.py" "$kit" "$player"
python3 -B "$src/studio_sweep.py" "$kit" "$player" "$src/books/bellroot.json" "$work/encounters.csv" --replay
python3 -B "$src/wildlife_sweep.py" "$kit" "$player" "$work/wildlife.csv" --replay
python3 -B "$src/qualify.py" "$kit" "$player" "$work/legacy" --export
python3 -B "$src/audit_surface.py" "$work/cliff"
```

The first sweep freezes even the rejected graphs and paths for the
second checker. The wildlife sweep checks actual files, vertices, ink,
motion samples and cargo separately. Rejections before a mesh exists
cannot be counted as independently checked meshes. Repeat the native
sweeps in fresh processes, writing to different output files. Compare
the normalized rows with the first runs. To reproduce the marking
experiment run only the two graph actions on both stored drafts.

```sh
python3 -B "$src/studio_sweep.py" "$kit" "$player" "$src/books/bellroot.json" "$work/second.csv"
python3 -B "$src/compare_runs.py" "$work/encounters.csv" "$work/second.csv"
python3 -B "$src/wildlife_sweep.py" "$kit" "$player" "$work/painted-second.csv"
python3 -B "$src/compare_runs.py" "$work/wildlife.csv" "$work/painted-second.csv"
for lock in unlocked protected
do
  python3 -B "$src/studio_sweep.py" "$kit" "$player" "$src/evidence/studio/$lock.json" "$work/$lock.csv" --form Lift --form Store
done
```

## Stock VOXEL boundary

The normal Studio and example builds above require no voxel library.
For the optional checks supply the trusted library from this checkout.
The last command should exit with 1. A positive result there requires
review of the provider contract.

```sh
cargo build --locked --jobs 1 -p blockloom-voxel --lib
cargo build --locked --jobs 1 -p blockloom-app --example creature_provider
probe="$bin/examples/creature_provider"
voxel="$bin/libblockloom_voxel.so"
"$probe" "$voxel"
"$probe" "$voxel" --cells "$work/grid/cells.json"
cargo test --locked --jobs 1 -p blockloom-runtime --lib --no-default-features --features plugins,multiplayer carved_grip_lifts_one_payload -- --nocapture
"$probe" "$voxel" --require-actor
```

## Real windows, videos and frame profiles

These scripts launch their own Xvfb, authenticated X11 connection,
temporary home and accessibility bus on Linux. They use Python with
dbus, PyGObject with GTK 3, NumPy and Pillow, plus Xvfb, xdotool, dbus-run-session, AT-SPI,
Tesseract and FFmpeg with x11grab, drawtext and libx264. Put the X11
tools on PATH. Do not point them at a personal data directory.
The labels in the videos report changes of playback speed. Capture
is separate from performance profiling.

```sh
python3 -B "$ui/creature_kit.py" "$studio" --out "$work/studio"
python3 -B "$ui/creature_surfaces.py" "$studio" --project "$work/studio/created" --out "$work/paint"
python3 -B "$ui/creature_action.py" "$studio" --project "$work/paint/copy" --out "$work/store"
python3 -B "$ui/creature_template.py" "$studio" --out "$work/template"
python3 -B "$ui/creature_surfaces.py" "$studio" --project "$work/approved/Keywing cliff" --out "$work/wings"
python3 -B "$ui/creature_package.py" "$kit" "$player" "$work/paint/copy" "$work/boots" --bellroot
python3 -B "$ui/creature_package.py" "$kit" "$player" "$work/store/copy" "$work/boots-store" --bellroot
python3 -B "$ui/creature_package.py" "$kit" "$player" "$work/wings/copy" "$work/ship-wing"
BLOCKLOOM_TEST_PLAY=1 python3 -B "$ui/room_layout.py" "$studio" --out "$work/ordinary"
python3 -B "$ui/creature_gallery.py" "$kit" "$player" "$work/gallery" --sets stills motion distance seeds
python3 -B "$ui/creature_gallery.py" "$kit" "$player" "$work/gallery" --sets timing --repeat 3
python3 -B "$src/screen_audit.py" "$work/gallery"
python3 -B "$ui/creature_gallery.py" "$kit" "$player" "$work/stills" --sets stills seeds
python3 -B "$src/screen_audit.py" "$work/gallery" --compare-stills "$work/stills"
mkdir "$work/reel"
python3 -B "$ui/creature_reel.py" studio "$work/studio" "$work/reel/bellroot.mp4"
python3 -B "$ui/creature_reel.py" surface "$work/wings" "$work/reel/keywing-edit.mp4"
python3 -B "$ui/creature_reel.py" surface "$work/paint" "$work/reel/bellroot-edit.mp4"
python3 -B "$ui/creature_reel.py" surface "$work/store" "$work/reel/bellroot-store.mp4"
python3 -B "$ui/creature_shot.py" "$player" --pack "$work/pair/game.pack" --out "$work/pair-view" --mode movie --seconds 12
python3 -B "$ui/creature_reel.py" walk "$work/pair-view" "$work/reel/tide-pools.mp4"
python3 -B "$ui/creature_reel.py" gallery "$work/gallery" "$work/reel"
```

The comparison checks a separate set of 31 static player captures. To
repeat just the grid scope, pass `--forms keywing-grid` to both
gallery runs in separate directories. Use `--form keywing-grid` with
the wildlife sweep for just those 18 rows. The stock two-scene GLB
probe uses the original simple rig as a scene container.

```sh
"$kit" bird smooth "$work/single-body"
python3 -B "$src/scene_probe.py" "$work/single-body/game.pack" "$work/probe"
for name in single first second
do
  python3 -B "$ui/creature_shot.py" "$player" --pack "$work/probe/$name.pack" --out "$work/view-$name"
done
```

For the other profiles, repeat acceptance and the surface and package
checks with Keywing grid, Keywing paper and Reef crawler. A fresh
blank graph has its own family UUID, so its draws can differ from the
recorded one. Use the saved recipe for exact seed comparisons.

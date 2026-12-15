# Blockloom GPUI preview

From the Blockloom checkout, run the preview in its own Cargo workspace.

```sh
cd blockloom-gpui
cargo run --locked
# Or open a project folder directly
cargo run --locked -- /path/to/project
cargo test --locked
```

This workspace pins Rust 1.100 and standalone GPUI. The Qt workspace and
its Blockstitch revision are unchanged. The backend and the canvas exchange
JSON, so the two revisions of Blockstitch do not share Rust types.

The preview uses the real project library and saves edits immediately.
Use a disposable copy for testing. Set BLOCKLOOM_DATA_DIR to a temporary
directory to isolate the library. Close the project in Qt before opening it.

Select an actor, search for blocks, then drag one onto the canvas, a stack
or a value slot. Drag a block back to the palette to remove it. Undo and
redo apply to these edits. Right-click a block to duplicate, delete, cut,
copy or annotate it. Paste on the canvas of any actor in the same project.
Closing the project clears the block clipboard.

Run `node export-palette.mjs` after changing the Qt block groups, defaults
or sensing labels in `Blocks.qml`. Commit the refreshed `src/palette.json`.
The Rust vocabulary supplies instruction fields and 3D restrictions.
The preview omits plugin blocks and data creation dialogs.

Full menus, inspectors, custom pickers and the embedded
Game view are still pending. See the [Game view study](../docs/architecture/gpui-game-view.md)
for the rendering experiments.

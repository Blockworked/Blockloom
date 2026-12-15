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

The first editor supports actor selection and creation, strand dragging,
value edits, undo, redo and save. Labels come from the Rust vocabulary.
Palette insertion, full menus, inspectors, custom pickers and the embedded
Game view are still pending. See the [Game view study](../docs/architecture/gpui-game-view.md)
for the rendering experiments.

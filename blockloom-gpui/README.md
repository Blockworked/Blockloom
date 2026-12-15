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

## Game view on Linux

Run `./run-game.sh` from this directory to build the matching debug runtime
and editor. The script links the runtime beside the preview executable.
Use `./run-game.sh --build-only` to stage both without opening a window.
It leaves the system installation alone. Use an absolute project path if
passing one on the command line.

Choose Game to open the current scene. Play runs the scripts. Click the
picture to give it keyboard focus. Pause, step, resume or stop from the
toolbar. Close game ends the runtime and returns to the block editor.

On Wayland, the compositor displays Bevy's shared Vulkan buffers in the
Game view. The view fits the 960 x 720 picture to the available space.
When a game requests pointer lock, press Escape to release it and click
the picture to capture it again. In the 3D editor, hold the right mouse
button to look around. Switching windows releases capture.

X11 and systems without compatible buffers use the MJPEG stream at up
to 15 fps. Set `BLOCKLOOM_GPUI_MJPEG=1` to force this path. Wayland
pointer capture also works with this stream. X11 pointer capture and
touch remain open. See the [Game view study](../docs/architecture/gpui-game-view.md).

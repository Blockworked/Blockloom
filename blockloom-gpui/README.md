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

The preview uses the real project library. It saves after 1.5 seconds of
inactivity and flushes pending edits when you close the project or quit.
Use a disposable copy for testing. Set BLOCKLOOM_DATA_DIR to a temporary
directory to isolate the library. Close the project in Qt before opening it.

In Projects, create a game from a template, import a folder, or locate
a missing project. Press Ctrl+F (Cmd+F on macOS) to search. Use the arrow
keys to select a match, Enter to open it, and Escape to clear the search.

Drag the right edge of the actor tree or block palette to resize it.
Double-click the edge to restore the default width. Hover over a clipped
block to see it immediately over the canvas. Its + and × buttons work
across the edge. The rest of the preview leaves the canvas clickable.

Use Actors to hide or show the tree. Search by name or component to find
actors inside collapsed branches. Drag onto the middle of a row to nest an
actor, onto an edge to reorder it, or into empty space to return it to the
top level. Right-click an actor to rename, duplicate, hide, show or
delete it, move it to the top level or save it as a prefab.
Expand the inspector to edit its transform, visibility and 2D draw layer.

Select an actor, search for blocks, then drag one onto the canvas, a stack
or a value slot. Drag a block back to the palette to remove it. Undo and
redo apply to these edits. Right-click a block to duplicate, delete, cut,
copy or annotate it. Paste on the canvas of any actor in the same project.
Closing the project clears the block clipboard. Use Make a Block in
My blocks to define a custom block. Its optional inputs can be set in
the palette before a drag or edited on the canvas afterward.

In Data, make a variable, list or dictionary for the current actor or
share it with every actor. Use the checkboxes to show collection cards.
The editor reads your saved keyboard shortcuts for undo, redo, save,
close project, Game, Code, play, stop and step.

Run `node export-palette.mjs` after changing the Qt block groups, defaults
or sensing labels in `Blocks.qml`. Commit the refreshed `src/palette.json`.
The Rust vocabulary supplies instruction fields and 3D restrictions.
Built-in reporter verbs keep their palette labels on the canvas. Plugin
blocks are still missing.

## Game view on Linux

Run `./run-game.sh` from this directory to build the matching debug runtime
and editor. The script links the runtime beside the preview executable.
Use `./run-game.sh --build-only` to stage both without opening a window.
It leaves the system installation alone. Use an absolute project path if
passing one on the command line.

Choose Game to open the current scene. Play (F5) starts the scripts
directly from Code or Game. Click the picture to give it keyboard focus.
Pause, step, resume or stop from the
toolbar. Close game ends the runtime and returns to the block editor.

Open Run log (Ctrl + backtick) in either view. Filter by type or search
by actor or message. Click a line to read or copy the full message.
Pause log freezes the display while the game continues. Resume log
shows the latest output. Run tests (Ctrl+F5) opens the log and runs
the project's tests.

On Wayland and X11, the Game view fits Bevy's shared Vulkan buffers to
the available space. The picture stays at 960 x 720 as you resize the
window. On Wayland the compositor scales it. On X11 an input-transparent
child window draws it with EGL and OpenGL ES. Clicks, drags and scrolling
go to the same GPUI controls on both systems.

When a game locks the mouse, press Escape to release it. Click the
picture to capture it again. Switching windows also releases capture.
In the 3D editor, hold the right mouse button to look around. On X11,
movement follows the desktop pointer speed and acceleration. Touch
input is still missing.

If the runtime disconnects before the first frame, the view tries a
fresh GPU connection once. Systems without compatible buffers use
the MJPEG stream at up to 15 fps.
Set `BLOCKLOOM_GPUI_MJPEG=1` to force this path. Pointer capture also
works with this stream on Wayland and X11. See the
[Game view study](../docs/architecture/gpui-game-view.md).

After staging the debug binaries, run `tests/game_view.sh wayland` or
`tests/game_view.sh x11` in this directory. Append `mjpeg` to check the
fallback. The test opens a temporary project in a private KWin session,
checks keyboard and pointer input, closes and reopens Game, and copies
speech and test results from the Run log. It also checks the palette
background with and without the actor tree. The script lists
the required tools and prints the directory containing the captures.

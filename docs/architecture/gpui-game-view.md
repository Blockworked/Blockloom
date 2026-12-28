# A Linux Game view in GPUI

The [GPUI editor](../../blockloom-gpui/README.md) runs Bevy in a
windowless child. Both Linux hosts use 960 × 720 as the initial
target until the Game pane has been measured.
The host offers tiled XB24 modifiers over the frame socket. The runtime
sends dma-bufs via SCM_RIGHTS, using a linear copy when it cannot draw
into a shared tiled image. The Game view takes the latest finished slot
on each animation frame. A superseded, unused slot is free immediately.
Pacing alone never frees a displayed slot.

Both hosts fit the picture to the same logical rectangle GPUI uses for
mouse input. The native picture sits above the GPUI window, so controls
must stay outside it. Neither host reads pixels back to the CPU.

The Game toolbar in `workspace/diagnostics/toolbar.rs` controls the same
`game::viewport::Request` during editing and playback. Aspect and resolution
default to Free. The active aspect filters the resolution list and clears a
conflicting preset. The readout follows the actual image dimensions.

With a fixed resolution, resizing the window only scales the picture down
to fit. Free resolution follows the visible pane and its device scale once
the size has been stable for 120 ms. The pacing thread sends each changed
viewport over the existing socket. The runtime replaces the ring without
restarting the world. Each install gets its own generation and slot table.
Stale claims receive no slot and stale completions are ignored. Wayland
retires old buffer proxies and X11 retires the previous textures and fences
before the new slots can be displayed.

- On Wayland an input-transparent subsurface shares GPUI's display.
  The compositor imports the buffers and scales them with a viewport.
  A slot stays busy until the compositor sends `wl_buffer.release`.
- On X11 the host creates a child of GPUI's XCB window using the EGL
  config's visual. An empty Shape input region passes input through to
  GPUI. The child follows the fitted edges in device pixels and unmaps
  when the view has no area. A private EGL 1.5 display and GLES 3
  context import each dma-buf once and sample it into the window.
  A shader flips the vertical axis, ignores alpha and scales the image.
  The last slot stays reserved for resize and Expose events. Older slots
  return to the runtime only after their GL fences signal. Closing Game
  drops the socket, EGL context and surface, then the X11 connection
  owning the child and colormap.

The viewer allows 12 seconds for buffer negotiation. Import starts a
separate 45-second first-frame timeout because the embedded renderer
compiles pipelines synchronously. A startup failure gets one fresh GPU
session. When the display supports linear buffers, that attempt asks the
runtime to copy the rendered frame into a linear dma-buf on the GPU.

If the second attempt fails or a working connection breaks, the viewer
restarts the child with SDR MJPEG. A restart resets the simulation.
Set `BLOCKLOOM_GPUI_MJPEG=1` to select the stream at launch.
The offscreen MJPEG child takes the same size and scale via
`PreviewInput::Resize`. Its reported size comes from the decoded image,
so the host fits the previous frame until the new one arrives.

For an X11 smoke test, use a GPU-backed X server with dma-buf import
and unset `WAYLAND_DISPLAY` for the editor. Check for
`Game view: X11 EGL imported`, then verify the picture's colors and
orientation. Resize while paused, test clicks near the edges and in the
bars, then close and reopen Game. The child window should disappear on
close. Repeat with forced MJPEG and check that no child window appears.

The remaining design notes describe the initial alternatives considered at
Blockloom `dff463fe7fad9453c0df473c84c6e8d519635` and
[standalone GPUI 0.3.0](https://github.com/zed-industries/gpui/tree/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9).
GPUI paths below are relative to its `crates/`.

## Measuring input through presentation

[Study 092](../multiplayer-lan.md#embedded-game-view-study-092-slice-14)
runs the release editor with a disposable project and an instrumented
child on private Xwayland. Use `scripts/presentation.py --editor` with
`--view native` for the GPU ring or `--view mjpeg` for the fallback.
The observer checks the selected path and matches each forwarded key
to the runtime update, render submission and visible player movement.
The [closeout check](../multiplayer-lan.md#study-092-closeout-slice-16)
replays saved measurements without starting a display.

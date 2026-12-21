# A Linux Game view in GPUI

The [GPUI preview](../../blockloom-gpui/README.md) runs Bevy in a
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
The Qt host keeps its own frame exchange.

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

## First path through the existing interfaces

1. Keep GPUI on the UI thread. Give a serial command worker
   `blockloom_app::Backend::start(AppHandle::new(sink))`. Forward events
   through a channel to a foreground GPUI task. Never capture a window in
   the sink. With a project open, dispatch `set_preview_headless` with
   `headless: true`, `set_preview_enabled` with `enabled: true`, then
   `open_world` when the Game tab appears. Use `AppHandle::with_offscreen_preview`
   for the windowless child. See `blockloom-app/src/commands.rs`
   and `blockloom-qt/qml/PreviewPanel.qml`.
2. Follow `preview_port` from backend state. A worker reads multipart
   `GET /preview.mjpg` on loopback using the framing in
   `blockloom-qt/src/preview.rs::follow`. Decode JPEG directly, preserving
   each part's layout with its pixels. Cancel on port change or close and
   reject late results by session ID. Keep only the latest complete frame
   and at most one pending UI notification. The producer in
   `blockloom-runtime/src/preview.rs` uses a 66 ms capture interval and
   quality 60. This is a roughly 15 fps fallback, unsuitable for judging
   gameplay latency.
3. Convert opaque sRGB RGBA to BGRA on the worker by swapping red and blue
   once. Wrap the bytes in an `image::Frame` and create
   `Arc::new(RenderImage::new(vec![frame]))` per new frame. The type of
   the underlying buffer says RGBA, but `gpui/src/assets.rs` exposes its
   bytes unchanged and `gpui_renderer_wgpu/src/wgpu_atlas.rs::swizzle_upload_data`
   expects BGRA, swapping for an RGBA atlas. Check with red and blue patches.
4. Notify only the Game entity. In a GPUI canvas paint callback, call
   `window.paint_image(clip, fitted, Default::default(), image, 0, false)`
   and draw editor overlays above it. Retain the same image on unrelated
   repaints. The atlas key includes image ID and frame index. Reusing a key
   for changed pixels risks stale content. Call `window.drop_image(old)`
   on replacement and teardown, handling errors. GPUI defers removal while
   frames reference the image. Either dimension over 512 device pixels
   gets a dedicated texture. Measure allocation churn and retained memory.

## Alternative in-process readback and pacing

For ordinary projects, supply `Backend::start_embedded` with a Rust
`EmbeddedRuntime` modeled on `blockloom-qt/src/game_view.rs::Host`.
Own an `Arc<FrameExchange>` across world restarts. Spawn `embed::run` with
the supplied channels and mode on the world thread, translate panics to
`Fatal`, and return a guard that joins on the backend worker after shutdown.
Keep the existing windowless Bevy setup and synchronous pipeline compilation.
The exchange wake callback can run off-thread. Signal the consumer, then
return immediately. Discard pending work on clear, restart or dimension change.

**Linux needs a producer change.** In `blockloom-runtime/src/embed.rs`,
`FrameExchange::shm()` exists on Linux, but `ShmTarget`, `build_shm_target`,
`unpad_rgba8` and the image branch of `target_cameras` are compiled out.
`enable_sharing` is Windows-only. Refusing a tiled modifier selects another
dma-buf, still inaccessible to stock GPUI.

Add an explicit readback option before `embed::run` configures Vulkan.
Skip export-specific setup in this mode. In `add_surface`, select the
readback systems exclusively, leaving the default Linux ring unchanged.
Route world cameras to the Bevy image instead of manual view `VIEW`.
Keep `fit_cameras`. Reuse the persistent `Rgba8UnormSrgb` target with
`COPY_SRC`, `Readback::texture`, row unpadding and `publish_shm`. Reject
callbacks from retired targets, even after resizing back to the same size.
Convert each new `shm().generation` once via the image path above.
`ShmFrame` carries no `InterfaceLayout`. Pair geometry with the captured
frame before enabling interactive interface design. At 1920 x 1080 and
60 fps each full transfer costs about 475 MiB/s, once down and once up,
before CPU copies and swizzling.

Keep script isolation and project runtimes in children. Initially leave
`EmbeddedRuntime::serve_frames` false and enable preview when
`runtime_embedded` is false. Later, `embed_remote.rs` can relay shm or
SCM_RIGHTS ring descriptors over `--frames-fd`, but both ends must agree
on the producer mode first. Input stays on the control pipe. To force the
process fallback, honor `BLOCKLOOM_RUNTIME=process` by omitting the host
as Qt does. Restart the runtime if changing transport.

Qt calls `presented()` on swap. Bevy's `paced` waits after each update
for the counter to advance or 50 ms to elapse. For the embedded experiment,
arm one `Window::on_next_frame` callback at a time while visible with a
live world, including the idle scene and startup. Advance `presented()`
once there and rearm independently of frame arrival. Stop on hide or
shutdown. The timeout keeps commands moving. Avoid a second animation
loop or a wake per status message. This callback approximates display
cadence. It proves neither successful presentation nor GPU completion.
The MJPEG child needs no exchange ticks.

## Geometry and input

Mirror `game_view.cpp::sendSize`. Send the first visible size immediately,
debounce subsequent changes by 150 ms and resend on scale or visibility
change. For free size, round logical bounds times `window.scale_factor()`
and pass that scale to `FrameExchange::resize`. For fixed size, send the
selected pixels and scale 1. Skip hidden or sub-16-pixel views. The exchange
clamps dimensions to 16..8192. Keep fitting the actual displayed frame until
the new one arrives. The MJPEG path fits the decoded frame independently.

Use one aspect-fit rectangle for painting, hit testing and overlays. Subtract
its origin and send local x, y and rectangle width and height in the same
units through `preview_input` with an `input` payload. Ignore presses in
the bars. Keep tracking an active drag through release outside the view.
Preserve button, key and focus edges in order, including a click between
frames. Preserve wheel line versus pixel units and send committed text
separately. Focus on click, suppress conflicting editor shortcuts and send
`Focus(false)` on blur, deactivation, hide or close so held input clears.
See `blockloom-protocol/src/lib.rs::PreviewInput` and
`blockloom-runtime/src/preview.rs::drain_preview_inputs`.

On Wayland, `src/native/wayland/touch.rs` uses the guest event queue to
listen for touches on the GPUI parent surface while Game has focus and
a running preview. Both presentation paths filter new contacts by the
picture bounds. Each contact retains its last position and frame for
release. Focus or seat capability loss cancels active IDs. X11 does
not yet forward touch contacts.

GPUI's `KeyDownEvent` exposes a logical `Keystroke` and repeat state.
For physical parity expose Linux XKB keycodes through the platform event
path and use `blockloom_protocol::keys::physical_key` (evdev plus 8 on
Wayland). A logical mapping is provisional. Test a non-US layout and
verify touch IDs and cancellation separately before claiming parity.

Only a focused game requesting capture or a right drag in the 3D
editor may lock. Escape and blur suspend capture until a click inside
the picture. Stop and teardown release the lock. Both hosts support
capture on the shared ring and the MJPEG path.

Wayland uses pointer constraints on the GPUI surface and sends unaccelerated
deltas after compositor confirmation. On X11, GPUI owns the grab so its XI2
buttons and scrolling still work. A temporary input-only child confines
the pointer to the fitted picture. While captured, the host samples the
displacement from its center once per frame and warps back by that amount.
It sends logical pixels with desktop acceleration and suppresses absolute
moves, including the warp. Destroying the child releases the grab.

Run the ignored `private_x11_grab_recenters_resizes_and_releases` test only
on a disposable X server without a window manager. Set both `DISPLAY` and
`BLOCKLOOM_GPUI_TEST_X11_DISPLAY` to that server. The test changes focus
and moves the pointer.

## Alternative import into GPUI's renderer

Both `gpui_platform_linux/src/linux/{wayland,x11}/window.rs` implementations
own a private `WgpuRenderer`. The Wayland dma-buf probe in `client.rs`
reads compositor device feedback. It does not import application frames.
In `gpui/src/window.rs`, `paint_surface` takes a Core Video pixel buffer
on Apple only. `gpui_renderer_wgpu/src/wgpu_renderer.rs` ignores
`PrimitiveBatch::Surfaces`. Blockloom locks wgpu 30.0.1 and GPUI requests
31.0.1. Aligning versions alone would still leave distinct devices and
no public scene primitive for a foreign texture.

A native path needs a renderer extension with a clipped, ordered textured
quad and a Vulkan importer on GPUI's actual device. Verify adapter and
external memory support at device creation. Negotiate sampleable XBGR8888
modifiers with `accept`, import the slot descriptors with their offsets,
strides and modifier, and cache by exchange, generation and slot. Check
sRGB sampling and opaque alpha. On failure refuse the generation, test
linear support separately and fall back to readback if necessary. Keep HDR
off. Qt's Wayland subsurface, alpha hole and HDR swapchain need separate
compositor work.

In `embed.rs`, `aim_cameras` targets a claimed tiled slot directly, or
`copy_frame` copies scratch output into a linear slot. `finish_frame` uses
queue completion before publishing. On the consumer, `acquire()` reserves
a ready slot with its layout. Check the generation against `slots()`.
`hold` releases the previous held slot and clears the reservation. Never
advance it while the GPU can still sample the previous slot. Serialize
handoffs or add per-submission leases, account for cached scene redraws,
and retain old resources until completion. Define external ownership,
memory visibility and fence handling on both devices. A CPU slot flag
alone cannot establish Vulkan synchronization.

## Next executable experiment

First add a Linux readback mode and select it explicitly in the existing
ignored red-world test in `embed.rs::shm_tests`. Today the test waits on
shm while the Linux producer publishes ring slots. Extend it to request
641 x 359 (padded rows), verify tight length and red center, resize to
1280 x 720, then shut down, join and check that pixels clear. Run on a
GPU machine from the Blockloom root after that change.

```sh
just prepare-patched-deps
CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0 cargo test -p blockloom-runtime --lib \
  an_embedded_world_publishes_read_back_frames -- --ignored --nocapture
just prune-target
```

Require one executed passing test. Then feed the same fixture and the
MJPEG baseline into a minimal GPUI window on Wayland and X11. Check color,
clipping under an overlay, fractional scaling, corner picks, blur during a
drag, hide/show and ten restarts. Record delivered and dropped generations,
p50/p95 input-to-paint time, CPU, RSS and GPU memory over a minute at 720p
and 1080p against Qt on the same hardware. Reject stale frames, growing
queues or memory that grows across restarts. Use measured frame cost at
the target refresh rate to decide whether to pursue native import.

## Measuring input through presentation

[Study 092](../multiplayer-lan.md#embedded-game-view-study-092-slice-14)
runs the release editor with a disposable project and an instrumented
child on private Xwayland. Use `scripts/presentation.py --editor` with
`--view native` for the GPU ring or `--view mjpeg` for the fallback.
The observer checks the selected path and matches each forwarded key
to the runtime update, render submission and visible player movement.
The [closeout check](../multiplayer-lan.md#study-092-closeout-slice-16)
replays saved measurements without starting a display.

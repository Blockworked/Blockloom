# Blockloom browser editor

This workspace builds the GPUI Code view for a browser. Keep Blockloom,
blockstitch and blockworked.com beside one another. The browser and native
workspaces have separate manifests and lockfiles. The build script reads the
unpublished Blockstitch revision from the sibling Git checkout. Publish that
commit before building from a standalone checkout or in CI.

From this directory, with Rust 1.100, wasm-bindgen-cli 0.2.128, Git, GNU sed, patch, flock and gzip:

```sh
rustup target add wasm32-unknown-unknown
./build.sh
cd ../../../blockworked.com/apps/loom
npm ci
npm run dev
```

Open http://127.0.0.1:8796. Drag WHEN STARTED onto the canvas. In Motion,
drag move steps under it, then double-click the number. In Custom, choose
Make a Block, type a name, add an input and press OK. Drag a call from
My blocks. Right-click its header to edit the definition. Switch between
Player and Ground, undo or redo, reload, or download the embedded
`.blockloom` export. This preview uses one 2D starter project per browser
origin. Clearing site data removes it. Downloads contain the project in
the same format as `blockloom_core::project::export_project`. They exclude
external assets. History is in memory and resets on reload.

Choose **Game view** for the browser studio. The site also opens this studio
directly for account projects and editable examples. Code runs in a
same-origin frame with a synchronous draft adapter. The parent holds
account projects in memory until Save. The two views exchange the complete
draft on edit and re-open the code frame when scene edits invalidate it.
Select an actor in Game to work on its blocks. Use the arrows in Code for
large actor lists.

## What runs

- `../src/web.rs` is a host for the native `actor`, `palette`, `dialogs` and `edits`
  modules and their real Blockstitch GPUI editor, controls, fonts and events.
  The native desktop executable remains independent.
- `src/backend.rs` uses Blockloom's Project, wire codec and
  typed graph operations. As on desktop, the graph and GPUI depend on
  different Blockstitch commits. Keep `document-core` at the root project's
  pin. Only the selected actor and shared collections cross that boundary
  as wire JSON. Saves still include the entire project.
- `src/preview.rs` hosts the real block VM with keyboard events, motion,
  dialogue and basic axis-aligned platform physics at a fixed 60 Hz.
  This single-scene preview does not run the desktop engine, plugins,
  external assets or 3D. The website renders the scene directly with
  WebGPU or WebGL2. Stop discards simulation state.
- Standalone [GPUI at 531fd5d](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform/src/gpui_platform.rs)
  exposes `web_init` and `single_threaded_web`. Disable the default
  multithreaded feature throughout the dependency graph for stable Rust.
  [The backend](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_web/src/platform.rs)
  tries WebGPU before WebGL2. Upstream still exposed the same entry points at
  [2a7091b](https://github.com/zed-industries/gpui/blob/2a7091bc5a639d0160bac2f48595009d9dbdab42/crates/gpui_platform/src/gpui_platform.rs).
  Only the pin was compiled. Browser clocks, platform-specific primary
  selection and missing system fonts needed fixes in Blockstitch.

## Canvas performance

Run `./build.sh` before invoking Cargo directly in a new checkout. The script
prepares a private copy of the pinned GPUI renderer in `.patched-deps` from
Cargo's checkout or a shallow fetch. The browser-only patch uses the first
WebGPU surface format reported by wgpu when it is RGBA, preserving the
existing BGRA and WebGL paths otherwise. Remove the patch and Cargo override
once upstream respects the browser preference. On pin changes, check the
wgpu capability order and run the host's hardware test.

The renderer and editor hot paths use speed optimization. Blockstitch batches
the grid into 8 by 8 masks, reuses path commands, skips clipped fields and
limits hover repaints to affected stacks. Run the host's gesture profile
to compare callbacks and buffer writes at the same viewport and device scale.

## Toward the complete editor

1. Move the pure parts of the desktop dispatch handlers into a shared
   engine module. Test the same recorded commands through both hosts.
   Cover invalid numeric buffers, coalesced undo, clipboard, collection
   contents and reporter branches. The web host handles ordinary stacks,
   values, notes, actor selection, data creation and custom definitions.
2. Share the actor panel, inspector, project library and shortcuts.
   Replace filesystem, thread, native menu and process dependencies with
   host services. Replace synchronous whole-document localStorage writes
   and snapshot history with IndexedDB revisions, transactional conflict
   checks and asset storage before accepting large or multiple projects.
   The current stale-tab check cannot serialize simultaneous writers.
3. Compare the browser VM against desktop behavior. Extend physics,
   scene switching and rendering through the full runtime's in-memory
   GamePack path. Preserve isolation of reviewed community projects.
   The desktop runtime's sockets, Vulkan imports and MJPEG are native only.
4. Test on additional browsers, input methods, touch and narrow screens.
   This first pass targets a desktop-sized Chromium viewport. Profile cold
   startup and high-DPI presentation on more devices before release.
